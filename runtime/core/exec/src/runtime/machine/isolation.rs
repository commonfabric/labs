//! Keeps a failure and a condition within the expression of a view that has it.

use super::*;

/// What each instruction can decide besides its result, or `None` for one that
/// can leave its block. It follows from the plan alone, so it is the same for
/// all values. Each instruction is examined once in a run. The plan holds it
/// for that long, so its address names it.
pub(super) type Expressions = HashMap<*const Operation, Option<Rc<Decides>>>;

pub(super) struct Decides {
    /// The variables that it can assign.
    assigned: Vec<LocalId>,
    /// Whether it can change a collection from outside of it.
    changes: bool,
}

impl Machine<'_, '_, '_> {
    /// Makes the failed instruction's result unavailable (VIEW-79), and with
    /// it every collection and variable that the instruction could have
    /// changed. The failure passes to the enclosing instruction where this one
    /// could have left its block, since what follows may then not run, and
    /// where it has nothing to make unavailable, as a call of a function that
    /// only checks its arguments does, or has a `throw` of its own. Such a
    /// failure ends at a result.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(super) fn isolate(&mut self, stack: &mut Vec<Frame<'_>>, failure: Failure) -> Step<()> {
        let Some(reason) = failure.reason() else {
            return Err(failure);
        };
        // What follows in this function depends on where the work stopped.
        self.branch_on()?;
        let mut result = self.result(Value::Reason(reason), false)?;
        let mut checked = false;
        while let Some(frame) = stack.last_mut() {
            let failed = frame
                .next
                .checked_sub(1)
                .and_then(|at| frame.block.instructions.get(at))
                .filter(|instruction| !instruction.operation.may_leave_block());
            if let Some(instruction) = failed {
                let changed = self.spoil_changes(frame, &instruction.operation, &mut result)?;
                checked |= instruction.operation.may_throw();
                if instruction.result.is_some() || (changed && !checked) {
                    return self.publish(frame, Some(result));
                }
                checked = true;
            } else if frame.next > frame.block.instructions.len() {
                checked |= matches!(frame.block.exit, Exit::Fault { .. });
            }
            stack.pop();
        }
        Err(failure)
    }

    /// Leaves what an expression of a view branched on with the expression. The
    /// label goes to its result, to the variables that it can assign and, if it
    /// can change a collection, to every collection that there is. The
    /// expressions after it do not depend on it (LABEL-31), unless it can leave
    /// its block, or has no result, since a failure in it can end more than
    /// itself.
    ///
    /// A change branches on the value through which it reaches the collection.
    /// So what chose that collection earlier is in the label, and covers those
    /// that it did not choose, in whichever block they are.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(super) fn end_expression(&mut self, stack: &mut [Frame<'_>]) -> Step<()> {
        let decided = self.branch_label();
        let Some(frame) = stack.last_mut() else {
            return Ok(());
        };
        let Some(before) = frame.before.take().filter(|before| *before != decided) else {
            return Ok(());
        };
        let instruction = &frame.block.instructions[frame.next - 1];
        if instruction.result.is_none() {
            return Ok(());
        }
        let operation: *const Operation = &instruction.operation;
        let decides = match self.expressions.get(&operation) {
            Some(known) => known.clone(),
            None => {
                let decides = self.decides(frame, &instruction.operation)?.map(Rc::new);
                self.expressions.insert(operation, decides.clone());
                decides
            }
        };
        let Some(decides) = decides else {
            return Ok(());
        };
        if decides.changes {
            self.label_collections()?;
        }
        for local in &decides.assigned {
            // The verifier refuses a plan that reads a variable without a value.
            if let Some(slot) = &mut frame.locals.borrow_mut()[local.0 as usize] {
                self.branch_into(&mut slot.datum.label)?;
            }
        }
        self.branch = Some(before);
        Ok(())
    }

    /// Adds what the run branched on to the label of each collection that it made
    /// so far. The label of a collection never loses anything, so one that has
    /// the addition already is not visited again. A loop stays linear with that.
    fn label_collections(&mut self) -> Step<()> {
        let count = self.collections.len();
        let label = self.branch_label();
        let mut known = self
            .labelled
            .iter_mut()
            .filter(|(known, _)| *known == label);
        let from = match known.next() {
            Some((_, labelled)) => std::mem::replace(labelled, count),
            None => {
                self.labelled.push((label, count));
                0
            }
        };
        self.charge((count - from) as u64)?;
        for index in from..count {
            let collection = self.collections[index].clone();
            self.branch_into(&mut collection.borrow_mut().datum.label)?;
        }
        Ok(())
    }

    fn decides(&mut self, frame: &Frame<'_>, operation: &Operation) -> Step<Option<Decides>> {
        if operation.may_leave_block() {
            return Ok(None);
        }
        let mut changes = Changes::new(self.plan);
        let (held, locals) = changes.holding(frame);
        let nothing = vec![false; held.len()];
        let found = changes.operation(operation, &held, None)
            || locals
                .iter()
                .any(|&local| changes.operation(operation, &nothing, Some(local)));
        self.charge(changes.steps)?;
        Ok(Some(Decides {
            assigned: operation.assigned_locals(),
            changes: found,
        }))
    }

    /// Makes each collection and variable unavailable that the instruction
    /// could have changed. Reports whether the plan has one. What led to such a
    /// collection also decided which one is unavailable now, so its label joins
    /// that of the failure.
    fn spoil_changes(
        &mut self,
        frame: &Frame<'_>,
        operation: &Operation,
        result: &mut Slot,
    ) -> Step<bool> {
        let mut changes = Changes::new(self.plan);
        let (holding, locals) = changes.holding(frame);
        let mut held = vec![false; holding.len()];
        let mut found = Vec::new();
        for (index, holds) in holding.into_iter().enumerate() {
            held[index] = holds;
            if holds && changes.operation(operation, &held, None) {
                found.push(frame.slots.get(index).cloned());
            }
            held[index] = false;
        }
        for local in locals {
            if changes.operation(operation, &held, Some(local)) {
                found.push(frame.locals.borrow()[local.0 as usize].clone());
            }
        }
        self.charge(changes.steps)?;
        let assigned = operation.assigned_locals();
        let changed = !found.is_empty() || !assigned.is_empty();
        let found: Vec<Slot> = found.into_iter().flatten().collect();
        self.branch_on_references(&found)?;
        self.branch_into(&mut result.datum.label)?;
        for local in &assigned {
            frame.locals.borrow_mut()[local.0 as usize] = Some(result.clone());
        }
        self.each_collection(&found, |_, local| {
            *local = LocalCollection::new(result.datum.clone());
            Ok(())
        })?;
        Ok(changed)
    }

    /// Branches on everything that these values lead to.
    fn branch_on_references(&mut self, slots: &[Slot]) -> Step<()> {
        let mut held: Vec<_> = slots.iter().map(|slot| slot.datum.clone()).collect();
        self.each_collection(slots, |_, local| {
            held.push(local.datum.clone());
            Ok(())
        })?;
        let mut branch = self.branch_label();
        while let Some(datum) = held.pop() {
            self.charge(1)?;
            branch = self.labels.observe(&branch, &datum.label)?;
            held.extend(datum.value.children().cloned());
        }
        self.branch = Some(branch);
        Ok(())
    }

    /// Reports whether a function asks if this parameter is available
    /// (VIEW-81). It then runs without the value, and fails where it needs it.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(super) fn guards(&mut self, function: FunctionId, parameter: usize) -> Step<bool> {
        let mut held = vec![false; parameter];
        held.push(true);
        let mut guards = Guards {
            plan: self.plan,
            calls: Vec::new(),
            steps: 0,
        };
        let found = guards.call(function, &held);
        self.charge(guards.steps)?;
        Ok(found)
    }

    /// Visits once each collection that can be reached from the slots.
    fn each_collection(
        &mut self,
        slots: &[Slot],
        mut visit: impl FnMut(&mut Self, &mut LocalCollection) -> Step<()>,
    ) -> Step<()> {
        let mut cells: Vec<_> = slots.iter().flat_map(|s| s.mutable.clone()).collect();
        let mut held: Vec<_> = slots.iter().map(|slot| slot.datum.clone()).collect();
        let mut seen = std::collections::HashSet::new();
        loop {
            while let Some(datum) = held.pop() {
                self.charge(1)?;
                if datum.has_aliases() {
                    cells.extend(datum.alias.as_ref().and_then(std::rc::Weak::upgrade));
                    held.extend(datum.children().cloned());
                }
            }
            let Some(cell) = cells.pop() else {
                return Ok(());
            };
            if seen.insert(Rc::as_ptr(&cell)) {
                held.push(cell.borrow().datum.clone());
                visit(self, &mut cell.borrow_mut())?;
            }
        }
    }
}

