//! Lowers the loop statements and the array methods that visit elements. An
//! array is visited with a block-local index. The loop's leave edge carries the
//! accumulated result, including the empty input case.
use super::*;
use commonfabric_core_oplib::profile::BootstrapLibraryOp as Op;
use function::{
    Exits,
    Projection::{Element, Field},
};

/// How a call in a handler selects rows of a collection.
enum Lookup {
    Index(Value),
    /// Every row is read, for the reason given.
    Scan(&'static str),
}

/// Whether a value is only read, from what the handler holds or from one row.
/// Such a value costs the same at any size of the collection.
fn reads_held_values(instructions: &[Instruction]) -> bool {
    instructions.iter().all(|i| match &i.operation {
        Operation::Constant { .. }
        | Operation::Null
        | Operation::LocalGet { .. }
        | Operation::RecordGet { .. }
        | Operation::RowGet { .. }
        | Operation::RowResolve { .. }
        | Operation::FieldGet { .. }
        | Operation::OptionalIsSome { .. }
        | Operation::OptionalGet { .. }
        | Operation::Context { .. }
        | Operation::ContextNumber { .. } => true,
        // The value of an optional that the checker knows to be present.
        Operation::If { yes, no, .. } => {
            no.body.exit == Exit::InvalidValue && reads_held_values(&yes.body.instructions)
        }
        // The same for a value whose type allows `null`.
        Operation::Switch {
            arms,
            default: None,
            ..
        } => arms.values().all(|arm| {
            arm.body.exit == Exit::InvalidValue || reads_held_values(&arm.body.instructions)
        }),
        Operation::UnionGet { .. } => true,
        _ => false,
    })
}

const SCAN_FORM: &str = "An index serves only a test written as one expression over the row, such as `(row) => row.name === name`.";
const SCAN_TESTS: &str =
    "An index serves only fields compared by `===` with a value from outside the row.";
const SCAN_OTHERS: &str = "An index serves only fields compared by `===` with a value from outside the row. Give those tests a `filter` of their own, and apply the others to its result.";
const SCAN_KEY: &str = "Assign the value that a field is compared with to a `const` before the call, so that an index can serve it.";
const SCAN_TYPES: &str = "An index serves only values of the field's own type.";
const SCAN_OPTIONAL: &str = "Assign the compared value to a `const` and compare it with `undefined` before the call, so that an index can serve it.";
const SCAN_ABSENT: &str = "An index does not find the rows that have no value in a field.";
const SCAN_COPY: &str = "A variable or a parameter holds a copy of the rows. An index serves only a call on the field of the state, as in `state.rows.find(test)`.";

pub(super) struct ComparatorArray<'f> {
    caller: &'f mut Frame,
    array: &'f Value,
    wrapped: Option<TypeId>,
}

#[derive(Default)]
struct WalkOptions {
    reverse: bool,
    fold_start: Option<i64>,
    passes_source: bool,
    /// A `for … of` statement. It observes appends, and its body can leave the
    /// loop. An array method visits the elements present at the call.
    statement: bool,
}

/// The parts of a `while`, `do … while` or `for (;;)` statement.
pub(super) struct Repeat<'a> {
    pub test: Option<&'a Expression<'a>>,
    pub body: &'a Statement<'a>,
    pub update: Option<&'a Expression<'a>>,
    /// The first pass runs before the test.
    pub body_first: bool,
}

/// Starts the next pass of the loop that the current frame belongs to.
fn next_pass(arguments: Vec<ValueId>) -> Exit {
    Exit::Branch {
        target: Branch {
            depth: 0,
            kind: BranchKind::Continue,
            arguments,
        },
    }
}

