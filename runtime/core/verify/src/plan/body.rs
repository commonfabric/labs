//! Structured SSA, definite assignment, and instruction verification.

use std::{cell::RefCell, collections::BTreeSet};

use super::{PlanRejection::*, effects::*, schema::visit_types, *};

mod data;
mod state;

#[derive(Clone, Copy)]
struct Value {
    ty: TypeId,
    provenance: Provenance,
    tag: Tag,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Tag {
    #[default]
    Unknown,
    Case(u32),
    IsSome(ValueId),
}

impl Value {
    fn new(ty: TypeId, origins: u128) -> Self {
        Self {
            ty,
            provenance: Provenance::from(origins),
            tag: Tag::Unknown,
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Provenance {
    origins: u128,
    record: Option<usize>,
    array: Option<usize>,
}

impl From<u128> for Provenance {
    fn from(origins: u128) -> Self {
        Self {
            origins,
            ..Self::default()
        }
    }
}

impl Provenance {
    fn join(self, other: Self) -> Self {
        Self {
            origins: self.origins | other.origins,
            record: self.record.filter(|record| Some(*record) == other.record),
            array: self.array.filter(|array| Some(*array) == other.array),
        }
    }
}

type Locals = Vec<Option<Provenance>>;

#[derive(Default)]
struct ArrayWrites {
    inserted: Vec<u128>,
    changed_elements: BTreeSet<TypeId>,
    unknown_aliases: BTreeSet<TypeId>,
}

impl ArrayWrites {
    fn invalidate_reachable(
        &mut self,
        schema: &Schema<'_>,
        ty: TypeId,
        array: Option<usize>,
        visited: &mut BTreeSet<TypeId>,
    ) -> Check {
        schema.charge(1)?;
        if !schema.contains_reference(ty)? || (array.is_none() && !visited.insert(ty)) {
            return Ok(());
        }
        let definition = schema.ty(ty)?;
        if let TypeDef::Array { element } = definition {
            self.changed_elements.insert(*element);
            if let Some(id) = array {
                self.inserted[id] |= UNBOUND;
            } else {
                // An array reached through a container can alias any array of this element type.
                self.unknown_aliases.insert(*element);
            }
        }
        visit_types(definition, |child| {
            self.invalidate_reachable(schema, child, None, visited)
        })
    }
}

fn writes_array(block: &Block) -> bool {
    block
        .instructions
        .iter()
        .any(|instruction| match &instruction.operation {
            Operation::ArraySet { .. }
            | Operation::ArrayPush { .. }
            | Operation::ArrayFill { .. }
            | Operation::ArraySplice { .. } => true,
            Operation::Block { arm } => writes_array(&arm.body),
            Operation::If { yes, no, .. } => writes_array(&yes.body) || writes_array(&no.body),
            Operation::Switch { arms, default, .. } => arms
                .values()
                .chain(default.as_deref())
                .any(|arm| writes_array(&arm.body)),
            Operation::Loop { body, .. } => writes_array(body),
            _ => false,
        })
}

struct MutationOrigins {
    required: Vec<u128>,
    callers: BTreeMap<(FunctionId, ParameterId), Vec<(FunctionId, u128)>>,
}

impl MutationOrigins {
    fn verify(mut self, schema: &Schema<'_>) -> Check {
        let mut pending: Vec<_> = self
            .required
            .iter()
            .enumerate()
            .flat_map(|(index, &bits)| origins(bits).map(move |p| (FunctionId(index as u32), p)))
            .collect();
        // Each required parameter is visited once, including in recursive helpers.
        while let Some(parameter) = pending.pop() {
            if let Some(callers) = self.callers.remove(&parameter) {
                schema.charge(callers.len())?;
                for (caller, sources) in callers {
                    require_reference_origin(sources)?;
                    let required = &mut self.required[caller.0 as usize];
                    pending.extend(origins(sources & !*required).map(|p| (caller, p)));
                    *required |= sources;
                }
            }
        }
        Ok(())
    }
}

fn require_reference_origin(sources: u128) -> Check {
    require(
        sources != 0 && sources & UNBOUND == 0,
        InvalidReferenceOrigin,
    )
}

struct Frame<'a> {
    body: &'a Block,
    looping: bool,
    exit_locals: Option<Locals>,
    exit_provenance: Option<Provenance>,
}

struct Body<'s, 'p> {
    schema: &'s Schema<'p>,
    function: &'p Function,
    id: FunctionId,
    return_type: TypeId,
    parameter_origins: u128,
    records: RefCell<Vec<BTreeMap<u32, Provenance>>>,
    array_writes: RefCell<ArrayWrites>,
    array_mutators: &'s [bool],
    mutation_origins: &'s RefCell<MutationOrigins>,
    regexes: &'s CompiledRegexes,
}

struct InstructionCheck<'a, 's, 'p> {
    body: &'a Body<'s, 'p>,
    slots: &'a [Option<Value>],
    result: Option<TypeId>,
}

impl Schema<'_> {
    fn array_mutators(&self) -> Vec<bool> {
        let functions = &self.plan.functions;
        let mut callers = vec![Vec::new(); functions.len()];
        let mut mutates = vec![false; functions.len()];
        let mut pending = Vec::new();
        for (index, function) in functions.iter().enumerate() {
            if writes_array(&function.body) {
                mutates[index] = true;
                pending.push(index);
            }
            for &callee in &function.calls {
                callers[callee.0 as usize].push(index);
            }
        }
        // Each function enters the worklist at most once, including in recursive call chains.
        while let Some(callee) = pending.pop() {
            for &caller in &callers[callee] {
                if !mutates[caller] {
                    mutates[caller] = true;
                    pending.push(caller);
                }
            }
        }
        mutates
    }