/// Bounds the analysis of one instruction. A larger one counts as a change.
const MAX_STEPS: u64 = 10_000;

/// Finds out whether code asks if a parameter is available. A parameter that
/// is stored in a variable counts, since the variable is not followed.
struct Guards<'p> {
    plan: &'p ExecutablePlan,
    calls: Vec<FunctionId>,
    steps: u64,
}

impl Guards<'_> {
    /// `held` marks the leading values of the block that are the parameter.
    fn block(&mut self, block: &Block, held: &[bool]) -> bool {
        use Operation::*;
        let at = |id: &ValueId| held.get(id.0 as usize) == Some(&true);
        let passed = |ids: &[ValueId]| ids.iter().map(at).collect::<Vec<_>>();
        block.instructions.iter().any(|instruction| {
            self.steps += 1;
            let mut arm = |arm: &Arm| self.block(&arm.body, &passed(&arm.arguments));
            match &instruction.operation {
                Library { op, arguments, .. } => {
                    *op == LibraryOpId::UNAVAILABLE && arguments.iter().any(at)
                }
                ReasonIs { value, .. } | LocalSet { value, .. } => at(value),
                Block { arm: body } => arm(body),
                If { yes, no, .. } => arm(yes) || arm(no),
                Switch { arms, default, .. } => arms.values().chain(default.as_deref()).any(arm),
                Loop { initial, body } => self.block(body, &passed(initial)),
                Call {
                    function,
                    arguments,
                } => self.call(*function, &passed(arguments)),
                _ => false,
            }
        })
    }

    fn call(&mut self, id: FunctionId, held: &[bool]) -> bool {
        if !held.contains(&true) || self.calls.contains(&id) {
            return false;
        }
        if self.calls.len() >= MAX_CALLS || self.steps > MAX_STEPS {
            return true;
        }
        // The call itself refuses a function that the plan does not have.
        let Some(function) = self.plan.functions.get(id.0 as usize) else {
            return true;
        };
        self.calls.push(id);
        let found = self.block(&function.body, held);
        self.calls.pop();
        found
    }
}

