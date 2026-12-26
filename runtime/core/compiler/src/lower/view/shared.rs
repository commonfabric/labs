//! Splits a row callback into the work its rows share and the work each row
//! repeats. The shared part becomes one function that runs before the first
//! row. Its results reach the callback as arguments.

use super::*;
use std::ops::ControlFlow::{Break, Continue};

/// Attempts to share work written inside the callback before only sharing
/// what precedes it.
const MAX_ATTEMPTS: usize = 8;

/// The work for sharing in a build, in instructions looked at. It is fixed, so
/// sharing cannot use up the budget of the build. The rows of a list that needs
/// more than is left repeat all their work.
pub(in crate::lower) const TOTAL_WORK: usize = 1 << 18;

/// How a row obtains a value that does not depend on it.
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum Work {
    /// A fixed number of scalar steps. Each row repeats them, which leaves
    /// direct uses of an input visible to editors, links and index reads.
    Repeat,
    /// Joins an existing shared function but does not call for a new one.
    Pass,
    /// Depends on the size of a collection. The rows always share it.
    Share,
}

/// Where the function that the rows share finds a value for them.
#[derive(Clone, Copy)]
enum Source {
    /// The result of an instruction.
    Value(ValueId),
    /// The final value of an assigned variable.
    Variable(LocalId),
    /// Work whose value no row uses can still fail. A placeholder keeps the
    /// function among the arguments, so that the operator calls it.
    Placeholder,
}

struct Split {
    /// Whether the rows share each instruction.
    shared: Vec<bool>,
    /// Assigned variables whose final shared value a row reads.
    locals: Set<LocalId>,
}

/// The blocks inside an operation, at any depth.
pub(super) fn nested(op: &Operation) -> Vec<&Block> {
    let mut found = vec![];
    op.push_blocks(&mut found);
    let mut next = 0;
    while let Some(&block) = found.get(next) {
        for ins in &block.instructions {
            ins.operation.push_blocks(&mut found);
        }
        next += 1;
    }
    found
}

/// The variables an operation reads and assigns.
fn locals(op: &Operation) -> (Set<LocalId>, Set<LocalId>) {
    let (mut reads, mut writes) = (Set::new(), Set::new());
    let inner = nested(op).into_iter().flat_map(|b| &b.instructions);
    for op in inner.map(|ins| &ins.operation).chain([op]) {
        match op {
            Operation::LocalGet { local } => reads.insert(*local),
            Operation::LocalSet { local, .. } => writes.insert(*local),
            _ => continue,
        };
    }
    (reads, writes)
}

/// The verifier learns from these steps which case of an optional value or a
/// union a nested block receives. It learns nothing from a value passed in.
fn names_case(op: &Operation) -> bool {
    matches!(
        op,
        Operation::OptionalSome { .. }
            | Operation::OptionalNone
            | Operation::OptionalIsSome { .. }
            | Operation::UnionNew { .. }
    )
}

struct Costs<'p> {
    plan: &'p ExecutablePlan,
    functions: Map<FunctionId, Work>,
}

impl Costs<'_> {
    fn collection(&self, ty: TypeId) -> bool {
        matches!(
            self.plan.types[ty.0 as usize],
            TypeDef::Array { .. } | TypeDef::Map { .. } | TypeDef::Set { .. }
        )
    }

    fn block(&mut self, block: &Block) -> Work {
        let mut types = block.parameters.clone();
        let mut most = Work::Repeat;
        for ins in &block.instructions {
            most = most.max(self.operation(&ins.operation, &types, ins.result));
            if most == Work::Share {
                break;
            }
            types.extend(ins.result);
        }
        most
    }

    fn operation(&mut self, op: &Operation, types: &[TypeId], result: Option<TypeId>) -> Work {
        use Operation::*;
        match op {
            Loop { .. }
            | ArrayConcat { .. }
            | ArraySlice { .. }
            | MapEntries { .. }
            | SetValues { .. }
            | SearchRanks { .. }
            | Distance { .. }
            | ToVector { .. }
            | RowScan { .. }
            | RowSeek { .. }
            | Query { .. }
            | QueryRef { .. }
            | TextSearch { .. }
            | Nearest { .. }
            | CollectionRead { .. }
            | CollectionPointRead { .. }
            | OutputRead { .. } => Work::Share,
            Library {
                op,
                arguments,
                regex,
            } => {
                let query = matches!(op.member_parts(), Some((LibraryOpId::MEMBER_QUERY, ..)));
                let mut used = arguments
                    .iter()
                    .map(|id| types[id.0 as usize])
                    .chain(result);
                if query || regex.is_some() || used.any(|ty| self.collection(ty)) {
                    Work::Share
                } else {
                    Work::Pass
                }
            }
            Call { function, .. } => {
                if let Some(&work) = self.functions.get(function) {
                    return work;
                }
                let body = &self.plan.functions[function.0 as usize].body;
                let work = self.block(body).max(Work::Pass);
                self.functions.insert(*function, work);
                work
            }
            LocalGet { .. }
            | LocalSet { .. }
            | ArrayNew { .. }
            | MapNew { .. }
            | SetNew { .. }
            | ArrayPush { .. }
            | MapSet { .. }
            | SetAdd { .. } => Work::Pass,
            op if collection_target(op).is_some() => Work::Share,
            op => {
                let mut inner = vec![];
                op.push_blocks(&mut inner);
                let work = inner.into_iter().map(|block| self.block(block));
                work.max().unwrap_or(Work::Repeat)
            }
        }
    }
}