    pub fn function_bodies(&self, regexes: &CompiledRegexes) -> Check {
        let array_mutators = self.array_mutators();
        let mutation_origins = RefCell::new(MutationOrigins {
            required: vec![0; self.plan.functions.len()],
            callers: BTreeMap::new(),
        });
        for (index, function) in self.plan.functions.iter().enumerate() {
            let (parameters, result) = self.signature(function.signature)?;
            require(
                function.body.parameters == parameters && function.body.result.is_none(),
                FunctionSignature,
            )?;
            for &ty in function.locals.iter().chain(parameters).chain([&result]) {
                require(
                    !matches!(self.ty(ty)?, TypeDef::Signature { .. }),
                    FunctionSignature,
                )?;
            }
            let mut parameter_origins = 0;
            let mut arguments = Vec::new();
            for (index, &ty) in parameters.iter().enumerate() {
                let origins = if matches!(self.ty(ty)?, TypeDef::Reference { .. }) {
                    1_u128 << index
                } else if self.contains_reference(ty)? {
                    UNBOUND
                } else {
                    0
                };
                arguments.push(Value::new(ty, origins));
                parameter_origins |= origins;
            }
            let body = Body {
                schema: self,
                function,
                id: FunctionId(index as u32),
                return_type: result,
                parameter_origins,
                records: RefCell::default(),
                array_writes: RefCell::default(),
                array_mutators: &array_mutators,
                mutation_origins: &mutation_origins,
                regexes,
            };
            body.block(
                &function.body,
                &arguments,
                vec![None; function.locals.len()],
                false,
                &mut Vec::new(),
            )?;
        }
        mutation_origins.into_inner().verify(self)
    }
}

/// Joins all paths that can leave a block, retaining only definitely assigned locals.
fn merge(exit: &mut Option<Locals>, locals: &[Option<Provenance>]) {
    if let Some(prior) = exit {
        for (left, right) in prior.iter_mut().zip(locals) {
            *left = left.zip(*right).map(|(a, b)| a.join(b));
        }
    } else {
        *exit = Some(locals.to_vec());
    }
}

fn merge_provenance(exit: &mut Option<Provenance>, value: Provenance) {
    *exit = Some(exit.map_or(value, |prior| prior.join(value)));
}

impl<'p> Body<'_, 'p> {
    fn block(
        &self,
        block: &'p Block,
        arguments: &[Value],
        mut locals: Locals,
        looping: bool,
        frames: &mut Vec<Frame<'p>>,
    ) -> Check<(Option<Locals>, Provenance)> {
        require(frames.len() <= 12, BlockDepth)?;
        require(
            block.parameters.len() + block.instructions.len() <= 4096 && locals.len() <= 256,
            SizeLimit,
        )?;
        require(
            arguments
                .iter()
                .map(|value| value.ty)
                .eq(block.parameters.iter().copied()),
            BranchSignature,
        )?;
        if let Some(ty) = block.result {
            self.schema.ty(ty)?;
        }
        frames.push(Frame {
            body: block,
            looping,
            exit_locals: None,
            exit_provenance: None,
        });
        let mut slots: Vec<_> = arguments.iter().copied().map(Some).collect();
        for instruction in &block.instructions {
            if let Some(ty) = instruction.result {
                self.schema.ty(ty)?;
            }
            let check = InstructionCheck {
                body: self,
                slots: &slots,
                result: instruction.result,
            };
            let mut provenance =
                self.instruction(&check, &instruction.operation, &mut locals, frames)?;
            if let Some(ty) = instruction.result
                && self.schema.contains_reference(ty)?
            {
                if provenance.origins == 0 {
                    provenance.origins = UNBOUND;
                }
            } else {
                provenance = Provenance::default();
            }
            slots.push(instruction.result.map(|ty| {
                let tag = match instruction.operation {
                    Operation::OptionalSome { .. } => Tag::Case(1),
                    Operation::OptionalNone => Tag::Case(0),
                    Operation::UnionNew { tag, .. } => Tag::Case(tag),
                    Operation::OptionalIsSome { value } => Tag::IsSome(value),
                    Operation::Copy { value } => {
                        check.value(value).map_or(Tag::Unknown, |value| value.tag)
                    }
                    _ => Tag::Unknown,
                };
                Value {
                    ty,
                    provenance,
                    tag,
                }
            }));
        }
        let check = InstructionCheck {
            body: self,
            slots: &slots,
            result: block.result,
        };
        match &block.exit {
            Exit::Yield { value } => {
                require(frames.len() > 1, InvalidExit)?;
                let provenance = check.exit_value(*value, block.result, BranchSignature)?;
                let frame = frames.last_mut().ok_or(InvalidExit)?;
                merge_provenance(&mut frame.exit_provenance, provenance);
                merge(&mut frame.exit_locals, &locals);
            }
            Exit::Branch { target } => self.branch(&check, target, &locals, frames)?,
            Exit::BranchIf { condition, yes, no } => {
                check.operand(*condition, &TypeDef::Bool)?;
                self.branch(&check, yes, &locals, frames)?;
                self.branch(&check, no, &locals, frames)?;
            }
            Exit::Return { value } => {
                let expected = (!matches!(self.schema.ty(self.return_type)?, TypeDef::Unit))
                    .then_some(self.return_type);
                let expected = if value.is_some() {
                    Some(self.return_type)
                } else {
                    expected
                };
                check.exit_value(*value, expected, InvalidExit)?;
            }
            Exit::Fault { reason } => {
                check.operand(*reason, &TypeDef::String)?;
            }
        }
        let frame = frames.pop().ok_or(InvalidExit)?;
        Ok((frame.exit_locals, frame.exit_provenance.unwrap_or_default()))
    }