/// Finds out whether code can change a collection that a value or a variable
/// holds. What it does not follow, such as a value stored in a variable or in
/// another collection, counts as a change.
struct Changes<'p> {
    plan: &'p ExecutablePlan,
    /// The parameters of each enclosing block that hold the collection.
    blocks: Vec<Vec<bool>>,
    calls: Vec<FunctionId>,
    steps: u64,
}

impl<'p> Changes<'p> {
    fn new(plan: &'p ExecutablePlan) -> Self {
        Self {
            plan,
            blocks: Vec::new(),
            calls: Vec::new(),
            steps: 0,
        }
    }

    /// The values so far and the variables that can hold a collection, by type.
    fn holding(&mut self, frame: &Frame<'_>) -> (Vec<bool>, Vec<LocalId>) {
        let results = frame.block.instructions.iter().filter_map(|i| i.result);
        let types = frame.block.parameters.iter().copied().chain(results);
        // The instruction's own result can be there already.
        let types = types.take(frame.slots.len());
        let held = types.map(|ty| self.holds(ty)).collect();
        let locals = &self.plan.functions[frame.function.0 as usize].locals;
        let locals = locals.iter().enumerate();
        let holds = locals.filter(|(_, ty)| self.holds(**ty));
        (held, holds.map(|(id, _)| LocalId(id as u32)).collect())
    }

    /// `held` marks the values of the current block that hold the collection.
    fn operation(&mut self, operation: &Operation, held: &[bool], local: Option<LocalId>) -> bool {
        use Operation::*;
        self.steps += 1;
        if self.steps > MAX_STEPS {
            return true;
        }
        let at = |id: &ValueId| held.get(id.0 as usize).copied().unwrap_or(true);
        let passed = |ids: &[ValueId]| ids.iter().map(at).collect::<Vec<_>>();
        match operation {
            Block { arm } => self.block(&arm.body, passed(&arm.arguments), local),
            If { yes, no, .. } => {
                self.block(&yes.body, passed(&yes.arguments), local)
                    || self.block(&no.body, passed(&no.arguments), local)
            }
            Switch { arms, default, .. } => arms
                .values()
                .chain(default.as_deref())
                .any(|arm| self.block(&arm.body, passed(&arm.arguments), local)),
            Loop { initial, body } => self.block(body, passed(initial), local),
            Call {
                function,
                arguments,
            } => self.call(*function, passed(arguments)),
            LocalSet { value: id, .. }
            | ArrayPop { array: id }
            | ArrayShift { array: id }
            | ArrayReverse { array: id }
            | MapDelete { map: id, .. }
            | MapClear { map: id }
            | SetDelete { set: id, .. }
            | SetClear { set: id } => at(id),
            ArrayPush { array: to, value }
            | ArraySet {
                array: to, value, ..
            }
            | ArrayFill {
                array: to, value, ..
            }
            | SetAdd { set: to, value } => at(to) || at(value),
            MapSet { map, key, value } => at(map) || at(key) || at(value),
            ArraySplice { array, insert, .. } => at(array) || insert.iter().any(at),
            ArraySort {
                array, captures, ..
            } => at(array) || captures.iter().any(at),
            _ => false,
        }
    }

