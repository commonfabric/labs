//! Splits a row callback into the work its rows share and the work each row
//! repeats. The shared part becomes one function that runs before the first
//! row. Its results reach the callback as arguments.

use super::*;
use std::ops::ControlFlow::{Break, Continue};

/// Attempts to share work written inside the callback before only sharing
/// what precedes it.
const MAX_ATTEMPTS: usize = 8;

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

struct Split {
    /// Whether the rows share each instruction.
    shared: Vec<bool>,
    /// Assigned variables whose final shared value a row reads.
    locals: Set<LocalId>,
}

/// The blocks inside an operation, at any depth.
fn nested(op: &Operation) -> Vec<&Block> {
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
    /// their collections.
    pub(super) fn share_row_work(
        &mut self,
        f: &mut Frame,
        callback: usize,
        arguments: &mut Vec<QueryArgument>,
    ) -> Result<Option<FunctionId>> {
        let mut size = 0;
        let mut pending = vec![&f.block];
        while let Some(block) = pending.pop() {
            size += 1 + block.instructions.len();
            for ins in &block.instructions {
                ins.operation.push_blocks(&mut pending);
            }
        }
        self.graph.budget.charge(&f.file, size)?;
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
            self.graph.budget.charge(&f.file, 4 * size)?;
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
        let assigned = locals
            .into_iter()
            .map(|id| (id, assigned[id.0 as usize]))
            .collect::<Vec<_>>();
        let mut columns = passed
            .iter()
            .map(|id| types[id.0 as usize])
            .chain(assigned.iter().map(|(_, ty)| *ty))
            .collect::<Vec<_>>();
        // Work whose value no row uses can still fail. A placeholder keeps the
        // function among the arguments, so that the operator calls it.
        let placeholder = columns.is_empty().then(|| self.ty(TypeDef::Bool));
        columns.extend(placeholder);
        let count = columns.len() as u32;
        let record = self.ty(TypeDef::Record {
            fields: (0..)
                .zip(&columns)
                .map(|(field, &ty)| {
                    let ty = FieldType {
                        ty,
                        optional: false,
                        requires_integrity: None,
                    };
                    (field, ty)
                })
                .collect(),
        });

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
        row_ids.extend(
            passed
                .iter()
                .zip(inputs..)
                .map(|(&id, slot)| (id, ValueId(slot))),
        );
        f.block.parameters.extend(columns);
        f.block.parameters.push(item);

        let mut row = vec![];
        for (&(local, _), slot) in assigned.iter().zip(inputs + passed.len() as u32..) {
            row.push(Instruction {
                result: None,
                operation: Operation::LocalSet {
                    local,
                    value: ValueId(slot),
                },
            });
        }
        let mut row_next = inputs + count + 1;
        let mut row_exits = false;
        let mut once_next = inputs;
        let renumber = |ins: &mut Instruction, ids: &Map<ValueId, ValueId>| {
            operands(&mut ins.operation, |id| *id = ids[id])
        };
        for (i, mut ins) in std::mem::take(&mut f.block.instructions)
            .into_iter()
            .enumerate()
        {
            if !row_exits && ins.operation.merges_values() && ins.operation.may_exit_function() {
                row_exits = true;
                if shared[i] && !repeated[i] {
                    row.extend(self.passed_exit(row_next));
                    row_next += 1;
                }
            }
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

        let mut fields = passed.iter().map(|id| once_ids[id]).collect::<Vec<_>>();
        for (local, ty) in assigned {
            once.block.instructions.push(Instruction {
                result: Some(ty),
                operation: Operation::LocalGet { local },
            });
            fields.push(ValueId(once_next));
            once_next += 1;
        }
        if let Some(ty) = placeholder {
            let constant = self.constant(ty, Literal::Bool { value: false });
            once.block.instructions.push(Instruction {
                result: Some(ty),
                operation: Operation::Constant { constant },
            });
            fields.push(ValueId(once_next));
            once_next += 1;
        }
        once.block.instructions.push(Instruction {
            result: Some(record),
            operation: Operation::RecordNew {
                fields: (0..)
                    .zip(fields)
                    .map(|(field, value)| RecordEntry { field, value })
                    .collect(),
            },
        });
        once.block.exit = Exit::Return {
            value: Some(ValueId(once_next)),
        };
        // Both functions keep their parameters, which match the operator's
        // arguments by position.
        let functions = &self.plan.functions;
        compact_block(functions, &mut once.block, (0..inputs).map(ValueId))?;
        compact_block(functions, &mut f.block, (0..=inputs + count).map(ValueId))?;
        let function = self.finish(once, record, false)?;
        arguments.extend((0..count).map(|field| QueryArgument::Shared { function, field }));
        Ok(Some(function))
    }

    /// Marks where a row passed a step that can leave the function and that
    /// the rows share. A value that a row produces after such a step depends
    /// on not having left, and so it cannot count as written by its author.
    fn passed_exit(&mut self, next: u32) -> [Instruction; 2] {
        let ty = self.ty(TypeDef::Bool);
        let constant = self.constant(ty, Literal::Bool { value: false });
        let arm = |exit| {
            Box::new(Arm {
                arguments: vec![],
                body: Block {
                    parameters: vec![],
                    result: None,
                    instructions: vec![],
                    exit,
                },
            })
        };
        [
            Instruction {
                result: Some(ty),
                operation: Operation::Constant { constant },
            },
            Instruction {
                result: None,
                operation: Operation::If {
                    condition: ValueId(next),
                    yes: arm(Exit::InvalidValue),
                    no: arm(Exit::Yield { value: None }),
                },
            },
        ]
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
