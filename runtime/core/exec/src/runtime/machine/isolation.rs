//! Keeps a failure within the expression of a view that caused it.

use super::*;
use commonfabric_core_ir::plan::{Changes, MAX_CHANGE_STEPS as MAX_STEPS, Writes};

impl Machine<'_, '_, '_> {
    /// Makes the failed instruction's result unavailable (VIEW-79), and with
    /// it every collection and variable that the instruction could have
    /// changed. The failure passes to the enclosing instruction where this one
    /// could have left its block, since what follows may then not run, and
    /// where it changes no collection from before it, as a call of a function
    /// that only checks its arguments does, or has a `throw` of its own. Such a
    /// failure ends at a result. Only the plan says what an instruction changes,
    /// also if the collection is not there in this run.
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
        let view = stack.first().ok_or_else(Failure::invalid_plan)?.function;
        while let Some(frame) = stack.last_mut() {
            let failed = frame
                .next
                .checked_sub(1)
                .and_then(|at| frame.block.instructions.get(at))
                .filter(|instruction| !instruction.operation.may_leave_block());
            if let Some(instruction) = failed {
                let operation = &instruction.operation;
                self.spoil_changes(frame, operation, &result)?;
                checked |= instruction.operation.may_throw();
                if instruction.result.is_some()
                    || !checked && self.writes(view)?.changes(instruction)
                {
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
    /// could have changed.
    fn spoil_changes(
        &mut self,
        frame: &Frame<'_>,
        operation: &Operation,
        reason: &Slot,
    ) -> Step<()> {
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
        let mut held_locals = frame.locals.as_ref().map(|locals| locals.borrow_mut());
        let locals = held_locals.as_deref_mut().map(Vec::as_mut_slice);
        let locals = locals.unwrap_or_default();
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
        drop(held_locals);
        self.charge(changes.steps())?;
        for slot in &found {
            self.spoil(slot, &reason.datum)?;
        }
        Ok(())
    }

    /// Reports whether the function of a view can end at the last instruction
    /// (VIEW-79). Only the plan decides this, so the answer tells nothing.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(super) fn can_end(&mut self, view: FunctionId, instruction: &Instruction) -> Step<bool> {
        if instruction.result.is_some() {
            return Ok(instruction.operation.may_leave_block());
        }
        Ok(self.writes(view)?.can_end(instruction))
    }

    /// Finds out what the statements of a view's function can do.
    fn writes(&mut self, view: FunctionId) -> Step<Rc<Writes>> {
        // The first row of a query pays for the answer.
        #[cfg(not(target_arch = "wasm32"))]
        self.varies();
        if let Some(writes) = self.writes.borrow().get(&view) {
            return Ok(writes.clone());
        }
        let body = &self.plan.functions[view.0 as usize].body;
        let writes = Rc::new(Writes::of(&self.plan.functions, &self.plan.types, body));
        self.charge(writes.steps())?;
        self.writes.borrow_mut().insert(view, writes.clone());
        Ok(writes)
    }

    /// Reports whether a function asks if this parameter is available
    /// (VIEW-81). It then runs without the value, and fails where it needs it.
    /// In a partial view the browser cannot tell whether an omitted input is
    /// available, so even a guard leaves the server's result in place.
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