    fn call(&mut self, id: FunctionId, held: Vec<bool>) -> bool {
        if !held.contains(&true) {
            return false;
        }
        // A view cannot nest calls deeper than this when it runs.
        if self.calls.len() >= MAX_CALLS || self.calls.contains(&id) {
            return true;
        }
        let Some(function) = self.plan.functions.get(id.0 as usize) else {
            return true;
        };
        self.calls.push(id);
        let blocks = std::mem::take(&mut self.blocks);
        let changed = self.block(&function.body, held, None);
        self.blocks = blocks;
        self.calls.pop();
        changed
    }

    fn block(&mut self, block: &Block, held: Vec<bool>, local: Option<LocalId>) -> bool {
        self.blocks.push(held.clone());
        let changed = self.instructions(block, held, local);
        self.blocks.pop();
        changed
    }

    fn instructions(&mut self, block: &Block, mut held: Vec<bool>, local: Option<LocalId>) -> bool {
        for Instruction { operation, result } in &block.instructions {
            if self.operation(operation, &held, local) {
                return true;
            }
            if let Some(ty) = *result {
                let reached = held.contains(&true) || local.is_some() && operation.merges_values();
                held.push(match operation {
                    Operation::LocalGet { local: id } => local == Some(*id),
                    _ => reached && self.passes(operation, ty),
                });
            }
        }
        // A loop starts again with the arguments of its branch.
        let moves = |branch: &Branch| {
            branch.kind == BranchKind::Continue
                && branch.arguments.iter().enumerate().any(|(index, id)| {
                    let before = self.blocks.iter().rev().nth(branch.depth as usize);
                    held.get(id.0 as usize) != Some(&false)
                        && before.and_then(|held| held.get(index)) != Some(&true)
                })
        };
        match &block.exit {
            Exit::Branch { target } => moves(target),
            Exit::BranchIf { yes, no, .. } => moves(yes) || moves(no),
            _ => false,
        }
    }

    /// Reports whether the result of an operation can hold a collection that
    /// one of its operands holds. A new collection holds only its elements.
    fn passes(&mut self, operation: &Operation, ty: TypeId) -> bool {
        use Operation::*;
        let new = matches!(
            operation,
            Copy { .. }
                | ArrayNew { .. }
                | ArrayConcat { .. }
                | ArraySlice { .. }
                | MapNew { .. }
                | MapEntries { .. }
                | SetNew { .. }
                | SetValues { .. }
        );
        match self.plan.types[ty.0 as usize] {
            TypeDef::Array { element } | TypeDef::Set { element } if new => self.holds(element),
            TypeDef::Map { key, value } if new => self.holds(key) || self.holds(value),
            _ => self.holds(ty),
        }
    }

    fn holds(&mut self, ty: TypeId) -> bool {
        self.steps += 1;
        if self.steps > MAX_STEPS {
            return true;
        }
        match &self.plan.types[ty.0 as usize] {
            TypeDef::Array { .. }
            | TypeDef::Map { .. }
            | TypeDef::Set { .. }
            | TypeDef::Reference {
                kind: RefKind::PatternRef { .. },
            } => true,
            TypeDef::Record { fields } => fields.values().any(|field| self.holds(field.ty)),
            TypeDef::Row { fields } => fields.values().any(|field| self.holds(field.ty)),
            TypeDef::Union { cases } => cases.values().any(|ty| self.holds(*ty)),
            TypeDef::Optional { value } | TypeDef::Available { value } => self.holds(*value),
            _ => false,
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
