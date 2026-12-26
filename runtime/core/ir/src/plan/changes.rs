//! Which code can change a collection. A view makes a collection unavailable if
//! an instruction that could have changed it fails (VIEW-79), and the compiler
//! keeps the order of what shares such a collection (PLAN-40).

use super::*;

/// How deep the calls of a run can be.
pub const MAX_CALLS: usize = 16;

/// Bounds the analysis of one failure. A larger one counts as a change.
pub const MAX_CHANGE_STEPS: u64 = 10_000;

/// Finds out whether code can change a collection that a value or a variable
/// holds. What it does not follow, such as a value stored in a variable or in
/// another collection, counts as a change.
pub struct Changes<'p> {
    functions: &'p [Function],
    types: &'p [TypeDef],
    blocks: Vec<Entered>,
    calls: Vec<FunctionId>,
    steps: u64,
}

/// A block that the analysis is in.
struct Entered {
    /// The parameters that hold the collection.
    held: Vec<bool>,
    /// Whether the block can give the collection as its result.
    gives: bool,
}

/// What an operation can do with the collection.
pub struct Effect {
    pub changes: bool,
    /// Its result can be the collection, or hold it.
    pub gives: bool,
}

impl Effect {
    const NONE: Self = Self {
        changes: false,
        gives: false,
    };
    /// What the analysis does not follow can do both.
    const UNKNOWN: Self = Self {
        changes: true,
        gives: true,
    };
}

impl<'p> Changes<'p> {
    pub fn new(functions: &'p [Function], types: &'p [TypeDef]) -> Self {
        Self {
            functions,
            types,
            blocks: Vec::new(),
            calls: Vec::new(),
            steps: 0,
        }
    }

    /// The work that this analysis has done.
    pub fn steps(&self) -> u64 {
        self.steps
    }

    /// `held` marks the values of the current block that hold the collection.
    pub fn operation(
        &mut self,
        operation: &Operation,
        held: &[bool],
        local: Option<LocalId>,
    ) -> bool {
        self.effect(operation, held, local).changes
    }

    /// Which of these types can hold a collection.
    pub fn holding(&mut self, types: &[TypeId]) -> Vec<bool> {
        types.iter().map(|ty| self.holds(*ty)).collect()
    }

    /// Reports whether an operation could change a variable, or a collection
    /// that a value of its block or a variable holds. `held` and `locals` mark
    /// the values and variables that can hold one by their type. What they hold
    /// in a run can depend on private data, so it must not decide this.
    pub fn any(&mut self, operation: &Operation, held: &[bool], locals: &[bool]) -> bool {
        let none = vec![false; held.len()];
        let mut variables = (0..).zip(locals).filter(|(_, holds)| **holds);
        !operation.assigned_locals().is_empty()
            || self.operation(operation, held, None)
            || variables.any(|(local, _)| self.operation(operation, &none, Some(LocalId(local))))
    }

    /// Reports whether the function of a view can end at this instruction of its
    /// own block (VIEW-79), also in a run where it does not.
    pub fn may_end_view(
        &mut self,
        instruction: &Instruction,
        held: &[bool],
        locals: &[bool],
    ) -> bool {
        instruction.operation.may_leave_block()
            || self.may_pass_failure(instruction, held, locals)
            || self.steps > MAX_CHANGE_STEPS
    }

    /// Reports whether a statement that is part of no expression can fail in
    /// this instruction. Its failure passes through all that is around it, up to
    /// an instruction with a result. Nothing makes an assignment fail.
    fn may_pass_failure(
        &mut self,
        instruction: &Instruction,
        held: &[bool],
        locals: &[bool],
    ) -> bool {
        let operation = &instruction.operation;
        if instruction.result.is_some() || matches!(operation, Operation::LocalSet { .. }) {
            return false;
        }
        // A jump makes what is around it unavailable.
        if operation.may_throw()
            || !operation.may_leave_block() && !self.any(operation, held, locals)
        {
            return true;
        }
        let mut blocks = Vec::new();
        operation.push_blocks(&mut blocks);
        blocks.into_iter().any(|block| {
            let mut held = self.holding(&block.parameters);
            block.instructions.iter().any(|instruction| {
                let passes = self.may_pass_failure(instruction, &held, locals);
                held.extend(instruction.result.map(|ty| self.holds(ty)));
                passes
            })
        })
    }

