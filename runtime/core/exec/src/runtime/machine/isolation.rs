//! Keeps a failure within the expression of a view that caused it.

use super::*;
use commonfabric_core_ir::plan::{Changes, MAX_CHANGE_STEPS as MAX_STEPS};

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
        let mut changes = Changes::new(&self.plan.functions, &self.plan.types);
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
        self.charge(changes.steps())?;
        for slot in &found {
            self.spoil(slot, &reason.datum)?;
        }
        Ok(!found.is_empty() || !assigned.is_empty())
    }

    /// Gives each collection that code under a branch could have changed the
    /// label of the branch. Without a change it would show that there was none.
    /// Reports whether the instruction could have changed a collection or a
    /// variable.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(super) fn label_changes(
        &mut self,
        frame: &Frame<'_>,
        instruction: &Instruction,
    ) -> Step<bool> {
        use Operation::*;
        let operation = &instruction.operation;
        let Some(branch) = self.branch.clone() else {
            return Ok(false);
        };
        let mut certain = false;
        let mut passed: Vec<ValueId> = match operation {
            Block { arm } => arm.arguments.clone(),
            If { yes, no, .. } => [&yes.arguments[..], &no.arguments].concat(),
            Switch { arms, default, .. } => arms
                .values()
                .chain(default.as_deref())
                .flat_map(|arm| arm.arguments.iter().copied())
                .collect(),
            Loop { initial, .. } => initial.clone(),
            Call { arguments, .. } => arguments.clone(),
            ArraySort {
                array, captures, ..
            } => [&[*array][..], captures].concat(),
            // What has no code of its own changes its collection in any case, and
            // has labelled it.
            _ if instruction.result.is_none() => {
                certain = true;
                let mut operands = vec![];
                operation.clone().visit_operands(|id| operands.push(*id));
                operands
            }
            _ => return Ok(false),
        };
        passed.sort_unstable();
        passed.dedup();
        let mut changes = Changes::new(&self.plan.functions, &self.plan.types);
        let mut held = vec![false; frame.slots.len()];
        let mut found = Vec::new();
        for id in passed {
            let slot = frame.slot(id)?;
            if slot.has_collections() {
                held[id.0 as usize] = true;
                if changes.operation(operation, &held, None) {
                    found.push(slot.clone());
                }
                held[id.0 as usize] = false;
            }
        }
        for (index, local) in frame.locals.borrow().iter().enumerate() {
            if let Some(slot) = local
                && slot.has_collections()
                && changes.operation(operation, &held, Some(LocalId(index as u32)))
            {
                found.push(slot.clone());
            }
        }
        self.charge(changes.steps())?;
        let changed = !found.is_empty() || !operation.assigned_locals().is_empty();
        if certain {
            return Ok(changed);
        }
        for slot in &found {
            for cell in self.cells(slot)? {
                let label = &mut cell.borrow_mut().datum.label;
                *label = self.labels.observe(label, &branch)?;
            }
        }
        Ok(changed)
    }

    /// The collections that a slot holds, also inside each other.
    fn cells(&mut self, slot: &Slot) -> Step<Vec<Rc<RefCell<LocalCollection>>>> {
        let mut cells: Vec<_> = slot.mutable.iter().cloned().collect();
        let mut held = vec![slot.datum.clone()];
        let mut next = 0;
        loop {
            while let Some(datum) = held.pop() {
                self.charge(1)?;
                if datum.has_aliases() {
                    let cell = datum.alias.as_ref().and_then(std::rc::Weak::upgrade);
                    cells.extend(
                        cell.filter(|cell| !cells.iter().any(|other| Rc::ptr_eq(other, cell))),
                    );
                    held.extend(datum.children().cloned());
                }
            }
            let Some(cell) = cells.get(next) else {
                return Ok(cells);
            };
            held.push(cell.borrow().datum.clone());
            next += 1;
        }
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
    /// Reports whether a mutable collection can be reached from this slot, or
    /// could be if it were available. A change of an unavailable one leaves it
    /// so, and what follows runs.
    fn has_collections(&self) -> bool {
        self.mutable.is_some()
            || self.datum.has_aliases()
            || matches!(*self.datum.value, Value::Reason(_))
    }
}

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

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