    fn branch(
        &self,
        check: &InstructionCheck<'_, '_, 'p>,
        branch: &Branch,
        locals: &[Option<Provenance>],
        frames: &mut [Frame<'p>],
    ) -> Check {
        let index = frames
            .len()
            .checked_sub(branch.depth as usize)
            .and_then(|index| index.checked_sub(1))
            .ok_or(BranchSignature)?;
        require(index > 0, InvalidExit)?;
        let frame = &mut frames[index];
        match branch.kind {
            BranchKind::Leave => {
                let value = match branch.arguments.as_slice() {
                    [] => None,
                    [value] => Some(*value),
                    _ => return Err(BranchSignature),
                };
                let provenance = check.exit_value(value, frame.body.result, BranchSignature)?;
                merge_provenance(&mut frame.exit_provenance, provenance);
                merge(&mut frame.exit_locals, locals);
            }
            BranchKind::Continue => {
                require(frame.looping, LoopSignature)?;
                check.arguments(&branch.arguments, &frame.body.parameters, LoopSignature)?;
            }
        }
        Ok(())
    }

    fn instruction(
        &self,
        check: &InstructionCheck<'_, '_, 'p>,
        operation: &'p Operation,
        locals: &mut Locals,
        frames: &mut Vec<Frame<'p>>,
    ) -> Check<Provenance> {
        let provenance = match operation {
            Operation::LocalGet { local } => {
                let ty = self
                    .function
                    .locals
                    .get(local.0 as usize)
                    .ok_or(UnknownLocal(*local))?;
                check.exact_result(Some(*ty))?;
                locals[local.0 as usize].ok_or(UninitializedLocal(*local))?
            }
            Operation::LocalSet { local, value } => {
                let ty = self
                    .function
                    .locals
                    .get(local.0 as usize)
                    .ok_or(UnknownLocal(*local))?;
                let value = check.typed(*value, *ty)?;
                check.exact_result(None)?;
                locals[local.0 as usize] = Some(value.provenance);
                Provenance::default()
            }
            Operation::Block { arm } => {
                self.arms(check, [(arm.as_ref(), None)].into_iter(), locals, frames)?
            }
            Operation::If { condition, yes, no } => {
                check.operand(*condition, &TypeDef::Bool)?;
                let refinements = match check.value(*condition)?.tag {
                    Tag::IsSome(value) => [Some((value, 1)), Some((value, 0))],
                    _ => [None, None],
                };
                self.arms(
                    check,
                    [yes.as_ref(), no.as_ref()].into_iter().zip(refinements),
                    locals,
                    frames,
                )?
            }
            Operation::Switch {
                value,
                arms,
                default,
            } => {
                let selector = check.value(*value)?;
                match self.schema.ty(selector.ty)? {
                    TypeDef::Enum { cases } => {
                        require(
                            arms.keys().all(|key| cases.contains_key(key))
                                && (default.is_some() || cases.len() == arms.len()),
                            NonExhaustiveSwitch,
                        )?;
                    }
                    TypeDef::Union { cases } => {
                        require(
                            arms.keys().all(|key| cases.contains_key(key))
                                && (default.is_some() || cases.len() == arms.len()),
                            NonExhaustiveSwitch,
                        )?;
                    }
                    TypeDef::Optional { .. } | TypeDef::Available { .. } => {
                        require(
                            arms.keys().all(|tag| *tag < 2)
                                && (default.is_some() || arms.len() == 2),
                            NonExhaustiveSwitch,
                        )?;
                    }
                    _ => return Err(OperandType),
                }
                self.arms(
                    check,
                    arms.iter()
                        .map(|(&tag, arm)| (arm, Some((*value, tag))))
                        .chain(default.as_deref().map(|arm| (arm, None))),
                    locals,
                    frames,
                )?
            }
            Operation::Loop { initial, body } => {
                require(body.result == check.result, LoopSignature)?;
                let mut values = check.arguments(initial, &body.parameters, LoopSignature)?;
                // Later iterations can receive any compatible argument or local reference.
                for value in &mut values {
                    if self.schema.contains_reference(value.ty)? {
                        value.provenance =
                            (value.provenance.origins | self.parameter_origins | UNBOUND).into();
                    }
                    value.tag = Tag::Unknown;
                }
                for (assigned, &ty) in locals.iter_mut().zip(&self.function.locals) {
                    if let Some(assigned) = assigned
                        && self.schema.contains_reference(ty)?
                    {
                        *assigned = (assigned.origins | self.parameter_origins | UNBOUND).into();
                    }
                }
                let (after, origins) = self.block(body, &values, locals.clone(), true, frames)?;
                if let Some(after) = after {
                    *locals = after;
                }
                origins
            }
            Operation::Call {
                function,
                arguments,
            } => check.call(*function, arguments)?.into(),
            _ => {
                let origins = check.data_or_state(operation)?;
                check.project_provenance(operation, origins)?
            }
        };
        Ok(provenance)
    }

    fn arms(
        &self,
        check: &InstructionCheck<'_, '_, 'p>,
        arms: impl Iterator<Item = (&'p Arm, Option<(ValueId, u32)>)>,
        locals: &mut Locals,
        frames: &mut Vec<Frame<'p>>,
    ) -> Check<Provenance> {
        let mut after = None;
        let mut provenance = None;
        for (arm, refinement) in arms {
            require(arm.body.result == check.result, BranchSignature)?;
            let mut args =
                check.arguments(&arm.arguments, &arm.body.parameters, BranchSignature)?;
            for (&id, arg) in arm.arguments.iter().zip(&mut args) {
                if let Some((source, tag)) = refinement
                    && id == source
                {
                    arg.tag = Tag::Case(tag);
                } else if matches!(arg.tag, Tag::IsSome(_)) {
                    // Predicate slots are relative to their defining block.
                    arg.tag = Tag::Unknown;
                }
            }
            let (flow, result) = self.block(&arm.body, &args, locals.clone(), false, frames)?;
            if let Some(flow) = flow {
                merge(&mut after, &flow);
                merge_provenance(&mut provenance, result);
            }
        }
        if let Some(after) = after {
            *locals = after;
        }
        Ok(provenance.unwrap_or_default())
    }
}

impl<'p> InstructionCheck<'_, '_, 'p> {
    fn schema(&self) -> &Schema<'p> {
        self.body.schema
    }

    fn value(&self, id: ValueId) -> Check<Value> {
        self.slots
            .get(id.0 as usize)
            .and_then(|slot| *slot)
            .ok_or(UndefinedValue(id))
    }

    fn ty(&self, id: ValueId) -> Check<&'p TypeDef> {
        self.schema().ty(self.value(id)?.ty)
    }

