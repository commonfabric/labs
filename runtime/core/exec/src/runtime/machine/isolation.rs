//! Keeps a failure within the expression of a view that caused it.

use super::*;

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
        let missing = self.environment.partial && !failure.is_limit();
        let reason = match failure.reason() {
            Some(reason) => reason,
            None if missing => UnavailableReason::Error,
            None => return Err(failure),
        };
        // What follows in this function depends on where the work stopped.
        self.branch_on()?;
        let result = self.result(Value::Reason(reason), false)?;
        let mut checked = false;
        while let Some(frame) = stack.last_mut() {
            let failed = frame
                .next
                .checked_sub(1)
                .and_then(|at| frame.block.instructions.get(at))
                .filter(|instruction| !instruction.operation.may_leave_block());
            if let Some(instruction) = failed {
                let changed = self.spoil_changes(frame, &instruction.operation, &result)?;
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

    /// Makes each collection and variable unavailable that the instruction
    /// could have changed. Reports whether there was one.
    fn spoil_changes(
        &mut self,
        frame: &Frame<'_>,
        operation: &Operation,
        reason: &Slot,
    ) -> Step<bool> {
        let mut changes = Changes::new(self.plan);
        let mut held = vec![false; frame.slots.len()];
        let mut found = Vec::new();
        for (index, slot) in frame.slots.iter().enumerate() {
            if slot.has_collections() {
                held[index] = true;
                if changes.operation(operation, &held, None) {
                    found.push(slot.clone());
                }
                held[index] = false;
            }
        }
        let mut locals = frame.locals.borrow_mut();
        for (index, local) in locals.iter().enumerate() {
            if let Some(slot) = local
                && slot.has_collections()
                && changes.operation(operation, &held, Some(LocalId(index as u32)))
            {
                found.push(slot.clone());
            }
        }
        let assigned = operation.assigned_locals();
        for local in &assigned {
            locals[local.0 as usize] = Some(reason.clone());
        }
        drop(locals);
        self.charge(changes.steps)?;
        for slot in &found {
            self.spoil(slot, &reason.datum)?;
        }
        Ok(!found.is_empty() || !assigned.is_empty())
    }

    /// Reports whether a function asks if this parameter is available
    /// (VIEW-81). It then runs without the value, and fails where it needs it.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(super) fn guards(&mut self, function: FunctionId, parameter: usize) -> Step<bool> {
        if self.environment.partial {
            return Ok(false);
        }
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

    /// Replaces each collection that the slot holds by a reason.
    fn spoil(&mut self, slot: &Slot, reason: &Datum) -> Step<()> {
        let mut cells: Vec<_> = slot.mutable.iter().cloned().collect();
        let mut held = vec![slot.datum.clone()];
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
            let spoiled = LocalCollection::new(reason.clone());
            held.push(cell.replace(spoiled).datum);
        }
    }
}

impl Slot {
    /// Reports whether a mutable collection can be reached from this slot.
    fn has_collections(&self) -> bool {
        self.mutable.is_some() || self.datum.has_aliases()
    }
}

/// Bounds the analysis of one failure. A larger one counts as a change.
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