    /// Follows the collection through an operation and all code in it.
    pub fn effect(
        &mut self,
        operation: &Operation,
        held: &[bool],
        local: Option<LocalId>,
    ) -> Effect {
        use Operation::*;
        self.steps += 1;
        if self.steps > MAX_CHANGE_STEPS {
            return Effect::UNKNOWN;
        }
        let at = |id: &ValueId| held.get(id.0 as usize).copied().unwrap_or(true);
        let passed = |ids: &[ValueId]| ids.iter().map(at).collect::<Vec<_>>();
        let mut run = |arms: &mut dyn Iterator<Item = &Arm>| {
            let (mut changes, mut gives) = (false, false);
            for arm in arms {
                let arm = self.block(&arm.body, passed(&arm.arguments), local);
                changes |= arm.changes;
                gives |= arm.gives;
            }
            Effect { changes, gives }
        };
        match operation {
            Block { arm } => return run(&mut [&**arm].into_iter()),
            If { yes, no, .. } => return run(&mut [&**yes, no].into_iter()),
            Switch { arms, default, .. } => {
                return run(&mut arms.values().chain(default.as_deref()));
            }
            Loop { initial, body } => return self.block(body, passed(initial), local),
            Call {
                function,
                arguments,
            } => return self.call(*function, passed(arguments)),
            _ => {}
        }
        let changes = match operation {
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
        };
        let mut gives = matches!(operation, LocalGet { local: id } if local == Some(*id));
        if !gives && held.contains(&true) {
            operation.clone().visit_operands(|id| gives |= at(id));
        }
        Effect { changes, gives }
    }

    fn call(&mut self, id: FunctionId, held: Vec<bool>) -> Effect {
        if !held.contains(&true) {
            return Effect::NONE;
        }
        // A view cannot nest calls deeper than this when it runs.
        if self.calls.len() >= MAX_CALLS || self.calls.contains(&id) {
            return Effect::UNKNOWN;
        }
        let Some(function) = self.functions.get(id.0 as usize) else {
            return Effect::UNKNOWN;
        };
        self.calls.push(id);
        let blocks = std::mem::take(&mut self.blocks);
        let effect = self.block(&function.body, held, None);
        self.blocks = blocks;
        self.calls.pop();
        effect
    }

    fn block(&mut self, block: &Block, held: Vec<bool>, local: Option<LocalId>) -> Effect {
        self.blocks.push(Entered {
            held: held.clone(),
            gives: false,
        });
        let changes = self.instructions(block, held, local);
        let gives = self.blocks.pop().is_none_or(|block| block.gives);
        Effect {
            changes,
            gives: gives || changes,
        }
    }

    fn instructions(&mut self, block: &Block, mut held: Vec<bool>, local: Option<LocalId>) -> bool {
        for Instruction { operation, result } in &block.instructions {
            let effect = self.effect(operation, &held, local);
            if effect.changes {
                return true;
            }
            if let Some(ty) = *result {
                held.push(effect.gives && self.passes(operation, ty));
            }
        }
        let at = |id: &ValueId| held.get(id.0 as usize) != Some(&false);
        let last = self.blocks.len() - 1;
        // The block that a value goes to, and the value.
        let (to, value) = match &block.exit {
            Exit::Yield { value: Some(value) } => (last, value),
            Exit::Return { value: Some(value) } => (0, value),
            Exit::Branch { target } => return self.leaves(target, at),
            Exit::BranchIf { yes, no, .. } => {
                return self.leaves(yes, at) || self.leaves(no, at);
            }
            _ => return false,
        };
        self.blocks[to].gives |= at(value);
        false
    }

    /// Follows a branch. A loop starts again with its arguments, which counts as a
    /// change if another parameter holds the collection then.
    fn leaves(&mut self, branch: &Branch, at: impl Fn(&ValueId) -> bool) -> bool {
        let to = self.blocks.iter_mut().rev().nth(branch.depth as usize);
        let mut arguments = branch.arguments.iter();
        let Some(to) = to else {
            return arguments.any(at);
        };
        if branch.kind == BranchKind::Continue {
            return arguments
                .enumerate()
                .any(|(index, id)| at(id) && to.held.get(index) != Some(&true));
        }
        to.gives |= arguments.any(at);
        false
    }

    /// Reports whether the result of an operation can hold a collection that
    /// one of its operands holds. A new collection holds only its elements.
    pub fn passes(&mut self, operation: &Operation, ty: TypeId) -> bool {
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
        match self.types[ty.0 as usize] {
            TypeDef::Array { element } | TypeDef::Set { element } if new => self.holds(element),
            TypeDef::Map { key, value } if new => self.holds(key) || self.holds(value),
            _ => self.holds(ty),
        }
    }

    /// Reports whether a value of this type can hold a collection.
    pub fn holds(&mut self, ty: TypeId) -> bool {
        self.steps += 1;
        if self.steps > MAX_CHANGE_STEPS {
            return true;
        }
        match &self.types[ty.0 as usize] {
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