/// Whether `st` contains a `continue` of the loop around it.
fn continues(st: &Statement) -> bool {
    match st {
        Statement::ContinueStatement(_) => true,
        Statement::BlockStatement(b) => b.body.iter().any(continues),
        Statement::IfStatement(i) => {
            continues(&i.consequent) || i.alternate.as_ref().is_some_and(continues)
        }
        Statement::SwitchStatement(sw) => sw
            .cases
            .iter()
            .any(|case| case.consequent.iter().any(continues)),
        _ => false,
    }
}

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
        self.walk(
            f,
            array,
            initial,
            WalkOptions::default(),
            |this, inner, item, index, _| Ok((step(this, inner, item, index)?, None)),
        )
    }

    fn walk(
        &mut self,
        f: &mut Frame,
        array: Value,
        initial: Option<Value>,
        options: WalkOptions,
        mut step: impl FnMut(
            &mut Self,
            &mut Frame,
            Value,
            ValueId,
            Option<&Value>,
        ) -> Result<(Trace, Option<Value>)>,
    ) -> Result<Option<Value>> {
        let WalkOptions {
            reverse,
            fold_start,
            passes_source,
            statement,
        } = options;
        let TypeDef::Array { element } = self.plan.types[array.ty.0 as usize] else {
            return Err(f.fail("expected an array"));
        };
        let int = self.ty(TypeDef::Int);
        let bool_ty = self.ty(TypeDef::Bool);
        let length = |frame: &mut Frame| {
            frame.push(
                int,
                Operation::ArrayLen { array: array.id },
                array.trace.clone(),
            )
        };
        let len = (!statement).then(|| length(f));
        let cursor = self.literal(
            f,
            TypeDef::Int,
            Literal::Int {
                value: fold_start.unwrap_or(0),
            },
        );
        let mut args = (0..f.types.len() as u32).map(ValueId).collect::<Vec<_>>();
        let mut inner = self.loop_frame(f, statement)?;
        inner.branch.extend(array.trace.clone());
        inner.block.result = initial.as_ref().map(|v| v.ty);
        // A reducer may capture its seed as well as use it as the first
        // accumulator. Give the accumulator its own loop parameter.
        let mut carried = initial.map(|mut v| {
            if fold_start.is_some() {
                args.push(v.id);
                v.id = inner.param(v.ty).id;
            }
            v
        });
        let len = len.unwrap_or_else(|| length(&mut inner));
        let done = inner.push(
            bool_ty,
            Operation::IntCompare {
                op: Comparison::GreaterEqual,
                left: cursor.id,
                right: len.id,
            },
            array.trace.clone(),
        );
        let leave = Exit::Branch {
            target: Branch {
                kind: BranchKind::Leave,
                depth: 1,
                arguments: carried.iter().map(|v| v.id).collect(),
            },
        };
        inner.effect(Operation::If {
            condition: done.id,
            yes: self.forwarding_arm(&inner, None, leave)?,
            no: self.forwarding_arm(&inner, None, Exit::Yield { value: None })?,
        });
        let index = if reverse {
            let one = self.literal(&mut inner, TypeDef::Int, Literal::Int { value: 1 });
            let last = inner.push(
                int,
                Operation::IntArithmetic {
                    op: Arithmetic::Subtract,
                    left: len.id,
                    right: one.id,
                },
                array.trace.clone(),
            );
            inner
                .push(
                    int,
                    Operation::IntArithmetic {
                        op: Arithmetic::Subtract,
                        left: last.id,
                        right: cursor.id,
                    },
                    array.trace.clone(),
                )
                .id
        } else {
            cursor.id
        };
        let item = inner.push(
            element,
            Operation::ArrayGet {
                array: array.id,
                index,
                out_of_range: OutOfRange::Fault,
            },
            array.trace.clone(),
        );
        let captures = inner.env.values().any(|binding| match binding {
            Binding::Mutable(..) => true,
            Binding::Local(value) => !value.allocations.ids.is_empty(),
            _ => false,
        });
        // The source parameter can expose an uncaptured array of scalars
        // to writes that a later callback invocation reads.
        let replay = captures
            || statement
            || fold_start.is_some()
            || (passes_source && array.allocations.all_local)
            || !inner.project(&array.allocations, Element).ids.is_empty();
        let row = item.id;
        let entry = &*f;
        let (mut inner, reads, update) = self.settle(
            entry,
            inner,
            replay,
            statement,
            &mut carried,
            |this, body, carried| {
                let mut item = item.clone();
                // Appended scalars carry their influences on the array itself.
                if statement {
                    body.include_writes(&mut item.trace, &array.allocations);
                    body.branch.extend(item.trace.iter().cloned());
                }
                item.allocations = body.project(&array.allocations, Element);
                body.refresh(&mut item);
                let result = step(this, body, item, index, carried)?;
                if !body.ended() {
                    if !body.pure {
                        this.check_loop_rows(entry, body, Some((row, element)))?;
                    }
                } else if body.inline_callback && !statement {
                    return Err(body.fail("use a conditional expression inside the loop"));
                }
                Ok(result)
            },
        )?;
        let mut trace = array.trace;
        trace.extend(reads);
        if let Some(v) = &carried {
            trace.extend(v.trace.iter().cloned());
        }
        f.merge_bindings(&inner, self.graph.budget)?;
        // The passes decide what follows a loop that yields no value.
        if !f.pure || carried.is_none() {
            f.branch.extend(inner.branch.clone());
            f.branch.extend(trace.clone())
        }
        if !inner.ended() {
            let one = self.literal(&mut inner, TypeDef::Int, Literal::Int { value: 1 });
            let next = inner.push(
                int,
                Operation::IntArithmetic {
                    op: Arithmetic::Add,
                    left: cursor.id,
                    right: one.id,
                },
                Trace::new(),
            );
            let mut back = (0..args.len() as u32).map(ValueId).collect::<Vec<_>>();
            if let (Some(param), Some(value)) = (&carried, update) {
                back[param.id.0 as usize] = value.id;
            }
            back[cursor.id.0 as usize] = next.id;
            inner.block.exit = next_pass(back);
        }
        let op = Operation::Loop {
            initial: args,
            body: Box::new(inner.block),
        };
        if let Some(v) = carried {
            Ok(Some(
                f.push(v.ty, op, trace).with_allocations(v.allocations),
            ))
        } else {
            f.effect(op);
            Ok(None)
        }
    }

    /// Starts the frame of a loop. A `break` in the body of a `statement`
    /// leaves it. A callback cannot leave the loop that calls it, nor a loop
    /// around that one.
    fn loop_frame(&mut self, f: &Frame, statement: bool) -> Result<Frame> {
        let mut inner = self.branch_frame(f, 0)?;
        inner.in_loop = true;
        inner.exits = Exits {
            on_break: statement.then_some(inner.path.len()),
            on_continue: None,
        };
        Ok(inner)
    }

    /// Lowers one pass over a loop again until its result adds nothing to the
    /// facts it started with. A later pass can read a different receiver,
    /// scalar or nested value before the next assignment. `carried` is the
    /// accumulator of a reducer. A pass of a `statement` runs only because the
    /// passes before it did not leave the loop, so it depends on what they read.
    fn settle(
        &mut self,
        f: &Frame,
        mut inner: Frame,
        replay: bool,
        statement: bool,
        carried: &mut Option<Value>,
        mut step: impl FnMut(&mut Self, &mut Frame, Option<&Value>) -> Result<(Trace, Option<Value>)>,
    ) -> Result<(Frame, Trace, Option<Value>)> {
        // Reuse allocation and function IDs on every pass, which emits the
        // same instructions.
        let site = inner.next_allocation.get();
        // Every assignment includes the entry branch, which is already
        // present at every guard in the body. Seeding just that part of
        // the join preserves each guard's difference with its arms. Derive
        // all other influences and allocation identities afresh.
        let nested = self.loop_assignments.is_some();
        let key = (inner.id, inner.path.clone());
        if replay
            && let Some(entry) = self.loop_assignments.get_or_insert_default().get(&key)
            && !inner.branch.is_empty()
        {
            for binding in inner.env.values_mut() {
                if let Binding::Mutable(id, value, _) = binding
                    && entry.contains(id)
                {
                    self.graph
                        .budget
                        .charge(&f.file, flow::TRACE_ENTRY_WORK * inner.branch.len())?;
                    Value::make_mut(value, &f.file, self.graph.budget)?
                        .trace
                        .extend(inner.branch.iter().cloned());
                }
            }
        }
        let start = replay.then(|| (self.plan.clone(), self.applications.clone()));
        let sinks = self.sinks.len();
        let notices = self.notices.len();
        let mut grew = false;
        let result = loop {
            self.graph.budget.charge(
                &f.file,
                flow::TRACE_ENTRY_WORK * (inner.branch.len() + inner.return_allocations.ids.len()),
            )?;
            let mut body = inner.clone_with_budget(self.graph.budget)?;
            body.rows = f.rows.step();
            if let Some(acc) = carried {
                body.refresh(acc);
            }
            let (reads, update) = step(self, &mut body, carried.as_ref())?;
            let Some((entry, applications)) = start.as_ref().filter(|_| !body.ended()) else {
                break (body, reads, update);
            };
            let mut changed = inner.merge_bindings(&body, self.graph.budget)?;
            if statement {
                let entries = inner.earlier.len();
                self.graph
                    .budget
                    .charge(&f.file, flow::TRACE_ENTRY_WORK * body.branch.len())?;
                let new = body.branch.difference(&inner.branch).cloned();
                inner.earlier.extend(new);
                changed |= inner.earlier.len() != entries;
            }
            if let (Some(acc), Some(next)) = (&mut *carried, &update) {
                self.graph.budget.charge(&f.file, next.fact_work())?;
                changed |= acc.merge(next);
            }
            if !changed {
                if nested
                    && grew
                    && let Some(entries) = &mut self.loop_assignments
                {
                    let assigned = inner.assigned_since(f);
                    if !assigned.is_empty() {
                        self.graph.budget.charge(
                            &f.file,
                            flow::TRACE_ENTRY_WORK * (assigned.len() + key.1.len() + 1),
                        )?;
                        entries.insert(key, assigned);
                    }
                }
                break (body, reads, update);
            }
            self.graph
                .budget
                .charge(&f.file, 64 * (1 + body.env.len() + body.types.len()))?;
            grew = true;
            // A body can emit rules and handlers that refer to new
            // functions. Restore them together. Interned types keep their
            // IDs because the name and variant tables also refer to them.
            inner.next_allocation.set(site);
            let types = std::mem::take(&mut self.plan.types);
            self.plan = entry.clone();
            self.plan.types = types;
            // The creation of an instance takes its application.
            self.applications = applications.clone();
            let kept = |id: FunctionId| (id.0 as usize) < entry.functions.len();
            self.operations.retain(|&id, _| kept(id));
            self.dates.retain(|_, date| kept(date.function));
            self.sinks.truncate(sinks);
            self.notices.truncate(notices);
        };
        if !nested {
            self.loop_assignments = None;
        }
        Ok(result)
    }

    /// Leaves the loop of the frame `f` unless `test` is true.
    fn stay_while(&mut self, f: &mut Frame, test: &'a Expression<'a>) -> Result<()> {
        let value = self.expr(f, test)?;
        let value = self.truthy(f, value)?;
        f.branch.extend(value.trace);
        let mut leave = f.leave(f.path.len());
        if let Exit::Branch { target } = &mut leave {
            target.depth += 1;
        }
        f.effect(Operation::If {
            condition: value.id,
            yes: self.forwarding_arm(f, None, Exit::Yield { value: None })?,
            no: self.forwarding_arm(f, None, leave)?,
        });
        self.narrow_wish(f, test, true)
    }

    /// Lowers the body of a loop statement in the frame of its loop. A body with
    /// a `continue` gets a block of its own, which the `continue` leaves. What
    /// follows the body in each pass then follows the `continue` too.
    fn loop_body(&mut self, f: &mut Frame, body: &'a Statement<'a>) -> Result<()> {
        if !continues(body) {
            return self.statement(f, body);
        }
        let mut inner = self.branch_frame(f, 0)?;
        inner.exits.on_continue = Some(inner.path.len());
        self.statement(&mut inner, body)?;
        f.merge_bindings(&inner, self.graph.budget)?;
        f.branch.extend(inner.branch.iter().cloned());
        f.effect(Operation::Block {
            arm: Box::new(inner.into_arm()),
        });
        Ok(())
    }

    /// Lowers a loop that has no element. Variables that change are locals, so
    /// each pass receives the slots of the first one unchanged.
    pub(super) fn repeat(&mut self, f: &mut Frame, parts: Repeat<'a>) -> Result<()> {
        let Repeat {
            test,
            body,
            update,
            body_first,
        } = parts;
        let slots = (0..f.types.len() as u32).map(ValueId).collect::<Vec<_>>();
        let inner = self.loop_frame(f, true)?;
        let entry = &*f;
        let (mut inner, ..) =
            self.settle(entry, inner, true, true, &mut None, |this, pass, _| {
                if let Some(test) = test.filter(|_| !body_first) {
                    this.stay_while(pass, test)?;
                }
                this.loop_body(pass, body)?;
                if !pass.ended() {
                    if let Some(update) = update {
                        this.action(pass, update)
                            .map_err(|error| this.locate(&pass.file, update.span(), error))?;
                    }
                    if let Some(test) = test.filter(|_| body_first) {
                        this.stay_while(pass, test)?;
                    }
                    if !pass.pure {
                        this.check_loop_rows(entry, pass, None)?;
                    }
                }
                Ok((Trace::new(), None))
            })?;
        f.merge_bindings(&inner, self.graph.budget)?;
        f.branch.extend(inner.branch.iter().cloned());
        if !inner.ended() {
            inner.block.exit = next_pass(slots.clone());
        }
        f.effect(Operation::Loop {
            initial: slots,
            body: Box::new(inner.block),
        });
        Ok(())
    }

    pub(super) fn for_loop(&mut self, f: &mut Frame, st: &'a ForStatement<'a>) -> Result<()> {
        match &st.init {
            Some(ForStatementInit::VariableDeclaration(v)) => self.variables(f, v)?,
            Some(init) => {
                let init = init.as_expression().expect("an expression");
                self.action(f, init)
                    .map_err(|error| self.locate(&f.file, init.span(), error))?;
            }
            None => {}
        }
        self.repeat(
            f,
            Repeat {
                test: st.test.as_ref(),
                body: &st.body,
                update: st.update.as_ref(),
                body_first: false,
            },
        )
    }

    pub(super) fn for_of(&mut self, f: &mut Frame, st: &'a ForOfStatement<'a>) -> Result<()> {
        let ForStatementLeft::VariableDeclaration(decl) = &st.left else {
            return Err(f.fail("use a loop binding"));
        };
        let rows = self.expr(f, &st.right)?;
        let rows = self.present(f, rows)?;
        self.walk(
            f,
            rows,
            None,
            WalkOptions {
                statement: true,
                ..Default::default()
            },
            |this, inner, v, _, _| {
                this.bind_value(inner, &decl.declarations[0].id, v)?;
                this.loop_body(inner, &st.body)?;
                Ok((inner.branch.clone(), None))
            },
        )?;
        Ok(())
    }

    /// Snapshots membership while keeping the identities of the stored elements.
    pub(super) fn collection_snapshot(&mut self, f: &mut Frame, source: Value) -> Value {
        let (element, op, children) = match self.plan.types[source.ty.0 as usize] {
            TypeDef::Set { element } => (
                element,
                Operation::SetValues { set: source.id },
                function::Allocations::empty(),
            ),
            TypeDef::Map { key, value } => {
                let entry = f.fresh_allocation();
                f.store(&entry, Field(1), &f.project(&source.allocations, Element));
                (
                    self.layout(&[key, value]),
                    Operation::MapEntries { map: source.id },
                    entry,
                )
            }
            _ => return source,
        };
        let result = f.push(self.ty(TypeDef::Array { element }), op, source.trace);
        f.store(&result.allocations, Element, &children);
        result
    }

    pub(super) fn construct(&mut self, f: &mut Frame, n: &'a NewExpression<'a>) -> Result<Value> {
        if let Some(value) = self.date_call(f, n.span)? {
            return Ok(value);
        }
        if let Ty::Builtin(_) = self.graph.checked(&f.file, n.span)? {
            return Err(f.fail(bytes::CONVERTER));
        }
        let ty = self.scalar(&self.graph.checked(&f.file, n.span)?.clone())?;
        match (&self.plan.types[ty.0 as usize], n.arguments.as_slice()) {
            (TypeDef::Map { .. }, []) => {
                Ok(f.push(ty, Operation::MapNew { entries: vec![] }, Trace::new()))
            }
            (TypeDef::Set { element }, args) => {
                let element = *element;
                let set = f.push(ty, Operation::SetNew { values: vec![] }, Trace::new());
                let Some(arg) = args.first() else {
                    return Ok(set);
                };
                let rows = self.expr(
                    f,
                    arg.as_expression()
                        .ok_or_else(|| f.fail("expected set elements"))?,
                )?;
                let rows = self.collection_snapshot(f, rows);
                Ok(self
                    .iterate(f, rows, Some(set.clone()), |this, inner, v| {
                        let v = this.convert_value(inner, v, element)?;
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
        self.apply_callback(f, body, &[item], None)
    }

    fn apply_callback(
        &mut self,
        f: &mut Frame,
        body: Body<'a>,
        args: &[Value],
        want: Option<TypeId>,
    ) -> Result<Value> {
        self.bind_callback(f, body, args)?;
        let result = body
            .returned()
            .ok_or_else(|| f.fail("return a callback value"))?;
        self.graph
            .budget
            .charge(&f.file, flow::TRACE_ENTRY_WORK * f.branch.len())?;
        let entry = f.pure.then(|| f.branch.clone());
        for st in &body.body.statements[..body.body.statements.len() - 1] {
            self.statement(f, st)?
        }
        let mut value = match want {
            Some(ty) => self.expected(f, result, ty)?,
            None => self.expr(f, result)?,
        };
        // The caller of a pure callback uses only the value. It exists only
        // where the statements before it let the callback return.
        if let Some(entry) = entry {
            let decided = f.branch.difference(&entry).cloned().collect();
            value.trace = flow::control(&value.trace, &decided, &f.file, self.graph.budget)?;
        }
        Ok(value)
    }

    pub(super) fn bind_callback(
        &mut self,
        f: &mut Frame,
        body: Body<'a>,
        args: &[Value],
    ) -> Result<()> {
        if body.params.items.len() > args.len() || body.params.rest.is_some() {
            return Err(f.fail("use only the available callback parameters"));
        }
        if let Some(row) = args.first()
            && matches!(
                self.plan.types[row.ty.0 as usize],
                TypeDef::Reference {
                    kind: RefKind::RowRef { .. }
                }
            )
        {
            f.slots.insert("$issueOwner".into(), row.clone());
        }
        for (param, value) in body.params.items.iter().zip(args) {
            if param.initializer.is_some() || param.optional {
                return Err(f.fail("use fixed callback parameters"));
            }
            self.bind_value(f, &param.pattern, value.clone())?;
        }
        Ok(())
    }

    pub(super) fn index_number(&mut self, f: &mut Frame, index: ValueId, trace: Trace) -> Value {
        f.push(
            self.ty(TypeDef::Number),
            Operation::Convert {
                from: NumericType::Int,
                to: NumericType::Number,
                value: index,
                loss: ConversionLoss::Fault,
            },
            trace,
        )
    }

    pub(super) fn comparator(
        &mut self,
        file: &str,
        cb: &'a Expression<'a>,
        ty: TypeId,
        mut source: Option<ComparatorArray<'_>>,
    ) -> Result<(FunctionId, Trace)> {
        let (module, body) = match cb.get_inner_expression() {
            Expression::ArrowFunctionExpression(a) => (file.to_owned(), Body::arrow(a)),
            Expression::Identifier(id) => {
                let key = self.graph.target(file, id).ok_or_else(|| {
                    self.graph
                        .error(file, cb.span(), "PLAN-4", "unknown comparator")
                })?;
                let body = self.graph.helper(&key).ok_or_else(|| {
                    self.graph
                        .error(file, cb.span(), "PLAN-4", "expected comparator")
                })?;
                (key.0, body)
            }
            _ => {
                return Err(self
                    .graph
                    .error(file, cb.span(), "PLAN-4", "expected a comparator"));
            }
        };
        let mut f = self.frame(&module, true);
        f.in_turn = true;
        let mut elements = function::Allocations::default();
        if let Some(ComparatorArray { caller, array, .. }) = &mut source {
            f.branch.clone_from(&caller.branch);
            elements = caller.project(&array.allocations, Element);
            // Comparators accept only scalar literal captures. Preserve the
            // mapper diagnostic for a reference to its protected source.
            if !caller.array_from_sources.is_empty() {
                for (key, binding) in &caller.env {
                    match binding {
                        Binding::Local(v) | Binding::Mutable(_, v, _)
                            if !v.allocations.ids.is_disjoint(&caller.array_from_sources) => {}
                        Binding::ProtectedComparatorCapture => {}
                        _ => continue,
                    }
                    f.env
                        .insert(key.clone(), Binding::ProtectedComparatorCapture);
                }
            }
            f.take_call_heap(caller);
        }
        let number = self.ty(TypeDef::Number);
        f.returns = Some(number);
        let params = body
            .params
            .items
            .iter()
            .map(|_| {
                let mut param = f.param(ty).with_allocations(elements.clone());
                if let Some(source) = &source {
                    param.trace = source.array.trace.clone();
                    f.refresh(&mut param);
                }
                param
            })
            .collect::<Vec<_>>();
        for (p, v) in body.params.items.iter().zip(params) {
            let v = if let Some(element) = source.as_ref().and_then(|s| s.wrapped) {
                f.column(&v, 0, element)
            } else {
                v
            };
            self.bind_value(&mut f, &p.pattern, v)?;
        }
        self.ordering = body
            .returned()
            .map(|e| (f.file.clone(), e.get_inner_expression().span()));
        let value = self.body(&mut f, body);
        self.ordering = None;
        let value = value?.ok_or_else(|| f.fail("return a comparison"))?;
        let mut trace = value.trace;
        trace.extend(f.branch.iter().cloned());
        if let Some(source) = source {
            f.restore_call_heap(source.caller, self.graph.budget)?;
        }
        Ok((self.finish(f, number, false)?, trace))
    }

    /// Remembers a name that takes a copy of a stored collection's rows.
    pub(super) fn copies_rows(
        &mut self,
        f: &Frame,
        source: &Expression,
        file: &str,
        name: &BindingPattern,
    ) {
        let stored = || {
            let Some(Binding::Field(field)) = self.binding(f, source) else {
                return self.is_copy(f, source);
            };
            self.state.get(&field).is_some_and(|slot| {
                let relation = self.plan.relations.get(&slot.relation);
                slot.field.is_none()
                    && relation.is_some_and(|r| matches!(r.source, RelationSource::Stored))
            })
        };
        if !f.pure
            && stored()
            && let Some(id) = name.get_binding_identifier()
            && let Some(symbol) = id.symbol_id.get()
        {
            self.copies.insert((file.into(), symbol));
        }
    }

    fn is_copy(&self, f: &Frame, e: &Expression) -> bool {
        let Expression::Identifier(id) = e.get_inner_expression() else {
            return false;
        };
        let key = self.graph.symbol(&f.file, id);
        key.is_some_and(|key| self.copies.contains(&key))
    }

    // A helper can take a snapshot of a collection. Keep its relation binding
    // only when the sole use is a lookup at entry, before any writes.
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
                Expression::Identifier(_)
                | Expression::StringLiteral(_)
                | Expression::NumericLiteral(_)
                | Expression::BooleanLiteral(_) => true,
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
        if !match method.as_str() {
            "find" | "filter" | "some" => true,
            "findLast" | "includes" => self.probe_target(file, call, method).is_some(),
            _ => false,
        } {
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

    /// Recognizes a conjunction of `===` tests between stored columns and
    /// values that the handler can read without the row. It reads those values
    /// once, before the lookup, so also when the collection is empty. A call or
    /// a computed value stays inside the test, because it could fault there.
    fn keyed_read(
        &mut self,
        f: &mut Frame,
        call: &'a CallExpression<'a>,
        source: &str,
        first: bool,
    ) -> Result<Lookup> {
        let slot = &self.state[source];
        let relation = slot.relation;
        let rel = &self.plan.relations[&relation];
        let Ok(body) = self.graph.callback(&f.file, call) else {
            return Ok(Lookup::Scan(SCAN_FORM));
        };
        let [param] = body.params.items.as_slice() else {
            return Ok(Lookup::Scan(SCAN_FORM));
        };
        // The parameter is the row, or it names the row's fields.
        let mut row = None;
        let mut names = Map::new();
        if let BindingPattern::BindingIdentifier(id) = &param.pattern {
            row = id.symbol_id.get();
        } else if let BindingPattern::ObjectPattern(object) = &param.pattern
            && object.rest.is_none()
        {
            for property in &object.properties {
                // A default gives an absent field a value, which no index holds.
                let symbol = match &property.value {
                    BindingPattern::BindingIdentifier(id) => id.symbol_id.get(),
                    _ => None,
                };
                let name = property.key.static_name().filter(|_| !property.computed);
                let (Some(name), Some(symbol)) = (name, symbol) else {
                    return Ok(Lookup::Scan(SCAN_FORM));
                };
                names.insert(symbol, name.to_string());
            }
        }
        let (Some(test), [_]) = (body.returned(), body.body.statements.as_slice()) else {
            return Ok(Lookup::Scan(SCAN_FORM));
        };
        let row_type = rel.row_type;
        let refs = &self.graph.sources[f.file.as_str()].refs;
        let column = |expr: &Expression| {
            let name = match expr.get_inner_expression() {
                Expression::Identifier(id) => names.get(refs.get(&id.span.start)?)?.clone(),
                Expression::StaticMemberExpression(m) => {
                    let Expression::Identifier(id) = m.object.get_inner_expression() else {
                        return None;
                    };
                    let symbol = refs.get(&id.span.start)?;
                    (row == Some(*symbol)).then(|| m.property.name.to_string())?
                }
                _ => return None,
            };
            let field = FieldId(*self.lock.fields[&relation.0].active.get(&name)?);
            let def = &rel.fields[&field];
            let ty = self.nullable_payload(def.ty.ty).unwrap_or(def.ty.ty);
            (def.ty.requires_integrity.is_none()
                && def.nested_path.is_none()
                && matches!(
                    self.plan.types[ty.0 as usize],
                    TypeDef::Bool
                        | TypeDef::Number
                        | TypeDef::Int
                        | TypeDef::String
                        | TypeDef::Enum { .. }
                        | TypeDef::Date
                        | TypeDef::Time
                        | TypeDef::Principal
                        | TypeDef::Reference {
                            kind: RefKind::RowRef { .. }
                        }
                ))
            .then_some((name, field, def))
        };
        let reads_row = |expr: &Expression| {
            let span = expr.span();
            refs.range(span.start..span.end)
                .any(|(_, symbol)| row == Some(*symbol) || names.contains_key(symbol))
        };
        let mut tests = vec![test];
        let mut pairs = vec![];
        let mut fields = Set::new();
        let mut others = false;
        let mut trace: Trace = [self.influence(
            f,
            source,
            call.span,
            rel.policies.existence,
            rel.policies.write_ceiling != rel.policies.declared_floor,
        )]
        .into();
        while let Some(test) = tests.pop() {
            if let Expression::LogicalExpression(and) = test.get_inner_expression()
                && and.operator.as_str() == "&&"
            {
                tests.extend([&and.right, &and.left]);
                continue;
            }
            let equal = match test.get_inner_expression() {
                Expression::BinaryExpression(eq) if eq.operator.as_str() == "===" => {
                    column(&eq.left)
                        .map(|c| (c, &eq.right))
                        .or_else(|| column(&eq.right).map(|c| (c, &eq.left)))
                }
                _ => None,
            };
            let Some(((name, field, def), value)) =
                equal.filter(|((_, id, _), value)| !reads_row(value) && fields.insert(*id))
            else {
                others = true;
                continue;
            };
            let value = value.get_inner_expression();
            let mut root = value;
            while let Expression::StaticMemberExpression(m) = root {
                root = m.object.get_inner_expression();
            }
            let literal = matches!(
                root,
                Expression::StringLiteral(_)
                    | Expression::NumericLiteral(_)
                    | Expression::BooleanLiteral(_)
                    | Expression::NullLiteral(_)
            );
            if !literal && !matches!(root, Expression::Identifier(_)) {
                return Ok(Lookup::Scan(SCAN_KEY));
            }
            trace.insert(self.influence(
                f,
                &name,
                test.span(),
                def.floor,
                def.write_ceiling.is_some(),
            ));
            pairs.push((field, value, def.ty.ty));
        }
        if others {
            return Ok(Lookup::Scan(if pairs.is_empty() {
                SCAN_TESTS
            } else {
                SCAN_OTHERS
            }));
        }
        let mut keys = vec![];
        let mut values = vec![];
        let asc = |column| OrderKey {
            column,
            direction: Direction::Ascending,
        };
        // A comparison can accept a wider operand type than the index
        // column. Leave those comparisons with the ordinary predicate.
        let mut candidate = f.clone_with_budget(self.graph.budget)?;
        for (field, value, ty) in pairs {
            let start = candidate.block.instructions.len();
            let checked = self.graph.checked(&f.file, value.span())?.clone();
            match checked {
                Ty::Undefined => return Ok(Lookup::Scan(SCAN_ABSENT)),
                Ty::Optional(_) => return Ok(Lookup::Scan(SCAN_OPTIONAL)),
                _ => {}
            }
            // The checker can know that a value is present although its
            // declaration allows `undefined`. A `null` is a value to look for.
            let read = self.expr(&mut candidate, value)?;
            let mut bound = self.present_or(&mut candidate, read, None)?;
            let held = reads_held_values(&candidate.block.instructions[start..]);
            // The key of a field that can be `null` has the field's type.
            let (column, value) = match (self.nullable_payload(ty), &checked) {
                (Some(payload), Ty::Nullable(value)) => (payload, &**value),
                (Some(payload), value) => (payload, value),
                (None, value) => (ty, value),
            };
            let null = column != ty && self.is_null(bound.ty);
            if bound.ty != ty && (bound.ty == column || null || self.names_cases(column, value)) {
                bound = self.convert_checked_value(&mut candidate, bound, ty, Some(&checked))?;
            }
            if bound.ty != ty {
                return Ok(Lookup::Scan(SCAN_TYPES));
            }
            if !held {
                return Ok(Lookup::Scan(SCAN_KEY));
            }
            values.push(bound.id);
            trace.extend(bound.trace);
            keys.push(asc(OrderColumn::Field { field }));
        }
        *f = candidate;
        keys.extend([asc(OrderColumn::InputOrder), asc(OrderColumn::RowIdentity)]);
        let index = self.ordered_index(relation, keys);
        f.branch.extend(trace.iter().cloned());
        let element = self.ty(TypeDef::Reference {
            kind: RefKind::RowRef { row_type },
        });
        let result = if first {
            self.optional(element)
        } else {
            self.ty(TypeDef::Array { element })
        };
        Ok(Lookup::Index(f.push(
            result,
            Operation::RowSeek {
                relation,
                index,
                values,
                first,
            },
            trace,
        )))
    }

    /// Whether every value of `checked` is the name of a case of the enum `ty`.
    fn names_cases(&self, ty: TypeId, checked: &Ty) -> bool {
        let TypeDef::Enum { cases } = &self.plan.types[ty.0 as usize] else {
            return false;
        };
        let values = match checked {
            Ty::Union(values) => values.as_slice(),
            value => std::slice::from_ref(value),
        };
        let case = |value: &Ty| matches!(value, Ty::Literal(name) if cases.values().any(|case| case == name));
        values.iter().all(case)
    }

    /// Shares identical physical keys across handlers and views.
    pub(super) fn ordered_index(
        &mut self,
        relation: RelationId,
        keys: Vec<OrderKey>,
    ) -> SearchIndexId {
        let indexes = &mut self.plan.relations.get_mut(&relation).unwrap().indexes;
        let definition = IndexDef::Ordered { keys };
        if let Some((&id, _)) = indexes.iter().find(|(_, v)| **v == definition) {
            return id;
        }
        let mut number = 0;
        while indexes.contains_key(&SearchIndexId(number)) {
            number += 1
        }
        let id = SearchIndexId(number);
        indexes.insert(id, definition);
        id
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
        Ok(Some(if matches!(method, "includes" | "some") {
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
        if flags.intersects(RegExpFlags::D | RegExpFlags::Y)
            || flags.contains(RegExpFlags::U | RegExpFlags::V)
        {
            return Err(f.fail("unsupported regex flags"));
        }
        let id = ConstantId(self.plan.constants.len() as u32);
        let source = r.regex.pattern.text.as_str().into();
        let global = flags.contains(RegExpFlags::G);
        let ignore_case = flags.contains(RegExpFlags::I);
        let multiline = flags.contains(RegExpFlags::M);
        let dot_all = flags.contains(RegExpFlags::S);
        self.plan.constants.push(if flags.contains(RegExpFlags::V) {
            Constant::RegexSets {
                source,
                global,
                ignore_case,
                multiline,
                dot_all,
            }
        } else {
            Constant::Regex {
                source,
                global,
                ignore_case,
                multiline,
                dot_all,
                unicode: flags.contains(RegExpFlags::U),
            }
        });
        Ok(id)
    }

    /// Omitted and undefined precisions both select zero, including a
    /// projected optional field. The library checks the resulting number.
    fn fixed_digits(
        &mut self,
        f: &mut Frame,
        argument: Option<&'a Expression<'a>>,
    ) -> Result<Value> {
        let zero = |this: &mut Self, frame: &mut Frame| {
            this.literal(
                frame,
                TypeDef::Number,
                Literal::Number {
                    value: Number::new(0.),
                },
            )
        };
        let Some(arg) = argument.filter(|arg| !self.undefined(f, arg)) else {
            return Ok(zero(self, f));
        };
        let digits = self.expr(f, arg)?;
        let TypeDef::Optional { value } = self.plan.types[digits.ty.0 as usize] else {
            return Ok(digits);
        };
        let some = f.push(
            self.ty(TypeDef::Bool),
            Operation::OptionalIsSome { value: digits.id },
            digits.trace.clone(),
        );
        let mut yes = self.branch_frame(f, 0)?;
        let mut no = self.branch_frame(f, 1)?;
        let got = yes.push(
            value,
            Operation::OptionalGet { value: digits.id },
            digits.trace.clone(),
        );
        let default = zero(self, &mut no);
        Ok(f.push(
            value,
            Operation::If {
                condition: some.id,
                yes: Box::new(yes.arm(value, Some(got.id))),
                no: Box::new(no.arm(value, Some(default.id))),
            },
            digits.trace,
        ))
    }

    // Only the complete unary predicate may move before the bound. A
    // selector with effects, an index or a second stage keeps its normal order.
    fn instance_window(
        &mut self,
        f: &mut Frame,
        source: &'a Expression<'a>,
        count: i64,
    ) -> Result<Option<Value>> {
        // A mounted child receives its array as a checked capture.
        if !self.entry {
            return Ok(None);
        }
        let (source, filter) = if let Expression::CallExpression(call) =
            source.get_inner_expression()
        {
            if !matches!(self.graph.operation(&f.file,call)?, Ty::Method(_,n) if n=="filter") {
                return Ok(None);
            }
            let Some(body) = Self::row_callback(call) else {
                return Ok(None);
            };
            if body.body.statements.len() != 1 {
                return Ok(None);
            }
            let [item] = body.params.items.as_slice() else {
                return Ok(None);
            };
            let BindingPattern::BindingIdentifier(id) = &item.pattern else {
                return Ok(None);
            };
            let Some(Expression::BinaryExpression(eq)) =
                body.returned().map(Expression::get_inner_expression)
            else {
                return Ok(None);
            };
            let (Expression::StaticMemberExpression(left), Expression::StringLiteral(right)) = (
                eq.left.get_inner_expression(),
                eq.right.get_inner_expression(),
            ) else {
                return Ok(None);
            };
            if eq.operator.as_str() != "==="
                || !matches!(left.object.get_inner_expression(),Expression::Identifier(v) if v.name==id.name)
            {
                return Ok(None);
            }
            let Some(method) = call.callee.as_member_expression() else {
                return Ok(None);
            };
            (
                method.object(),
                Some((left.property.name.as_str(), crate::frontend::literal(right))),
            )
        } else {
            (source, None)
        };
        let Expression::StaticMemberExpression(member) = source.get_inner_expression() else {
            return Ok(None);
        };
        if !matches!(
            self.graph.checked(&f.file, member.object.span()),
            Ok(Ty::Instance(_))
        ) {
            return Ok(None);
        }
        let Some(Binding::Field(name)) = self.binding(f, &member.object) else {
            return Ok(None);
        };
        let Some(receiver) = f.slots.get(&name).cloned() else {
            return Ok(None);
        };
        let TypeDef::Reference {
            kind: RefKind::Instance { interface },
        } = self.plan.types[receiver.ty.0 as usize]
        else {
            return Ok(None);
        };
        let Some((&field, required)) = self.plan.interface.requires[&interface]
            .outputs
            .iter()
            .find(|(_, col)| col.name.current.index_key() == member.property.name.as_bytes())
        else {
            return Ok(None);
        };
        let ty = required.ty.ty;
        let TypeDef::Array { element } = self.plan.types[ty.0 as usize] else {
            return Ok(None);
        };
        if required.ty.requires_integrity.is_some() || required.ty.optional {
            return Ok(None);
        }
        let predicate = if let Some((key, needle)) = filter {
            let TypeDef::Record { fields } = &self.plan.types[element.0 as usize] else {
                return Ok(None);
            };
            let Some(i) = self
                .names
                .get(&element)
                .and_then(|ns| ns.iter().position(|n| n == key))
            else {
                return Ok(None);
            };
            let col = &fields[&(i as u32)];
            if col.optional
                || col.requires_integrity.is_some()
                || !matches!(self.plan.types[col.ty.0 as usize], TypeDef::String)
            {
                return Ok(None);
            }
            Some((i as i64, needle))
        } else {
            None
        };
        let value = self.expr(f, &member.object)?;
        let Some(op) = LibraryOpId::member(LibraryOpId::MEMBER_WINDOW, value.ty, field) else {
            return Err(f.fail("member exceeds plan limits"));
        };
        let mut arguments = vec![
            value.id,
            self.literal(f, TypeDef::Int, Literal::Int { value: count })
                .id,
        ];
        if let Some((column, needle)) = predicate {
            arguments.push(
                self.literal(f, TypeDef::Int, Literal::Int { value: column })
                    .id,
            );
            arguments.push(
                self.literal(f, TypeDef::String, Literal::String { value: needle })
                    .id,
            );
        }
        let mut trace = value.trace;
        let name = member.property.name.as_str();
        trace.insert(
            self.influence(
                f,
                name,
                member.span,
                self.member_floors
                    .get(&(interface, name.to_owned()))
                    .copied(),
                true,
            ),
        );
        let selected = f.push(
            ty,
            Operation::Library {
                op,
                arguments,
                regex: None,
            },
            trace,
        );
        // A slice creates a mutable local even when its source already
        // returned the selected range.
        let start = self.literal(f, TypeDef::Int, Literal::Int { value: 0 }).id;
        Ok(Some(f.push(
            ty,
            Operation::ArraySlice {
                array: selected.id,
                start,
                end: None,
            },
            selected.trace,
        )))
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
        if let Some(value) = self.date_call(f, c.span)? {
            return Ok(value);
        }
        if matches!(&target,Ty::Builtin(n) if n=="Number") {
            let value = self.expr(f, args[0])?;
            return Ok(self.library(f, Op::NumberConvert, TypeDef::Number, vec![value]));
        }
        if matches!(&target,Ty::Builtin(n) if n=="String") {
            let value = self.expr(f, args[0])?;
            let value = self.present(f, value)?;
            return self.stringify(f, value);
        }
        if let Ty::Author(n) = &target {
            if matches!(n.as_str(), "once" | "agent") {
                return self.issue_value(f, c, &args, n == "agent");
            }
            if n == "time" {
                return self.period_start(f, c);
            }
            if matches!(
                n.as_str(),
                "fetch" | "fetchText" | "fetchJson" | "generateText" | "generateObject"
            ) {
                return self.request_value(f, c, n, None);
            }
            return self.search(f, c, &args, n);
        }
        let Ty::Method(receiver, name) = target else {
            return Err(f.fail("unexpected call"));
        };
        let m = c
            .callee
            .as_member_expression()
            .ok_or_else(|| f.fail("expected a method"))?;
        if let Some(value) = self.bytes(f, &receiver, &name, m.object(), &args)? {
            return Ok(value);
        }
        if f.pure
            && name == "slice"
            && let [start, end] = args.as_slice()
            && matches!(start.get_inner_expression(), Expression::NumericLiteral(n) if n.value==0.0)
            && let Expression::NumericLiteral(n) = end.get_inner_expression()
            && n.value.fract() == 0.0
            && (0.0..=4096.0).contains(&n.value)
            && let Some(value) = self.instance_window(f, m.object(), n.value as i64)?
        {
            return Ok(value);
        }
        let bool_ty = self.ty(TypeDef::Bool);
        let int = self.ty(TypeDef::Int);
        match (receiver.as_ref(), name.as_str()) {
            (Ty::Number | Ty::Numeric(_), "toFixed") => {
                let value = self.expr(f, m.object())?;
                let value = self.present(f, value)?;
                let digits = self.fixed_digits(f, args.first().copied())?;
                return Ok(self.library(
                    f,
                    Op::NumberToFixed,
                    TypeDef::String,
                    vec![value, digits],
                ));
            }
            (Ty::Headers(_), "get") => {
                let headers = self.expr(f, m.object())?;
                let name = self
                    .header_name(f, c)
                    .ok_or_else(|| f.fail("expected a literal header name"))?;
                return self.member(f, headers, &name, c.span);
            }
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
            (Ty::Builtin(owner), _) if owner == "TimeZone" => {
                let (op, value) = match name.as_str() {
                    "name" => (Op::TimeZoneName, TypeDef::String),
                    "offset" => (Op::TimeZoneOffset, TypeDef::Number),
                    _ => (Op::TimeZoneInstant, TypeDef::Number),
                };
                let values = args
                    .iter()
                    .zip([TypeDef::String, TypeDef::Number, TypeDef::Bool])
                    .map(|(argument, ty)| {
                        let ty = self.ty(ty);
                        self.expected(f, argument, ty)
                    })
                    .collect::<Result<_>>()?;
                let value = self.ty(value);
                return Ok(self.library(f, op, TypeDef::Optional { value }, values));
            }
            (Ty::Builtin(owner), "parse" | "stringify") if owner == "JSON" => {
                return self.json(f, c, args[0], name == "parse");
            }
            (Ty::Builtin(owner), "keys") if owner == "Object" => {
                return self.record_keys(f, args[0]);
            }
            (Ty::Builtin(owner), "isFinite" | "isInteger" | "isNaN" | "isSafeInteger")
                if owner == "Number" =>
            {
                let op = match name.as_str() {
                    "isFinite" => Op::NumberIsFinite,
                    "isInteger" => Op::NumberIsInteger,
                    "isNaN" => Op::NumberIsNaN,
                    _ => Op::NumberIsSafeInteger,
                };
                let value = self.expr(f, args[0])?;
                return Ok(self.library(f, op, TypeDef::Bool, vec![value]));
            }
            (Ty::Regex, "test") => {
                let id = self.regex(f, m.object())?;
                let v = self.method_operand(f, args[0])?;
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
        let mut scan = None;
        if !f.pure
            && matches!(name.as_str(), "find" | "filter" | "some")
            && let Some(Binding::Field(source)) = self.binding(f, m.object())
            && self.state.get(&source).is_some_and(|slot| {
                let stored = &self.plan.relations[&slot.relation].source;
                slot.field.is_none()
                    && matches!(stored, RelationSource::Stored)
                    && self.plan.inputs[&slot.input].wish.is_none()
            })
        {
            match self.keyed_read(f, c, &source, name != "filter")? {
                Lookup::Index(result) if name == "some" => {
                    return Ok(f.push(
                        bool_ty,
                        Operation::OptionalIsSome { value: result.id },
                        result.trace,
                    ));
                }
                Lookup::Index(result) => return Ok(result),
                Lookup::Scan(reason) => scan = Some(reason),
            }
        } else if !f.pure
            && matches!(name.as_str(), "find" | "filter" | "some")
            && self.is_copy(f, m.object())
        {
            scan = Some(SCAN_COPY);
        }
        if !f.pure
            && matches!(name.as_str(), "find" | "findLast" | "includes" | "some")
            && let Some(Binding::Field(source)) = self.binding(f, m.object())
            && self.state.get(&source).is_some_and(|s| s.field.is_none())
            && let Some(value) = self.membership(f, c, &name, &source)?
        {
            return Ok(value);
        }
        if let Some(mut reason) = scan {
            let method = &name;
            if reason != SCAN_COPY
                && method != "filter"
                && let Some(row) = self.probe_target(&f.file, c, method)
            {
                let row = row.get_inner_expression();
                let ty = self.graph.checked(&f.file, row.span())?;
                reason = match ty {
                    Ty::Optional(_) => SCAN_OPTIONAL,
                    _ => SCAN_KEY,
                };
            }
            self.notice(
                &f.file,
                c.span,
                "LANG-126",
                &format!("This `{method}` reads every row of the collection. {reason}"),
            );
        }
        let from =
            matches!(receiver.as_ref(),Ty::Builtin(owner) if owner=="Array") && name == "from";
        let source = if from { args[0] } else { m.object() };
        let mut array = if let Some(Binding::Field(n)) = self.binding(f, source)
            && let Some(slot) = self.state.get(&n)
            && let TypeDef::Reference {
                kind: RefKind::Members { interface },
            } = self.plan.types[self.plan.inputs[&slot.input].ty.0 as usize]
        {
            let input = slot.input;
            // Identity tests need only the handles. Give the projection its
            // own stable query ID so both forms can occur in one pattern.
            let project =
                f.pure && !matches!(name.as_str(), "includes" | "indexOf" | "lastIndexOf");
            let query = QueryId(if project {
                slot.writable
                    .ok_or_else(|| f.fail("missing member field"))?
                    .0
            } else {
                input.0
            });
            if self.plan.inputs[&input].wish.is_some() && !f.ready.contains(&input) {
                return Err(f.fail("handle refusal before reading a wished collection"));
            }
            let element = self.member_query(&f.file, query, input, interface, project)?;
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
            let value = self.expr(f, source)?;
            if matches!(receiver.as_ref(), Ty::Array(..) | Ty::Map(..) | Ty::Set(_)) {
                self.present(f, value)?
            } else {
                value
            }
        };
        let mut args = args.as_slice();
        let mut name = name.as_str();
        let mut snapshot_sources = Set::new();
        if from {
            args = &args[1..];
            if matches!(
                self.plan.types[array.ty.0 as usize],
                TypeDef::Set { .. } | TypeDef::Map { .. }
            ) {
                snapshot_sources = array.allocations.ids.clone();
                array = self.collection_snapshot(f, array);
                if args.is_empty() {
                    return Ok(array);
                }
            }
            name = if args.is_empty() { "values" } else { "map" };
        } else if matches!(name, "keys" | "values" | "entries") {
            match self.plan.types[array.ty.0 as usize] {
                TypeDef::Map { key, value } => {
                    let entries = self.collection_snapshot(f, array);
                    let (field, element) = match name {
                        "keys" => (0, key),
                        "values" => (1, value),
                        _ => return Ok(entries),
                    };
                    return self.map_values(f, entries, element, |_, inner, entry| {
                        Ok(inner.column(&entry, field, element))
                    });
                }
                TypeDef::Set { element } => {
                    let items = self.collection_snapshot(f, array);
                    if name != "entries" {
                        return Ok(items);
                    }
                    let pair = self.layout(&[element, element]);
                    return self.map_values(f, items, pair, |this, inner, item| {
                        Ok(this.value_record(inner, pair, &[item.clone(), item]))
                    });
                }
                _ => {}
            }
        }
        if name == "push"
            && matches!(receiver.as_ref(), Ty::Array(_, crate::types::Mode::Mutable))
            && let TypeDef::Array { element } = self.plan.types[array.ty.0 as usize]
        {
            if !array.allocations.all_local {
                return Err(f.fail(
                    "`push` changes an array that this function made. Copy another one first, as \
                     in `const copy = xs.slice()`, or assign a new array to the state",
                ));
            }
            let values = args
                .iter()
                .map(|arg| self.expected(f, arg, element))
                .collect::<Result<Vec<_>>>()?;
            f.refresh(&mut array);
            for mut value in values {
                f.refresh(&mut value);
                let trace = self.append(f, &array, value);
                array.trace.extend(trace);
            }
            f.collection_write(&mut array, self.graph.budget)?;
            return Ok(self.array_length(f, array));
        }
        if matches!(
            name,
            "pop" | "shift" | "unshift" | "splice" | "sort" | "reverse" | "fill"
        ) && matches!(receiver.as_ref(), Ty::Array(_, crate::types::Mode::Mutable))
            && matches!(self.plan.types[array.ty.0 as usize], TypeDef::Array { .. })
        {
            return self.change_array(f, &receiver, name, array, args);
        }
        if matches!(name, "has" | "get" | "set" | "add" | "delete") {
            receiver
                .check_collection_key(|id| self.row_types.contains_key(id))
                .map_err(|msg| f.fail(msg))?;
            let key = match self.plan.types[array.ty.0 as usize] {
                TypeDef::Map { key: ty, .. } | TypeDef::Set { element: ty } => {
                    self.expected(f, args[0], ty)?
                }
                _ => return Err(f.fail("unsupported collection operation")),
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
                TypeDef::Map { .. } if name == "has" => {
                    (bool_ty, Operation::MapHas { map, key: key.id })
                }
                TypeDef::Map { .. } if name == "delete" => {
                    (bool_ty, Operation::MapDelete { map, key: key.id })
                }
                TypeDef::Set { .. } if name == "delete" => (
                    bool_ty,
                    Operation::SetDelete {
                        set: map,
                        value: key.id,
                    },
                ),
                TypeDef::Set { .. } if name == "add" => (
                    array.ty,
                    Operation::SetAdd {
                        set: map,
                        value: key.id,
                    },
                ),
                TypeDef::Map { value, .. } if name == "set" => {
                    let v = self.expected(f, args[1], value)?;
                    f.store(&array.allocations, Element, &v.allocations);
                    array.trace.extend(v.trace);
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
            // Argument evaluation can write through an alias of the receiver.
            f.refresh(&mut array);
            if matches!(name, "set" | "add" | "delete") {
                if !array.allocations.ids.is_disjoint(&f.array_from_sources) {
                    return Err(self.graph.error(
                        &f.file,
                        c.span,
                        "PLAN-61",
                        "An `Array.from` mapper cannot mutate its source `Map` or `Set`.",
                    ));
                }
                f.collection_write(&mut array, self.graph.budget)?;
            }
            if matches!(name, "set" | "add") {
                return Ok(f
                    .push(ty, op, array.trace)
                    .with_allocations(array.allocations));
            }
            let mut result = f.push(ty, op, array.trace);
            if name == "get" {
                result.allocations = f.project(&array.allocations, Element);
            }
            return Ok(result);
        }
        let TypeDef::Array { element } = self.plan.types[array.ty.0 as usize] else {
            return Err(self.graph.error(
                &f.file,
                c.span,
                "PLAN-61",
                format!(
                    "Unsupported method `.{name}()` on `{}`.",
                    self.type_name(array.ty)
                ),
            ));
        };
        let scalar = matches!(
            self.plan.types[element.0 as usize],
            TypeDef::Number | TypeDef::String | TypeDef::Bool | TypeDef::Int | TypeDef::Unit
        );
        if name == "flat" {
            let depth = match args {
                [] => 1,
                [Expression::NumericLiteral(n)] if n.value <= 128. => n.value as usize,
                _ => return Err(f.fail("use a constant flat depth")),
            };
            let mut current = element;
            for _ in 0..depth {
                let TypeDef::Array { element: child } = self.plan.types[current.0 as usize] else {
                    break;
                };
                let empty = f.push(
                    self.ty(TypeDef::Array { element: child }),
                    Operation::ArrayNew { elements: vec![] },
                    Trace::new(),
                );
                array = self
                    .iterate(f, array, Some(empty.clone()), |this, inner, items| {
                        this.append_items(inner, &empty, items, None)
                    })?
                    .unwrap();
                current = child;
            }
            if current != element {
                return Ok(array);
            }
            name = "values";
        }
        if name == "entries" || (name == "keys" && !scalar) {
            let number = self.ty(TypeDef::Number);
            let entry = if name == "entries" {
                self.layout(&[number, element])
            } else {
                number
            };
            let empty = f.push(
                self.ty(TypeDef::Array { element: entry }),
                Operation::ArrayNew { elements: vec![] },
                Trace::new(),
            );
            return Ok(self
                .iterate_indexed(f, array, Some(empty.clone()), |this, inner, item, index| {
                    let position = this.index_number(inner, index, item.trace.clone());
                    let value = if name == "entries" {
                        this.value_record(inner, entry, &[position, item])
                    } else {
                        position
                    };
                    Ok(this.append(inner, &empty, value))
                })?
                .unwrap());
        }
        if name == "concat" && !scalar {
            let mut arrays = vec![array.id];
            let mut sources = array.allocations;
            let mut elements = function::Allocations::empty();
            for arg in args {
                let item = self.expr(f, arg)?;
                let part = if item.ty == element {
                    elements.merge(&item.allocations);
                    f.push(
                        array.ty,
                        Operation::ArrayNew {
                            elements: vec![item.id],
                        },
                        item.trace,
                    )
                } else {
                    let part = self.cast_value(f, item, array.ty, arg.span())?;
                    sources.merge(&part.allocations);
                    part
                };
                arrays.push(part.id);
                array.trace.extend(part.trace);
            }
            // Later arguments can mutate earlier arrays or their elements.
            f.include_writes(&mut array.trace, &sources);
            f.include_writes(&mut array.trace, &elements);
            elements.merge(&f.project(&sources, Element));
            let copy = f.push(array.ty, Operation::ArrayConcat { arrays }, array.trace);
            f.store(&copy.allocations, Element, &elements);
            return Ok(copy);
        }
        if matches!(name, "indexOf" | "lastIndexOf") && !scalar {
            let target = self.expected(f, args[0], element)?;
            let start = args.get(1).map(|e| self.expr(f, e)).transpose()?;
            f.refresh(&mut array);
            let flags = self.map_values(f, array, bool_ty, |this, inner, item| {
                this.binary(inner, item, "===", target.clone())
            })?;
            let yes = self.literal(f, TypeDef::Bool, Literal::Bool { value: true });
            let mut values = vec![flags, yes];
            values.extend(start);
            let op = if name == "indexOf" {
                Op::ArrayIndexOf
            } else {
                Op::ArrayLastIndexOf
            };
            return Ok(self.library(f, op, TypeDef::Number, values));
        }
        if name == "toSorted" {
            return self.sorted(f, &receiver, array, args.first().copied());
        }
        let library = match name {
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
            _ => None,
        };
        if let Some((op, result)) = library {
            let mut values = Vec::with_capacity(args.len() + 1);
            for e in args {
                let value = self.expr(f, e)?;
                values.push(self.widen_enum(f, value)?);
            }
            f.refresh(&mut array);
            for value in &mut values {
                f.refresh(value);
            }
            if name == "join" && !scalar {
                let Ty::Array(item, _) = receiver.as_ref() else {
                    return Err(f.fail("join an array"));
                };
                let string = self.ty(TypeDef::String);
                array = self.map_values(f, array, string, |this, inner, v| {
                    this.join_item(inner, v, item)
                })?;
            }
            values.insert(0, array);
            return Ok(self.library(f, op, result, values));
        }
        if name == "at" {
            // Row handles and other opaque values cannot cross the library
            // boundary. Normalize the index before the typed array read.
            let raw = self.expr(f, args[0])?;
            f.refresh(&mut array);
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
            return self.array_element(f, array, index);
        }
        if matches!(name, "slice" | "values" | "toReversed") {
            let mut bounds = vec![];
            if name == "slice" {
                for e in args {
                    let v = self.expr(f, e)?;
                    array.trace.extend(v.trace);
                    bounds.push(v.id);
                }
                f.refresh(&mut array);
            }
            let start = bounds
                .first()
                .copied()
                .unwrap_or_else(|| self.literal(f, TypeDef::Int, Literal::Int { value: 0 }).id);
            let elements = f.project(&array.allocations, Element);
            array = f.push(
                array.ty,
                Operation::ArraySlice {
                    array: array.id,
                    start,
                    end: bounds.get(1).copied(),
                },
                array.trace,
            );
            f.store(&array.allocations, Element, &elements);
            if matches!(name, "slice" | "values") {
                return Ok(array);
            }
            array = f
                .push(
                    array.ty,
                    Operation::ArrayReverse { array: array.id },
                    array.trace,
                )
                .with_allocations(array.allocations);
            if name == "toReversed" {
                return Ok(array);
            }
        }
        let arg = args.first().ok_or_else(|| f.fail("missing callback"))?;
        let probe = if name == "includes" {
            let value = self.expected(f, arg, element)?;
            let start = args.get(1).map(|e| self.expr(f, e)).transpose()?;
            f.refresh(&mut array);
            if let Some(start) = start {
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
        let writes = self
            .graph
            .facts
            .writes
            .contains(&(f.file.clone(), arg.span().start));
        if writes
            && (from
                || matches!(
                    name,
                    "reduce"
                        | "reduceRight"
                        | "forEach"
                        | "flatMap"
                        | "findIndex"
                        | "findLastIndex"
                ))
        {
            return Err(f.fail("use a read-only callback and accumulate into a local value"));
        }
        let mut snapshots = Map::new();
        if !f.pure
            && !writes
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
        let reverse = matches!(name, "findLast" | "findLastIndex" | "reduceRight");
        let reduce = matches!(name, "reduce" | "reduceRight");
        let init = match name {
            "reduce" | "reduceRight" => {
                if let Some(seed) = args.get(1) {
                    let seed = self.expr(f, seed)?;
                    f.refresh(&mut array);
                    seed
                } else {
                    // An empty, unseeded reduction faults at its first read.
                    let index = if reverse {
                        let len = f.push(
                            int,
                            Operation::ArrayLen { array: array.id },
                            array.trace.clone(),
                        );
                        let one = self.literal(f, TypeDef::Int, Literal::Int { value: 1 });
                        f.push(
                            int,
                            Operation::IntArithmetic {
                                op: Arithmetic::Subtract,
                                left: len.id,
                                right: one.id,
                            },
                            array.trace.clone(),
                        )
                    } else {
                        self.literal(f, TypeDef::Int, Literal::Int { value: 0 })
                    };
                    f.push(
                        element,
                        Operation::ArrayGet {
                            array: array.id,
                            index: index.id,
                            out_of_range: OutOfRange::Fault,
                        },
                        array.trace.clone(),
                    )
                    .with_allocations(f.project(&array.allocations, Element))
                }
            }
            "findIndex" | "findLastIndex" => self.literal(
                f,
                TypeDef::Number,
                Literal::Number {
                    value: Number::new(-1.),
                },
            ),
            "forEach" => self.literal(f, TypeDef::Unit, Literal::Unit),
            "map" | "flatMap" | "filter" => {
                let ty = if name == "filter" {
                    array.ty
                } else {
                    self.scalar(&self.graph.checked(&f.file, c.span)?.clone())?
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
        let callback = match arg.get_inner_expression() {
            _ if probe.is_some() => None,
            Expression::ArrowFunctionExpression(cb) => Some((Body::arrow(cb), None)),
            Expression::Identifier(id) => {
                let key = self
                    .graph
                    .target(&f.file, id)
                    .ok_or_else(|| f.fail("use a resolved callback"))?;
                let body = self
                    .graph
                    .helper(&key)
                    .ok_or_else(|| f.fail("use an inline or named callback"))?;
                Some((body, Some(key)))
            }
            _ => None,
        };
        let passes_source = !from
            && callback
                .as_ref()
                .is_some_and(|(body, _)| body.params.items.len() > 2 + usize::from(reduce));
        let source = array.clone();
        let result = self.walk(
            f,
            array,
            (name != "forEach").then_some(init.clone()),
            WalkOptions {
                reverse,
                fold_start: reduce.then_some(i64::from(args.len() == 1)),
                passes_source,
                statement: false,
            },
            |this, inner, item, index, acc| {
                let mut mapped = None;
                let mut want = None;
                inner.array_from_sources.extend(&snapshot_sources);
                inner.snapshots.extend(snapshots.clone());
                let index_search = matches!(name, "findIndex" | "findLastIndex");
                let mut position = None;
                let test = if let Some(probe) = &probe {
                    this.binary(inner, item.clone(), "===", probe.clone())?
                } else {
                    let (body, key) = callback
                        .clone()
                        .ok_or_else(|| inner.fail("use an inline or named array callback"))?;
                    let mut params = vec![];
                    if reduce {
                        params.push(acc.unwrap().clone());
                    }
                    params.push(item.clone());
                    if index_search || body.params.items.len() > params.len() {
                        let number = this.index_number(inner, index, item.trace.clone());
                        position = Some(number.clone());
                        params.push(number);
                    }
                    if passes_source {
                        let mut current = source.clone();
                        inner.refresh(&mut current);
                        params.push(current);
                    }
                    inner.returns = None;
                    inner.inline_callback = true;
                    if let Some(key) = key {
                        let signature = this.graph.checked(&inner.file, arg.span())?.clone();
                        let helper = this.helper_frame(inner, &key, arg.span())?;
                        let bindings = params
                            .into_iter()
                            .take(body.params.items.len())
                            .map(|value| this.helper_argument(inner, value))
                            .collect::<Result<_>>()?;
                        let result =
                            this.invoke_helper(inner, helper, key, body, bindings, &signature)?;
                        if name == "forEach" {
                            return Ok((inner.branch.clone(), None));
                        }
                        if let Ty::Function(_, result, _) = signature {
                            mapped = Some((*result).clone());
                        }
                        result.ok_or_else(|| inner.fail("return a callback value"))?
                    } else if name == "forEach" {
                        this.bind_callback(inner, body, &params)?;
                        for st in &body.body.statements {
                            if let Statement::ExpressionStatement(expr) = st
                                && !matches!(
                                    expr.expression.get_inner_expression(),
                                    Expression::AssignmentExpression(_)
                                        | Expression::UpdateExpression(_)
                                        | Expression::CallExpression(_)
                                )
                            {
                                let value = this.expr(inner, &expr.expression)?;
                                inner.branch.extend(value.trace);
                            } else {
                                this.statement(inner, st)?;
                            }
                        }
                        return Ok((inner.branch.clone(), None));
                    } else {
                        if matches!(name, "map" | "flatMap")
                            && let Some(result) = body.returned()
                        {
                            let span = result.get_inner_expression().span();
                            mapped = Some(this.graph.checked(&inner.file, span)?.clone());
                            // `flatMap` appends the elements of an array result.
                            let TypeDef::Array { element } = this.plan.types[init.ty.0 as usize]
                            else {
                                return Err(inner.fail("expected an array"));
                            };
                            let flattens =
                                name == "flatMap" && matches!(mapped, Some(Ty::Array(..)));
                            want = Some(if flattens { init.ty } else { element });
                        }
                        this.apply_callback(inner, body, &params, want)?
                    }
                };
                if reduce {
                    let value = this.cast_value(inner, test, init.ty, args[0].span())?;
                    return Ok((Trace::new(), Some(value)));
                }
                if name == "flatMap"
                    && matches!(this.plan.types[test.ty.0 as usize], TypeDef::Array { .. })
                {
                    let item = mapped.as_ref().and_then(Ty::item);
                    return Ok((this.append_items(inner, &init, test, item.as_ref())?, None));
                }
                if matches!(name, "map" | "flatMap") {
                    let value = this.array_item(inner, &init, test, mapped.as_ref())?;
                    return Ok((this.append(inner, &init, value), None));
                } else {
                    let mut yes = this.branch_frame(inner, 0)?;
                    let mut no = this.branch_frame(inner, 1)?;
                    if name == "filter" {
                        inner.store(&init.allocations, Element, &item.allocations);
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
                        let matched = if index_search {
                            position.unwrap()
                        } else if name.starts_with("find") {
                            this.cast_value(arm, item, init.ty, c.span)?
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
                Ok((test.trace, None))
            },
        )?;
        let mut result = result.unwrap_or(init);
        if matches!(name, "find" | "findLast") {
            result.allocations = f.project(&source.allocations, Element);
            f.refresh(&mut result);
        }
        Ok(result)
    }

    // Nested arrays and entry pairs use commas regardless of the outer
    // separator. A row contributes the object string without exposing its ID.
    fn join_item(&mut self, f: &mut Frame, item: Value, ty: &Ty) -> Result<Value> {
        self.graph.budget.charge(&f.file, 64)?;
        let string = self.ty(TypeDef::String);
        let strings = match ty {
            Ty::Array(child, _) => self.map_values(f, item, string, |this, inner, v| {
                this.join_item(inner, v, child)
            })?,
            Ty::Tuple(fields) => {
                let mut elements = vec![];
                for (i, field) in fields.iter().enumerate() {
                    let part = self.tuple_field(f, &item, i as u32)?;
                    elements.push(self.join_item(f, part, field)?.id);
                }
                f.push(
                    self.ty(TypeDef::Array { element: string }),
                    Operation::ArrayNew { elements },
                    item.trace,
                )
            }
            Ty::Row(..) | Ty::Ref(_) | Ty::Record(_) => {
                let mut object = self.literal(
                    f,
                    TypeDef::String,
                    Literal::String {
                        value: "[object Object]".into(),
                    },
                );
                object.trace = item.trace;
                return Ok(object);
            }
            _ => return self.stringify(f, item),
        };
        Ok(self.library(f, Op::ArrayJoin, TypeDef::String, vec![strings]))
    }

    /// Converts a value to the element type of the array that receives it. A
    /// conditional between string literals lowers to a `String`, and its
    /// checked type makes the array one of `Enum`.
    fn array_item(
        &mut self,
        f: &mut Frame,
        array: &Value,
        value: Value,
        checked: Option<&Ty>,
    ) -> Result<Value> {
        let TypeDef::Array { element } = self.plan.types[array.ty.0 as usize] else {
            return Err(f.fail("expected an array"));
        };
        self.convert_checked_value(f, value, element, checked)
    }

    /// Reads the element `m` of an array or a text. An index that names no element
    /// gives `undefined`.
    pub(super) fn read_element(
        &mut self,
        f: &mut Frame,
        mut array: Value,
        m: &'a ComputedMemberExpression<'a>,
    ) -> Result<Value> {
        let index = self.expr(f, &m.expression)?;
        f.refresh(&mut array);
        let array = self.present(f, array)?;
        let array = self.widen_enum(f, array)?;
        let TypeDef::Array { element } = self.plan.types[array.ty.0 as usize] else {
            if self.plan.types[array.ty.0 as usize] != TypeDef::String {
                return Err(f.fail("read an element of an array or a text by its index"));
            }
            let string = self.ty(TypeDef::String);
            let result = TypeDef::Optional { value: string };
            return Ok(self.library(f, Op::StringIndex, result, vec![array, index]));
        };
        if !crate::frontend::first_segment(m) {
            if !matches!(self.graph.checked(&f.file, m.span)?, Ty::Optional(_)) {
                return Err(f.fail("use `at(0)` for the first row outside a `map` over the groups"));
            }
            return self.array_element(f, array, index);
        }
        let mut trace = array.trace;
        trace.extend(index.trace);
        let op = Operation::ArrayGet {
            array: array.id,
            index: index.id,
            out_of_range: OutOfRange::Fault,
        };
        let elements = f.project(&array.allocations, Element);
        Ok(f.push(element, op, trace).with_allocations(elements))
    }

    fn array_element(&mut self, f: &mut Frame, mut array: Value, index: Value) -> Result<Value> {
        array.trace.extend(index.trace);
        let op = Operation::ArrayGet {
            array: array.id,
            index: index.id,
            out_of_range: OutOfRange::Absent,
        };
        self.maybe_element(f, &array, op)
    }

    /// Runs an operation that returns an element of `array`, or nothing.
    fn maybe_element(&mut self, f: &mut Frame, array: &Value, op: Operation) -> Result<Value> {
        let TypeDef::Array { element } = self.plan.types[array.ty.0 as usize] else {
            return Err(f.fail("expected an array"));
        };
        let elements = f.project(&array.allocations, Element);
        let ty = self.ty(TypeDef::Optional { value: element });
        let item = f
            .push(ty, op, array.trace.clone())
            .with_allocations(elements);
        // The operation adds an absence layer even for optional elements.
        // TypeScript gives a missing index and an undefined item the same type.
        if matches!(
            self.plan.types[element.0 as usize],
            TypeDef::Optional { .. }
        ) {
            return self.map_optional(f, item, |_, _, value| Ok(value));
        }
        Ok(item)
    }

    /// Lowers `a[i] = v`. An index equal to the length appends. An array has no
    /// holes, so every other index that names no element refuses the event.
    pub(super) fn write_element(
        &mut self,
        f: &mut Frame,
        m: &'a ComputedMemberExpression<'a>,
        value: &'a Expression<'a>,
    ) -> Result<()> {
        let array = self.expr(f, &m.object)?;
        let mut array = self.present(f, array)?;
        let TypeDef::Array { element } = self.plan.types[array.ty.0 as usize] else {
            return Err(f.fail("assign an element of an array by its index"));
        };
        if !array.allocations.all_local {
            return Err(f.fail("assign an element of a local array or assign a new array to state"));
        }
        let mut index = self.expr(f, &m.expression)?;
        let mut value = self.expected(f, value, element)?;
        f.refresh(&mut array);
        f.refresh(&mut index);
        f.refresh(&mut value);
        let length = self.array_length(f, array.clone());
        let at_end = self.binary(f, index.clone(), "===", length.clone())?;
        let decided = at_end.trace.clone();
        array.trace.extend(decided.iter().cloned());
        array.trace.extend(value.trace.iter().cloned());
        f.store(&array.allocations, Element, &value.allocations);
        f.collection_write(&mut array, self.graph.budget)?;

        let mut append = self.branch_frame(f, 0)?;
        self.append(&mut append, &array, value.clone());
        let mut inside = self.branch_frame(f, 1)?;
        let exists = self.names_element(&mut inside, index.clone(), length)?;
        let mut replace = self.branch_frame(&inside, 0)?;
        let set = Operation::ArraySet {
            array: array.id,
            index: index.id,
            value: value.id,
        };
        replace.push(array.ty, set, array.trace);
        let mut outside = self.branch_frame(&inside, 1)?;
        let reason = Literal::String {
            value: "Assign an index from 0 to the length of the array. An array has no holes"
                .into(),
        };
        let reason = self.literal(&mut outside, TypeDef::String, reason);
        outside.block.exit = Exit::Fault { reason: reason.id };
        inside.effect(Operation::If {
            condition: exists.id,
            yes: Box::new(replace.into_arm()),
            no: Box::new(outside.into_arm()),
        });
        f.effect(Operation::If {
            condition: at_end.id,
            yes: Box::new(append.into_arm()),
            no: Box::new(inside.into_arm()),
        });
        // What follows runs only if the array has the index.
        f.branch.extend(decided);
        Ok(())
    }

    /// Whether `index` is a whole number from 0 to below `length`.
    fn names_element(&mut self, f: &mut Frame, index: Value, length: Value) -> Result<Value> {
        let number = |value| Literal::Number {
            value: Number::new(value),
        };
        let one = self.literal(f, TypeDef::Number, number(1.));
        let zero = self.literal(f, TypeDef::Number, number(0.));
        let last = self.binary(f, length, "-", one)?;
        let whole = self.library(f, Op::MathTrunc, TypeDef::Number, vec![index.clone()]);
        let low = self.library(f, Op::MathMin, TypeDef::Number, vec![whole, last]);
        let nearest = self.library(f, Op::MathMax, TypeDef::Number, vec![zero, low]);
        self.binary(f, nearest, "===", index)
    }

    /// Lowers a method that changes the elements of a local array.
    fn change_array(
        &mut self,
        f: &mut Frame,
        receiver: &Ty,
        name: &str,
        mut array: Value,
        args: &[&'a Expression<'a>],
    ) -> Result<Value> {
        let TypeDef::Array { element } = self.plan.types[array.ty.0 as usize] else {
            return Err(f.fail("expected an array"));
        };
        if !array.allocations.all_local {
            return Err(f.fail(&format!(
                "use `{name}` on a local array or assign a new array to state"
            )));
        }
        let position = |i| name == "splice" && i < 2 || name == "fill" && i > 0;
        let mut values = vec![];
        let sorted = if name == "sort" {
            Some(self.sorted(f, receiver, array.clone(), args.first().copied())?)
        } else {
            for (i, arg) in args.iter().enumerate() {
                values.push(if position(i) {
                    self.expr(f, arg)?
                } else {
                    self.expected(f, arg, element)?
                });
            }
            None
        };
        // Argument evaluation can write through an alias of the receiver.
        f.refresh(&mut array);
        for value in &mut values {
            f.refresh(value);
            array.trace.extend(value.trace.iter().cloned());
        }
        if let Some(sorted) = &sorted {
            array.trace.extend(sorted.trace.iter().cloned());
        }
        let ids: Vec<_> = values.iter().map(|value| value.id).collect();
        let zero = self.literal(f, TypeDef::Int, Literal::Int { value: 0 }).id;
        let target = array.id;
        let op = match name {
            "pop" => Operation::ArrayPop { array: target },
            "shift" => Operation::ArrayShift { array: target },
            "reverse" => Operation::ArrayReverse { array: target },
            "fill" => Operation::ArrayFill {
                array: target,
                value: ids[0],
                start: ids.get(1).copied().unwrap_or(zero),
                end: ids.get(2).copied(),
            },
            "unshift" => Operation::ArraySplice {
                array: target,
                start: zero,
                delete: zero,
                insert: ids,
            },
            // `sort` replaces every element, and `splice` without a count
            // removes everything from its start on.
            _ => Operation::ArraySplice {
                array: target,
                start: ids.first().copied().unwrap_or(zero),
                delete: match ids.get(1) {
                    Some(&count) => count,
                    None => self.array_length(f, array.clone()).id,
                },
                insert: ids.get(2..).unwrap_or_default().to_vec(),
            },
        };
        let elements = f.project(&array.allocations, Element);
        for (i, value) in values.iter().enumerate() {
            if !position(i) {
                f.store(&array.allocations, Element, &value.allocations);
            }
        }
        f.collection_write(&mut array, self.graph.budget)?;
        if matches!(name, "pop" | "shift") {
            return self.maybe_element(f, &array, op);
        }
        let result = f.push(array.ty, op, array.trace.clone());
        match name {
            "splice" => {
                f.store(&result.allocations, Element, &elements);
                Ok(result)
            }
            "unshift" => Ok(self.array_length(f, array)),
            _ => {
                if let Some(sorted) = sorted {
                    self.append_items(f, &array, sorted, None)?;
                }
                Ok(array)
            }
        }
    }

    /// Returns the sorted elements of `array` in a new array.
    fn sorted(
        &mut self,
        f: &mut Frame,
        receiver: &Ty,
        mut array: Value,
        comparator: Option<&'a Expression<'a>>,
    ) -> Result<Value> {
        let TypeDef::Array { element } = self.plan.types[array.ty.0 as usize] else {
            return Err(f.fail("expected an array"));
        };
        let Some(comparator) = comparator else {
            return match self.plan.types[element.0 as usize] {
                // The library sorts strings, and an enum's order is that of its strings.
                TypeDef::Enum { .. } => {
                    let item = receiver
                        .item()
                        .ok_or_else(|| f.fail("expected an array element"))?;
                    let string = self.ty(TypeDef::String);
                    let strings = self
                        .map_values(f, array, string, |this, inner, v| this.widen_enum(inner, v))?;
                    let sorted = TypeDef::Array { element: string };
                    let sorted = self.library(f, Op::ArrayToSorted, sorted, vec![strings]);
                    self.map_values(f, sorted, element, |this, inner, v| {
                        this.convert_checked_value(inner, v, element, Some(&item))
                    })
                }
                TypeDef::Number
                | TypeDef::String
                | TypeDef::Bool
                | TypeDef::Int
                | TypeDef::Unit => {
                    f.refresh(&mut array);
                    let sorted = TypeDef::Array { element };
                    Ok(self.library(f, Op::ArrayToSorted, sorted, vec![array]))
                }
                _ => Err(f.fail("provide a sorting comparator")),
            };
        };
        let start = self.literal(f, TypeDef::Int, Literal::Int { value: 0 }).id;
        let elements = f.project(&array.allocations, Element);
        let copy = Operation::ArraySlice {
            array: array.id,
            start,
            end: None,
        };
        let mut array = f.push(array.ty, copy, array.trace);
        f.store(&array.allocations, Element, &elements);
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
            let (compare, trace) = self.comparator(
                &f.file.clone(),
                comparator,
                wrapper,
                Some(ComparatorArray {
                    caller: f,
                    array: &wrapped,
                    wrapped: Some(element),
                }),
            )?;
            wrapped.trace.extend(trace);
            let sort = Operation::ArraySort {
                array: wrapped.id,
                compare,
                captures: vec![],
            };
            let sorted = f.push(wrapped.ty, sort, wrapped.trace);
            return self.map_values(f, sorted, element, |_, inner, v| {
                Ok(inner.column(&v, 0, element))
            });
        }
        let (compare, trace) = self.comparator(
            &f.file.clone(),
            comparator,
            element,
            Some(ComparatorArray {
                caller: f,
                array: &array,
                wrapped: None,
            }),
        )?;
        array.trace.extend(trace);
        let sort = Operation::ArraySort {
            array: array.id,
            compare,
            captures: vec![],
        };
        Ok(f.push(array.ty, sort, array.trace)
            .with_allocations(array.allocations))
    }

    fn append(&mut self, f: &mut Frame, out: &Value, value: Value) -> Trace {
        f.store(&out.allocations, Element, &value.allocations);
        f.push(
            self.ty(TypeDef::Int),
            Operation::ArrayPush {
                array: out.id,
                value: value.id,
            },
            value.trace,
        )
        .trace
    }

    fn append_items(
        &mut self,
        f: &mut Frame,
        out: &Value,
        items: Value,
        checked: Option<&Ty>,
    ) -> Result<Trace> {
        self.iterate(f, items.clone(), None, |this, inner, item| {
            let item = this.array_item(inner, out, item, checked)?;
            Ok(this.append(inner, out, item))
        })?;
        Ok(items.trace)
    }
}