impl Lower<'_, '_> {
    fn may_hold_collection(&self, ty: TypeId) -> bool {
        !matches!(
            self.plan.types[ty.0 as usize],
            TypeDef::Unit
                | TypeDef::Bool
                | TypeDef::Number
                | TypeDef::Int
                | TypeDef::Decimal { .. }
                | TypeDef::String
                | TypeDef::Enum { .. }
                | TypeDef::Principal
                | TypeDef::Time
                | TypeDef::Date
                | TypeDef::Reference { .. }
        )
    }

    /// Moves the work that does not depend on the last parameter into a
    /// function of the others, which it returns. That function's results
    /// become `arguments` that precede the last parameter. The instructions
    /// up to `callback` come from the pattern's body, and no row changes
    /// their collections. The callback is written at `span`. The new function
    /// computes first what the `public` columns of a row need.
    pub(super) fn share_row_work(
        &mut self,
        f: &mut Frame,
        span: Span,
        callback: usize,
        arguments: &mut Vec<QueryArgument>,
        public: &Set<u32>,
    ) -> Result<Option<FunctionId>> {
        let mut size = 0;
        let mut pending = vec![&f.block];
        while let Some(block) = pending.pop() {
            size += 1 + block.instructions.len();
            for ins in &block.instructions {
                ins.operation.push_blocks(&mut pending);
            }
        }
        if !self.charge_share_work(f, span, size) {
            return Ok(None);
        }
        let mut costs = Costs {
            plan: &self.plan,
            functions: Map::new(),
        };
        let mut types = f.block.parameters.clone();
        let mut work = vec![];
        for ins in &f.block.instructions {
            work.push(costs.operation(&ins.operation, &types, ins.result));
            types.extend(ins.result);
        }
        if !work.contains(&Work::Share) {
            return Ok(None);
        }

        let mut operands_of = vec![];
        for ins in &mut f.block.instructions {
            let mut used = vec![];
            operands(&mut ins.operation, |id| used.push(*id))?;
            operands_of.push(used);
        }
        let mut pinned = Set::new();
        let end = f.block.instructions.len();
        let mut limit = end;
        let mut attempts = 0;
        let Split { shared, locals } = loop {
            if !self.charge_share_work(f, span, 4 * size) {
                return Ok(None);
            }
            let known = pinned.len();
            if let Some(split) = self.split(&f.block, &operands_of, (callback, limit), &mut pinned)
            {
                break split;
            }
            if limit == callback {
                return Ok(None);
            }
            attempts += 1;
            if attempts == MAX_ATTEMPTS || pinned.len() == known {
                limit = callback;
            }
        };
        if !shared
            .iter()
            .zip(&work)
            .any(|(shared, work)| *shared && *work == Work::Share)
        {
            return Ok(None);
        }

        // A row can repeat a scalar step whose own inputs are all direct.
        let inputs = f.block.parameters.len() as u32 - 1;
        let mut direct = (0..inputs).map(ValueId).collect::<Set<_>>();
        let mut results = vec![];
        let mut next = inputs + 1;
        for (i, ins) in f.block.instructions.iter().enumerate() {
            let result = ins.result.map(|_| ValueId(next));
            next += u32::from(result.is_some());
            if shared[i]
                && work[i] == Work::Repeat
                && operands_of[i].iter().all(|id| direct.contains(id))
            {
                direct.extend(result);
            }
            results.push(result);
        }
        // Follow the uses back from the rows to the steps they repeat and
        // the values they receive.
        let mut needed = Set::new();
        if let Exit::Return { value } = &f.block.exit {
            needed.extend(value);
        }
        let mut repeated = vec![false; end];
        let mut passed = vec![];
        for (i, result) in results.iter().enumerate().rev() {
            if shared[i] {
                let Some(id) = result.filter(|id| needed.contains(id)) else {
                    continue;
                };
                if !direct.contains(&id) && !names_case(&f.block.instructions[i].operation) {
                    passed.push(id);
                    continue;
                }
                repeated[i] = true;
            }
            needed.extend(operands_of[i].iter().copied());
        }
        passed.reverse();

        let assigned = &self.plan.functions[f.id.0 as usize].locals;
        let mut columns = passed
            .into_iter()
            .map(|id| (Source::Value(id), types[id.0 as usize]))
            .chain(
                locals
                    .into_iter()
                    .map(|id| (Source::Variable(id), assigned[id.0 as usize])),
            )
            .collect::<Vec<_>>();
        if columns.is_empty() {
            columns.push((Source::Placeholder, self.ty(TypeDef::Bool)));
        }
        let room = MAX_PARAMETERS.saturating_sub(inputs as usize + 1);
        let Some(packed) = self.pack(&mut columns, room) else {
            self.repeats(f, span, "its rows use too many values from outside the row");
            return Ok(None);
        };
        let packed_type =
            (!packed.is_empty()).then(|| self.record(packed.iter().map(|(_, ty)| *ty)));
        let count = (columns.len() + usize::from(packed_type.is_some())) as u32;
        let fields = columns.iter().map(|(_, ty)| *ty).chain(packed_type);
        let record = self.record(fields);

        let mut once = self.frame(&f.file, true);
        self.plan.functions[once.id.0 as usize].locals =
            self.plan.functions[f.id.0 as usize].locals.clone();
        let item = f.block.parameters.pop().unwrap();
        once.block.parameters = f.block.parameters.clone();
        let mut once_ids = (0..inputs)
            .map(|id| (ValueId(id), ValueId(id)))
            .collect::<Map<_, _>>();
        let mut row_ids = once_ids.clone();
        row_ids.insert(ValueId(inputs), ValueId(inputs + count));
        f.block
            .parameters
            .extend(columns.iter().map(|(_, ty)| *ty).chain(packed_type));
        f.block.parameters.push(item);

        let mut row = vec![];
        let mut row_next = inputs + count + 1;
        let mut received = (inputs..)
            .zip(&columns)
            .map(|(slot, (source, _))| (*source, ValueId(slot)))
            .collect::<Vec<_>>();
        for (field, &(source, ty)) in (0..).zip(&packed) {
            row.push(Instruction {
                result: Some(ty),
                operation: Operation::RecordGet {
                    record: ValueId(inputs + count - 1),
                    field,
                },
            });
            received.push((source, ValueId(row_next)));
            row_next += 1;
        }
        for (source, value) in received {
            match source {
                Source::Value(id) => {
                    row_ids.insert(id, value);
                }
                Source::Variable(local) => row.push(Instruction {
                    result: None,
                    operation: Operation::LocalSet { local, value },
                }),
                Source::Placeholder => {}
            }
        }
        let mut once_next = inputs;
        let renumber = |ins: &mut Instruction, ids: &Map<ValueId, ValueId>| {
            operands(&mut ins.operation, |id| *id = ids[id])
        };
        for (i, mut ins) in std::mem::take(&mut f.block.instructions)
            .into_iter()
            .enumerate()
        {
            if repeated[i] || !shared[i] {
                let mut ins = ins.clone();
                renumber(&mut ins, &row_ids)?;
                if let Some(id) = results[i] {
                    row_ids.insert(id, ValueId(row_next));
                    row_next += 1;
                }
                row.push(ins);
            }
            if shared[i] {
                renumber(&mut ins, &once_ids)?;
                if let Some(id) = results[i] {
                    once_ids.insert(id, ValueId(once_next));
                    once_next += 1;
                }
                once.block.instructions.push(ins);
            }
        }
        f.block.instructions = row;
        if let Exit::Return { value: Some(id) } = &mut f.block.exit {
            *id = row_ids[id];
        }

        let mut push = |ty, operation| {
            once.block.instructions.push(Instruction {
                result: Some(ty),
                operation,
            });
            once_next += 1;
            ValueId(once_next - 1)
        };
        let mut results = |sources: &[(Source, TypeId)]| {
            let value = |&(source, ty): &(Source, TypeId)| match source {
                Source::Value(id) => once_ids[&id],
                Source::Variable(local) => push(ty, Operation::LocalGet { local }),
                Source::Placeholder => {
                    let value = Literal::Bool { value: false };
                    let constant = self.constant(ty, value);
                    push(ty, Operation::Constant { constant })
                }
            };
            sources.iter().map(value).collect::<Vec<_>>()
        };
        let record_new = |values: Vec<ValueId>| Operation::RecordNew {
            fields: (0..)
                .zip(values)
                .map(|(field, value)| RecordEntry { field, value })
                .collect(),
        };
        let mut values = results(&columns);
        if let Some(ty) = packed_type {
            let packed = record_new(results(&packed));
            values.push(push(ty, packed));
        }
        let result = push(record, record_new(values));
        once.block.exit = Exit::Return {
            value: Some(result),
        };
        // Both functions keep their parameters, which match the operator's
        // arguments by position.
        let functions = &self.plan.functions;
        compact_block(functions, &mut once.block, (0..inputs).map(ValueId))?;
        compact_block(functions, &mut f.block, (0..=inputs + count).map(ValueId))?;
        // The last column can be a record that private values are packed in.
        let received = inputs..inputs + columns.len() as u32;
        // If the row can end, its values keep their order here also.
        let early = if first::can_end(&f.block) {
            Set::new()
        } else {
            first::parameters_of(&mut f.block, public)?
        };
        let early = received
            .zip(0..)
            .filter(|(slot, _)| early.contains(&ValueId(*slot)));
        self.compute_first(&mut once, &early.map(|(_, field)| field).collect())?;
        let function = self.finish(once, record, false)?;
        arguments.extend((0..count).map(|field| QueryArgument::Shared { function, field }));
        Ok(Some(function))
    }

