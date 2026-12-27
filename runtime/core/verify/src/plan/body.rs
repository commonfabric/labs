//! Structured SSA, definite assignment, and instruction verification.

use std::cell::RefCell;

use super::{
    effects::*,
    imports::interface_work,
    reasons::*,
    schema::{RecordFields, scan_work},
    *,
};

mod arrays;
mod data;
mod state;

use arrays::{ArrayAnalysis, ArrayIdentity, ArrayMutations, ArrayWrites};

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
    Index(u32),
    IsSome(ValueId),

    /// A new row's record without some fields that have a default. Only the
    /// creation of a row can use it, because that fills in the defaults.
    Partial,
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
    array: Option<ArrayIdentity>,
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

type Callers = PlanMap<ParameterId, Vec<(FunctionId, u128)>>;

struct MutationOrigins {
    required: Vec<u128>,
    callers: Vec<Callers>,
}

impl MutationOrigins {
    fn verify(mut self, schema: &Schema<'_>) -> Check {
        let mut pending = Vec::new();
        for (index, &bits) in self.required.iter().enumerate() {
            for parameter in origins(bits) {
                pending.push((FunctionId(index as u32), parameter));
            }
        }
        // Each required parameter is visited once, including in recursive helpers.
        while let Some((function, parameter)) = pending.pop() {
            if let Some(callers) = self.callers[function.0 as usize].remove(&parameter) {
                schema.charge(callers.len())?;
                for (caller, sources) in callers {
                    require_reference_origin(sources)?;
                    let required = &mut self.required[caller.0 as usize];
                    for parameter in origins(sources & !*required) {
                        pending.push((caller, parameter));
                    }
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

    /// Which parameters can hold an incomplete record of a new row.
    partial: Vec<bool>,
    exit_locals: Option<Locals>,
    exit_provenance: Option<Provenance>,
}

struct Body<'s, 'p> {
    schema: &'s Schema<'p>,
    function: &'p Function,
    id: FunctionId,
    return_type: TypeId,
    parameter_origins: u128,
    records: RefCell<Vec<PlanMap<u32, Provenance>>>,
    array_writes: &'s RefCell<ArrayWrites>,
    array_analysis: ArrayAnalysis<'s>,
    mutation_origins: &'s RefCell<MutationOrigins>,
    regexes: &'s CompiledRegexes,
}

struct InstructionCheck<'a, 's, 'p> {
    body: &'a Body<'s, 'p>,
    slots: &'a [Value],
    entry: bool,
    result: Option<TypeId>,
}

impl Schema<'_> {
    // The role is a viewer input even when a pure helper reads it.
    pub fn viewer_reads(&mut self) -> Check {
        let mut members = Vec::new();
        let mut pending = Vec::new();
        for (index, function) in self.plan.functions.iter().enumerate() {
            let id = FunctionId(index as u32);
            if function.body.reads_space_members() {
                self.member_reads[index] = true;
                members.push(id);
            }
            if function.body.reads_viewer_role() {
                self.role_reads[index] = true;
                pending.push(id);
            }
            for callee in &function.calls {
                self.function(*callee)?;
                self.callers[callee.0 as usize].push(id);
            }
        }
        while let Some(id) = members.pop() {
            for &caller in &self.callers[id.0 as usize] {
                if !std::mem::replace(&mut self.member_reads[caller.0 as usize], true) {
                    members.push(caller);
                }
            }
        }
        while let Some(id) = pending.pop() {
            require(
                self.function(id)?.kind == FunctionKind::Pure,
                InvalidBinding,
            )?;
            for &caller in &self.callers[id.0 as usize] {
                if !std::mem::replace(&mut self.role_reads[caller.0 as usize], true) {
                    pending.push(caller);
                }
            }
        }
        for effect in self.plan.effects.values() {
            self.function(effect.request)?;
            require(!self.role_reads[effect.request.0 as usize], InvalidRule)?;
        }
        Ok(())
    }

    pub fn function_bodies(&self, regexes: &CompiledRegexes) -> Check {
        let mutations = RefCell::new(ArrayMutations::new(self.plan.functions.len()));
        let origins = self.check_bodies(regexes, ArrayAnalysis::Collect(&mutations))?;
        let mutations = mutations.into_inner().resolve(self)?;
        if mutations.iter().all(|effects| effects.is_empty()) {
            return origins.verify(self);
        }
        // Call effects change reference origins while preserving the collected identities.
        self.check_bodies(regexes, ArrayAnalysis::Verify(&mutations))?
            .verify(self)
    }

    /// Checks instructions using the same operand and alias tracking in both passes.
    fn check_bodies(
        &self,
        regexes: &CompiledRegexes,
        array_analysis: ArrayAnalysis<'_>,
    ) -> Check<MutationOrigins> {
        let mutation_origins = RefCell::new(MutationOrigins {
            required: vec![0; self.plan.functions.len()],
            callers: vec![PlanMap::new(); self.plan.functions.len()],
        });
        let array_writes = RefCell::new(ArrayWrites::new(self.plan.types.len()));
        for (index, function) in self.plan.functions.iter().enumerate() {
            array_writes.borrow_mut().next_function();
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
                let mut argument = Value::new(ty, origins);
                if matches!(self.ty(ty)?, TypeDef::Array { .. }) {
                    argument.provenance.array = Some(ArrayIdentity::Parameter(index));
                }
                arguments.push(argument);
                parameter_origins |= origins;
            }
            let body = Body {
                schema: self,
                function,
                id: FunctionId(index as u32),
                return_type: result,
                parameter_origins,
                records: RefCell::default(),
                array_writes: &array_writes,
                array_analysis,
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
        Ok(mutation_origins.into_inner())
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
        self.schema.limit(
            block.parameters.len() + block.instructions.len() <= 4096 && locals.len() <= 256,
        )?;
        // Callers copy the locals for the block, and at most three exits merge
        // them.
        self.schema.charge(scan_work(locals.len() * 4))?;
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
            partial: arguments.iter().map(|v| v.tag == Tag::Partial).collect(),
            exit_locals: None,
            exit_provenance: None,
        });
        let mut slots = arguments.to_vec();
        for instruction in &block.instructions {
            if let Some(ty) = instruction.result {
                self.schema.ty(ty)?;
            }
            let check = InstructionCheck {
                body: self,
                slots: &slots,
                entry: frames.len() == 1,
                result: instruction.result,
            };
            let mut provenance =
                self.instruction(&check, &instruction.operation, &mut locals, frames)?;
            // Only value-producing instructions extend the block's value slots.
            let Some(ty) = instruction.result else {
                continue;
            };
            if self.schema.contains_reference(ty)? {
                if provenance.origins == 0 {
                    provenance.origins = UNBOUND;
                }
            } else {
                provenance = Provenance::default();
            }
            let tag = match instruction.operation {
                Operation::Constant { constant } => {
                    match &self.schema.plan.constants[constant.0 as usize] {
                        Constant::Value {
                            value: Literal::Int { value },
                            ..
                        } => u32::try_from(*value).map_or(Tag::Unknown, Tag::Index),
                        _ => Tag::Unknown,
                    }
                }
                Operation::RecordNew { ref fields } if check.partial(ty, fields) => Tag::Partial,
                Operation::OptionalSome { .. } => Tag::Case(1),
                Operation::OptionalNone => Tag::Case(0),
                Operation::UnionNew { tag, .. } => Tag::Case(tag),
                Operation::OptionalIsSome { value } => Tag::IsSome(value),
                Operation::Copy { value } => {
                    check.value(value).map_or(Tag::Unknown, |value| value.tag)
                }
                _ => Tag::Unknown,
            };
            slots.push(Value {
                ty,
                provenance,
                tag,
            });
        }
        let check = InstructionCheck {
            body: self,
            slots: &slots,
            entry: frames.len() == 1,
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
            Exit::InvalidValue => {}
            Exit::Fault { reason } => {
                check.operand(*reason, &TypeDef::String)?;
            }
        }
        let frame = frames.pop().ok_or(InvalidExit)?;
        Ok((frame.exit_locals, frame.exit_provenance.unwrap_or_default()))
    }

    /// Reports, for each parameter of a loop body, whether every next
    /// iteration receives the value that this iteration received.
    fn forwarded(&self, body: &Block) -> Check<Vec<bool>> {
        let mut forwarded = vec![true; body.parameters.len()];
        let mut blocks = vec![(body, 0)];
        while let Some((block, depth)) = blocks.pop() {
            self.schema
                .charge(1 + forwarded.len() + block.instructions.len())?;
            let branches = match &block.exit {
                Exit::Branch { target } => [Some(target), None],
                Exit::BranchIf { yes, no, .. } => [Some(yes), Some(no)],
                _ => [None, None],
            };
            for branch in branches.into_iter().flatten() {
                if !matches!(branch.kind, BranchKind::Continue) || branch.depth != depth {
                    continue;
                }
                for (index, forwarded) in forwarded.iter_mut().enumerate() {
                    // A nested block numbers its values separately, so its
                    // arguments do not identify the parameters of the loop.
                    *forwarded &= depth == 0
                        && branch.arguments.get(index).map(|value| value.0 as usize) == Some(index);
                }
            }
            for instruction in &block.instructions {
                let depth = depth + 1;
                match &instruction.operation {
                    Operation::Block { arm } => blocks.push((&arm.body, depth)),
                    Operation::If { yes, no, .. } => {
                        blocks.extend([(&yes.body, depth), (&no.body, depth)]);
                    }
                    Operation::Loop { body, .. } => blocks.push((body, depth)),
                    Operation::Switch { arms, default, .. } => blocks.extend(
                        arms.values()
                            .chain(default.as_deref())
                            .map(|arm| (&arm.body, depth)),
                    ),
                    _ => {}
                }
            }
        }
        Ok(forwarded)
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
                let values = check.block_arguments(
                    &branch.arguments,
                    &frame.body.parameters,
                    LoopSignature,
                )?;
                // The body was checked for the first iteration's arguments.
                require(
                    values
                        .iter()
                        .zip(&frame.partial)
                        .all(|(value, partial)| *partial || value.tag != Tag::Partial),
                    LoopSignature,
                )?;
            }
        }
        Ok(())
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn instruction(
        &self,
        check: &InstructionCheck<'_, '_, 'p>,
        operation: &'p Operation,
        locals: &mut Locals,
        frames: &mut Vec<Frame<'p>>,
    ) -> Check<Provenance> {
        if matches!(
            operation,
            Operation::Issue { .. }
                | Operation::Request { .. }
                | Operation::Embedding { .. }
                | Operation::ReasonOf { .. }
                | Operation::PrincipalOf { .. }
                | Operation::Library {
                    op: LibraryOpId::SPACE_MEMBERS | LibraryOpId::VIEWER_MEMBERS,
                    ..
                }
                | Operation::MyRole { .. }
                | Operation::LabelMeets { .. }
                | Operation::RequireIntegrity { .. }
        ) {
            self.schema.runtime_reads[self.id.0 as usize].set(true);
        }
        let provenance = match operation {
            Operation::LocalGet { local } | Operation::LocalSet { local, .. } => {
                let index = local.0 as usize;
                let ty = *self
                    .function
                    .locals
                    .get(index)
                    .ok_or(UnknownLocal(*local))?;
                if let Operation::LocalSet { value, .. } = operation {
                    let value = check.typed(*value, ty)?;
                    check.exact_result(None)?;
                    locals[index] = Some(value.provenance);
                    Provenance::default()
                } else {
                    check.exact_result(Some(ty))?;
                    locals[index].ok_or(UninitializedLocal(*local))?
                }
            }
            Operation::Block { arm } => self.arms(
                check,
                &mut [(arm.as_ref(), None)].into_iter(),
                locals,
                frames,
            )?,
            Operation::If { condition, yes, no } => {
                check.operand(*condition, &TypeDef::Bool)?;
                let refinements = match check.value(*condition)?.tag {
                    Tag::IsSome(value) => [Some((value, 1)), Some((value, 0))],
                    _ => [None, None],
                };
                self.arms(
                    check,
                    &mut [yes.as_ref(), no.as_ref()].into_iter().zip(refinements),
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
                check_cases(
                    self.schema.ty(selector.ty)?,
                    arms.keys(),
                    default.is_some(),
                    CaseContext::Switch,
                )?;
                self.arms(
                    check,
                    &mut arms
                        .iter()
                        .map(|(&tag, arm)| (arm, Some((*value, tag))))
                        .chain(default.as_deref().map(|arm| (arm, None))),
                    locals,
                    frames,
                )?
            }
            Operation::Loop { initial, body } => {
                require(body.result == check.result, LoopSignature)?;
                let mut values = check.block_arguments(initial, &body.parameters, LoopSignature)?;
                // Later iterations can receive any compatible argument or
                // local reference, except where every iteration passes on the
                // reference it received.
                let forwarded = self.forwarded(body)?;
                for (value, forwarded) in values.iter_mut().zip(forwarded) {
                    if self.schema.contains_reference(value.ty)? {
                        let origins = value.provenance.origins;
                        // Writes can replace the references inside an array
                        // or a record. A reference itself cannot change.
                        value.provenance = if forwarded
                            && matches!(self.schema.ty(value.ty)?, TypeDef::Reference { .. })
                        {
                            origins.into()
                        } else {
                            (origins | self.parameter_origins | UNBOUND).into()
                        };
                    }
                    if value.tag != Tag::Partial {
                        value.tag = Tag::Unknown;
                    }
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
        arms: &mut dyn Iterator<Item = (&'p Arm, Option<(ValueId, u32)>)>,
        locals: &mut Locals,
        frames: &mut Vec<Frame<'p>>,
    ) -> Check<Provenance> {
        let mut after = None;
        let mut provenance = None;
        for (arm, refinement) in arms {
            require(arm.body.result == check.result, BranchSignature)?;
            let mut args =
                check.block_arguments(&arm.arguments, &arm.body.parameters, BranchSignature)?;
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

    // Keep the parameter-read accounting in one place across Wasm dispatch arms.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn slot(&self, id: ValueId) -> Option<&Value> {
        // Nested blocks receive explicit arguments, checked in the outer
        // block. Only entry slots name the function's actual parameters.
        if self.entry && (id.0 as usize) < self.body.function.body.parameters.len() {
            let reads = &self.schema().parameter_reads[self.body.id.0 as usize];
            reads.set(reads.get() | (1 << id.0));
        }
        self.slots.get(id.0 as usize)
    }

    fn value(&self, id: ValueId) -> Check<&Value> {
        let value = self.slot(id).ok_or(UndefinedValue(id))?;
        require(value.tag != Tag::Partial, OperandType)?;
        Ok(value)
    }

    fn ty(&self, id: ValueId) -> Check<&'p TypeDef> {
        self.schema().ty(self.value(id)?.ty)
    }

    fn typed(&self, id: ValueId, ty: TypeId) -> Check<&Value> {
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

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn result_kind(&self, mask: u16) -> Check {
        require(kind::accepts(self.outcome()?, mask), ResultType)
    }

    fn result(&self, expected: &TypeDef) -> Check {
        require(self.outcome()? == expected, ResultType)
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn exact_result(&self, ty: Option<TypeId>) -> Check {
        require(self.result == ty, ResultType)
    }

    /// Requires the result of a decoder for `value`: a union of the records
    /// `{ status, value }` and `{ reason, status }`.
    fn decoded(&self, value: TypeId) -> Check {
        let schema = self.schema();
        let string = |ty| -> Check<bool> { Ok(*schema.ty(ty)? == TypeDef::String) };
        let fields = |case| -> Check<[TypeId; 2]> {
            let TypeDef::Record { fields } = schema.ty(case)? else {
                return Err(ResultType);
            };
            let slot = |slot| match fields.get(&slot) {
                Some(field) if !field.optional && field.requires_integrity.is_none() => {
                    Ok(field.ty)
                }
                _ => Err(ResultType),
            };
            require(fields.len() == 2, ResultType)?;
            Ok([slot(0)?, slot(1)?])
        };
        let TypeDef::Union { cases } = self.outcome()? else {
            return Err(ResultType);
        };
        let (Some(&fulfilled), Some(&rejected), 2) = (cases.get(&0), cases.get(&1), cases.len())
        else {
            return Err(ResultType);
        };
        let ([status, decoded], [reason, refused]) = (fields(fulfilled)?, fields(rejected)?);
        require(
            decoded == value && string(status)? && string(reason)? && string(refused)?,
            ResultType,
        )
    }

    fn field_value(&self, id: ValueId, field: &FieldType) -> Check<&Value> {
        let value = self.value(id)?;
        require(
            value.ty == field.ty
                || (field.optional
                    && matches!(self.schema().ty(value.ty)?, TypeDef::Optional { value: ty } if *ty == field.ty)),
            OperandType,
        )?;
        Ok(value)
    }

    fn array_result(&self) -> Check<&'p TypeId> {
        match self.outcome()? {
            TypeDef::Array { element } => Ok(element),
            _ => Err(ResultType),
        }
    }

    fn optional_result(&self, ty: TypeId) -> Check {
        require(
            matches!(self.outcome()?, TypeDef::Optional { value } if *value == ty),
            ResultType,
        )
    }

    fn field_result(&self, field: &FieldType) -> Check {
        if field.optional {
            self.optional_result(field.ty)
        } else {
            self.exact_result(Some(field.ty))
        }
    }

    fn exit_value(
        &self,
        id: Option<ValueId>,
        expected: Option<TypeId>,
        rejection: Failure,
    ) -> Check<Provenance> {
        let value = id.map(|id| self.value(id)).transpose()?;
        require(value.map(|value| value.ty) == expected, rejection)?;
        Ok(value.map_or_else(Provenance::default, |value| value.provenance))
    }

    /// Reads the arguments of a block, which receives an incomplete record of a
    /// new row together with the other values in scope.
    fn block_arguments(
        &self,
        ids: &[ValueId],
        types: &[TypeId],
        rejection: Failure,
    ) -> Check<Vec<Value>> {
        require(ids.len() == types.len(), rejection)?;
        let mut values = Vec::with_capacity(ids.len());
        for (&id, &ty) in ids.iter().zip(types) {
            let value = self.slot(id).ok_or(UndefinedValue(id))?;
            require(value.ty == ty, rejection)?;
            values.push(*value);
        }
        Ok(values)
    }

    fn arguments(
        &self,
        ids: &[ValueId],
        types: &[TypeId],
        rejection: Failure,
    ) -> Check<Vec<Value>> {
        let values = self.block_arguments(ids, types, rejection)?;
        require(
            values.iter().all(|value| value.tag != Tag::Partial),
            OperandType,
        )?;
        Ok(values)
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
            &|param| {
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
                self.body.mutation_origins.borrow_mut().callers[function.0 as usize]
                    .entry(parameter)
                    .or_default()
                    .push((self.body.id, value.provenance.origins));
            }
        }
        self.array_call(function, values)
    }

    fn call(&self, id: FunctionId, arguments: &[ValueId]) -> Check<u128> {
        let (result, _) = self.call_arguments(id, arguments)?;
        if self.result.is_some() || !matches!(self.schema().ty(result)?, TypeDef::Unit) {
            self.exact_result(Some(result))?;
        }
        Ok(UNBOUND)
    }
}