    fn typed(&self, id: ValueId, ty: TypeId) -> Check<Value> {
        let value = self.value(id)?;
        require(value.ty == ty, OperandType)?;
        Ok(value)
    }

    fn operand(&self, id: ValueId, ty: &TypeDef) -> Check {
        require(self.ty(id)? == ty, OperandType)
    }

    fn outcome(&self) -> Check<&'p TypeDef> {
        self.schema().ty(self.result.ok_or(ResultType)?)
    }

    fn result(&self, expected: &TypeDef) -> Check {
        require(self.outcome()? == expected, ResultType)
    }

    fn exact_result(&self, ty: Option<TypeId>) -> Check {
        require(self.result == ty, ResultType)
    }

    fn field_result(&self, field: &FieldType) -> Check {
        if field.optional {
            self.result(&TypeDef::Optional { value: field.ty })
        } else {
            self.exact_result(Some(field.ty))
        }
    }

    fn exit_value(
        &self,
        id: Option<ValueId>,
        expected: Option<TypeId>,
        rejection: PlanRejection,
    ) -> Check<Provenance> {
        let value = id.map(|id| self.value(id)).transpose()?;
        require(value.map(|value| value.ty) == expected, rejection)?;
        Ok(value.map_or_else(Provenance::default, |value| value.provenance))
    }

    fn arguments(
        &self,
        ids: &[ValueId],
        types: &[TypeId],
        rejection: PlanRejection,
    ) -> Check<Vec<Value>> {
        require(ids.len() == types.len(), rejection)?;
        ids.iter()
            .zip(types)
            .map(|(&id, &ty)| {
                let value = self.value(id)?;
                require(value.ty == ty, rejection)?;
                Ok(value)
            })
            .collect()
    }

    fn call_arguments(
        &self,
        function: FunctionId,
        arguments: &[ValueId],
    ) -> Check<(TypeId, Vec<Value>)> {
        let s = self.schema();
        let target = s.function(function)?;
        let (types, result) = s.signature(target.signature)?;
        let values = self.arguments(arguments, types, FunctionSignature)?;
        self.cover_call(function, &values)?;
        Ok((result, values))
    }

    fn cover_call(&self, function: FunctionId, values: &[Value]) -> Check {
        let s = self.schema();
        let target = s.function(function)?;
        let (parameters, _) = s.signature(target.signature)?;
        require(
            self.body.function.calls.contains(&function),
            UndeclaredCall(function),
        )?;
        if self.body.function.kind == FunctionKind::Pure {
            require(target.kind == FunctionKind::Pure, PureEffects)?;
        }
        cover(
            s,
            &self.body.function.effects,
            &target.effects,
            parameters,
            |param| {
                values
                    .get(param.0 as usize)
                    .map(|value| (value.provenance.origins, Some(value.ty)))
                    .ok_or(UnknownParameter(param))
            },
        )?;
        for (index, &value) in values.iter().enumerate() {
            let parameter = ParameterId(index as u32);
            s.cover_binding(
                self.body.id,
                function,
                parameter,
                value.ty,
                value.provenance.origins,
            )?;
            if target.kind == FunctionKind::Handler
                && matches!(s.ty(value.ty)?, TypeDef::Reference { .. })
            {
                s.charge(1)?;
                self.body
                    .mutation_origins
                    .borrow_mut()
                    .callers
                    .entry((function, parameter))
                    .or_default()
                    .push((self.body.id, value.provenance.origins));
            }
        }
        if self.body.array_mutators[function.0 as usize] {
            let mut writes = self.body.array_writes.borrow_mut();
            let mut visited = BTreeSet::new();
            for value in values {
                writes.invalidate_reachable(s, value.ty, value.provenance.array, &mut visited)?;
            }
        }
        Ok(())
    }

    fn call(&self, id: FunctionId, arguments: &[ValueId]) -> Check<u128> {
        let (result, _) = self.call_arguments(id, arguments)?;
        if self.result.is_some() || !matches!(self.schema().ty(result)?, TypeDef::Unit) {
            self.exact_result(Some(result))?;
        }
        Ok(UNBOUND)
    }
}