    /// Takes this amount from what is left of `TOTAL_WORK`, if it is enough.
    fn charge_share_work(&mut self, f: &Frame, span: Span, amount: usize) -> bool {
        let left = self.share_work.checked_sub(amount);
        if let Some(left) = left {
            self.share_work = left;
        } else {
            self.repeats(
                f,
                span,
                "the pattern has too much code in and above its lists",
            );
        }
        left.is_some()
    }

    /// Reports a list whose rows do not share their work.
    fn repeats(&mut self, f: &Frame, span: Span, reason: &str) {
        self.notice(
            &f.file,
            span,
            "PLAN-106",
            &format!("Each row of this list calculates every value it uses, also those that are the same for all rows, because {reason}."),
        );
    }

    /// While a function runs, a list of rows can be longer than an array value.
    /// An argument can carry such a list, but no record can hold it.
    fn is_list_of_rows(&self, ty: TypeId) -> bool {
        let types = &self.plan.types;
        matches!(types[ty.0 as usize], TypeDef::Array { element }
            if matches!(types[element.0 as usize], TypeDef::Reference { .. }))
    }

    /// The type of a record of these values, in order.
    fn record(&mut self, types: impl Iterator<Item = TypeId>) -> TypeId {
        let field = |ty| FieldType {
            ty,
            optional: false,
            requires_integrity: None,
        };
        self.ty(TypeDef::Record {
            fields: (0..).zip(types.map(field)).collect(),
        })
    }

