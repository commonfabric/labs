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
    /// The parameters of each enclosing block that hold the collection.
    blocks: Vec<Vec<bool>>,
    calls: Vec<FunctionId>,
    steps: u64,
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
        use Operation::*;
        self.steps += 1;
        if self.steps > MAX_CHANGE_STEPS {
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
        let Some(function) = self.functions.get(id.0 as usize) else {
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