    /// Takes the values out of `columns` that a row must receive in one record,
    /// because its function has `room` for fewer arguments. Returns `None` if
    /// too many of them are lists of rows.
    fn pack(
        &self,
        columns: &mut Vec<(Source, TypeId)>,
        room: usize,
    ) -> Option<Vec<(Source, TypeId)>> {
        if columns.len() <= room {
            return Some(vec![]);
        }
        // The record takes the place of one value.
        let excess = columns.len() + 1 - room;
        // A value in the record takes on the label of the shared work after it.
        // Starting with the last value leaves the least of that work.
        let mut order = (0..columns.len())
            .rev()
            .filter(|&i| !self.is_list_of_rows(columns[i].1))
            .collect::<Vec<_>>();
        order.sort_by_key(|&i| self.may_hold_collection(columns[i].1));
        let chosen = order.get(..excess)?.iter().copied().collect::<Set<_>>();
        let mut packed = vec![];
        let mut index = 0;
        columns.retain(|column| {
            let take = chosen.contains(&index);
            packed.extend(take.then_some(*column));
            index += 1;
            !take
        });
        Some(packed)
    }

    /// Chooses the instructions to share. If a row changes a collection that
    /// this choice shares, pins the instruction that made it instead.
    /// Instructions from `limit` on stay with the row.
    fn split(
        &self,
        block: &Block,
        operands_of: &[Vec<ValueId>],
        (callback, limit): (usize, usize),
        pinned: &mut Set<usize>,
    ) -> Option<Split> {
        let mut effects = ProjectionEffects::writes(&self.plan.functions);
        let item = block.parameters.len() as u32 - 1;
        let mut next = item + 1;
        let mut row_values = Set::from([ValueId(item)]);
        // Collections the callback made since the last instruction of a row.
        let mut fresh = Set::new();
        // Collections one row made for itself.
        let mut owned = Set::new();
        let mut allocations = Map::new();
        let mut shared = vec![];
        let mut assigned = Map::new();
        let mut read = Map::new();
        let mut row_assigned = Set::new();
        let mut writes = false;
        let mut exposed = false;
        let mut retry = false;
        for (i, ins) in block.instructions.iter().enumerate() {
            let op = &ins.operation;
            let result = ins.result.map(|_| ValueId(next));
            next += u32::from(result.is_some());
            let own = i >= callback;
            let returned =
                matches!(block.exit, Exit::Return { value } if value.is_some() && value == result);
            // Work after an early return might not run for any row.
            let mut inner = nested(op).into_iter();
            if inner.any(|block| matches!(block.exit, Exit::Return { .. })) {
                return None;
            }
            let (reads, sets) = locals(op);
            let mut row = i >= limit
                || own && returned
                || pinned.contains(&i)
                || reads.iter().any(|local| row_assigned.contains(local))
                || operands_of[i].iter().any(|id| row_values.contains(id))
                || matches!(op, Operation::Embedding { .. } | Operation::Issue { .. });
            // A later write would change what an earlier row instruction read.
            if own && !row {
                match effects.operation(op, &|id| fresh.contains(id)) {
                    Continue(true) => fresh.extend(result),
                    Continue(false) => {}
                    Break(()) => row = true,
                }
            }
            if row {
                // The rows depend on values the body calculated in order.
                if !own {
                    return None;
                }
                fresh.clear();
                match effects.operation(op, &|id| owned.contains(id)) {
                    Continue(true) => owned.extend(result),
                    Continue(false) => {}
                    Break(()) => {
                        writes = true;
                        for id in &operands_of[i] {
                            if let Some(&at) = allocations.get(id) {
                                retry |= pinned.insert(at);
                            }
                        }
                    }
                }
                row_values.extend(result);
                for local in reads {
                    read.entry(local).or_insert(i);
                }
                row_assigned.extend(sets);
            } else {
                if own && function::allocates_collection(op) {
                    allocations.extend(result.map(|id| (id, i)));
                }
                exposed |= own && ins.result.is_some_and(|ty| self.may_hold_collection(ty));
                for local in reads {
                    assigned.entry(local).or_insert(None);
                }
                for local in sets {
                    assigned.insert(local, Some(i));
                }
            }
            shared.push(!row);
        }
        // A row can read a shared variable only after its last assignment.
        let shareable = assigned.iter().all(|(local, last)| {
            let first = read.get(local).copied();
            !row_assigned.contains(local) && first.is_none_or(|first| *last < Some(first))
        });
        // A write to an unknown collection could reach one the rows share.
        if retry || !shareable || writes && exposed {
            return None;
        }
        let locals = assigned
            .into_iter()
            .filter(|(local, last)| last.is_some() && read.contains_key(local))
            .map(|(local, _)| local)
            .collect();
        Some(Split { shared, locals })
    }
}
