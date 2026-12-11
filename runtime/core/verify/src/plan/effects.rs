//! Effect contracts and compositional checks at calls and handler entries.

use super::{PlanRejection::*, *};

impl Schema<'_> {
    pub fn declarations(&self) -> Check {
        for function in &self.plan.functions {
            let (parameters, _) = self.signature(function.signature)?;
            self.effect_summary(
                &function.effects,
                parameters,
                function.kind == FunctionKind::Pure,
            )?;
            for &callee in &function.calls {
                self.function(callee)?;
            }
        }
        for (&id, handler) in &self.plan.handlers {
            let function = self.function(handler.function)?;
            require(function.kind == FunctionKind::Handler, InvalidFunctionKind)?;
            let (parameters, result) = self.signature(function.signature)?;
            self.row(handler.argument_row_type)?;
            self.ty(handler.result)?;
            require(
                parameters.first() == Some(&handler.argument_row_type)
                    && result == handler.result
                    && parameters.len() == 1 + handler.state.len(),
                FunctionSignature,
            )?;
            for (parameter, input) in &handler.state {
                require(parameter.0 != 0, FunctionSignature)?;
                let input = self.input(*input)?;
                require(
                    parameter_type(parameters, *parameter)? == input.ty,
                    FunctionSignature,
                )?;
                if let InputKind::Reference { reads, writes } = &input.kind {
                    if let Some(actual) = handler.effects.reads.through_parameters.get(parameter) {
                        require(actual.is_subset(reads), UndeclaredRead)?;
                    }
                    if let Some(actual) = handler.effects.writes_through_parameters.get(parameter) {
                        require(actual.is_subset(writes), UndeclaredReferenceWrite)?;
                    }
                }
            }
            self.effect_summary(&handler.effects, parameters, false)?;
            cover(self, &handler.effects, &function.effects, |param| {
                Ok((1_u128 << param.0, None))
            })?;
            if let Some(verb) = handler.exported_verb {
                require(
                    lookup(&self.plan.interface.verbs, verb, UnknownVerb(verb))?.handler == id,
                    FunctionSignature,
                )?;
            }
        }
        for effect in self.plan.effects.values() {
            let (_, request) = self.pure(effect.request)?;
            require(!effect.sink.to_utf16().is_empty(), InvalidBinding)?;
            self.storable(request)?;
            self.storable(effect.response)?;
            require(
                !matches!(self.ty(request)?, TypeDef::Signature { .. }),
                FunctionSignature,
            )?;
            require(
                effect.response == self.handler(effect.receiver)?.argument_row_type,
                FunctionSignature,
            )?;
        }
        for rule in self.plan.rules.values() {
            let query = self.query(rule.query)?;
            require(
                query.output.row_type == self.handler(rule.handler)?.argument_row_type,
                InvalidRule,
            )?;
            match &rule.trigger {
                RuleTrigger::Demand { view } => {
                    self.view(*view)?;
                }
                RuleTrigger::Freshness { seconds } => require(*seconds > 0, InvalidRule)?,
                RuleTrigger::Schedule { schedule } => {
                    require(!schedule.to_utf16().is_empty(), InvalidRule)?
                }
                RuleTrigger::Change => {}
            }
            require(
                rule.budget.fuel > 0 && rule.budget.interval_seconds > 0,
                InvalidRule,
            )?;
        }
        Ok(())
    }

    pub fn effect_summary(&self, effects: &EffectSummary, params: &[TypeId], pure: bool) -> Check {
        require(params.len() <= 64, SizeLimit)?;
        if pure {
            require(
                effects.writes.is_empty()
                    && effects.writes_through_parameters.is_empty()
                    && effects.creates.is_empty()
                    && effects.creates_instances.is_empty()
                    && effects.removes.is_empty()
                    && effects.sends.is_empty()
                    && effects.effects.is_empty()
                    && effects.context.is_empty(),
                PureEffects,
            )?;
        }
        for &relation in effects
            .reads
            .relations
            .iter()
            .chain(&effects.creates)
            .chain(&effects.removes)
        {
            self.relation(relation)?;
        }
        for field in effects.reads.fields.iter().chain(&effects.writes) {
            self.field_use(field)?;
        }
        for (&param, fields) in &effects.reads.through_parameters {
            let reference = self.reference(parameter_type(params, param)?)?;
            for &field in fields {
                self.reference_field(reference, field, false)?;
            }
        }
        for (&param, fields) in &effects.writes_through_parameters {
            let reference = self.reference(parameter_type(params, param)?)?;
            for &field in fields {
                self.reference_field(reference, field, true)?;
            }
        }
        for &query in &effects.reads.queries {
            self.query(query)?;
        }
        for &input in &effects.reads.inputs {
            self.input(input)?;
        }
        for &sub_plan in &effects.creates_instances {
            self.sub_plan(sub_plan)?;
        }
        for &effect in &effects.effects {
            self.effect(effect)?;
        }
        for target in &effects.sends {
            match *target {
                EventTarget::Handler { handler } => {
                    self.handler(handler)?;
                }
                EventTarget::Member { interface, verb } => {
                    self.verb(interface, verb)?;
                }
                EventTarget::VerbParameter { parameter } => {
                    require(
                        matches!(
                            self.reference(parameter_type(params, parameter)?)?,
                            RefKind::Verb { .. }
                        ),
                        InvalidReferenceKind,
                    )?;
                }
            }
        }
        Ok(())
    }

    /// Finds the input a function's read contract assigns to a reference parameter.
    pub fn parameter_binding(
        &self,
        function: FunctionId,
        parameter: ParameterId,
        ty: TypeId,
    ) -> Check<Option<InputId>> {
        let (parameters, _) = self.function_signature(function)?;
        require(parameter_type(parameters, parameter)? == ty, UndeclaredRead)?;
        let reads = &self.function(function)?.effects.reads.inputs;
        let states = self.states_for(function);
        let mut binding = None;
        if states.is_empty() {
            // The read summary identifies inputs by ID. A helper's type can
            // select one of those IDs only when the declaration is unambiguous.
            self.charge(reads.len())?;
            for &id in reads {
                if self.input(id)?.ty == ty {
                    require(binding.is_none(), UndeclaredRead)?;
                    binding = Some(id);
                }
            }
        } else {
            self.charge(states.len())?;
            let declared = |state: &BTreeMap<ParameterId, InputId>| {
                state
                    .get(&parameter)
                    .copied()
                    .filter(|id| reads.contains(id))
            };
            binding = declared(states[0]);
            require(
                states.iter().all(|state| declared(state) == binding),
                UndeclaredRead,
            )?;
        }
        Ok(binding)
    }

    pub fn cover_binding(
        &self,
        caller: FunctionId,
        callee: FunctionId,
        parameter: ParameterId,
        ty: TypeId,
        sources: u128,
    ) -> Check {
        let TypeDef::Reference { kind } = self.ty(ty)? else {
            return Ok(());
        };
        let local_row = match kind {
            RefKind::Collection { row_type } => Some(*row_type),
            RefKind::RowRef { .. } | RefKind::Query { .. } | RefKind::Output { .. } => None,
            _ => return Ok(()),
        };
        if let Some(expected) = self.parameter_binding(callee, parameter, ty)? {
            require(sources != 0 && sources & UNBOUND == 0, UndeclaredRead)?;
            for source in origins(sources) {
                require(
                    self.parameter_binding(caller, source, ty)? == Some(expected),
                    UndeclaredRead,
                )?;
            }
        } else if let Some(row) = local_row {
            // A relation-only collection contract accepts local collections.
            let reads = &self.function(callee)?.effects.reads.relations;
            let relations = self.relations_for(row);
            self.charge(relations.len())?;
            if relations.iter().any(|id| reads.contains(id)) {
                for source in origins(sources) {
                    require(
                        self.states_for(caller).is_empty()
                            && self.parameter_binding(caller, source, ty)?.is_none(),
                        UndeclaredRead,
                    )?;
                }
            }
        }
        Ok(())
    }
}

pub(super) fn parameter_type(types: &[TypeId], param: ParameterId) -> Check<TypeId> {
    types
        .get(param.0 as usize)
        .copied()
        .ok_or(UnknownParameter(param))
}

pub(super) const UNBOUND: u128 = 1 << 64;

pub(super) fn origins(bits: u128) -> impl Iterator<Item = ParameterId> {
    let mut pending = bits & (UNBOUND - 1);
    std::iter::from_fn(move || {
        if pending == 0 {
            return None;
        }
        let index = pending.trailing_zeros();
        pending &= pending - 1;
        Some(ParameterId(index))
    })
}

pub(super) fn covers_parameter(
    fields: &BTreeMap<ParameterId, std::collections::BTreeSet<FieldId>>,
    parameter: ParameterId,
    field: FieldId,
    rejection: PlanRejection,
) -> Check {
    require(
        fields
            .get(&parameter)
            .is_some_and(|fields| fields.contains(&field)),
        rejection,
    )
}

/// Checks one call edge. All bodies are checked against their own contracts.
pub(super) fn cover(
    schema: &Schema<'_>,
    caller: &EffectSummary,
    callee: &EffectSummary,
    origin: impl Fn(ParameterId) -> Check<(u128, Option<TypeId>)>,
) -> Check {
    let read = &callee.reads;
    let formal = read
        .through_parameters
        .values()
        .chain(callee.writes_through_parameters.values());
    let fields = formal.map(|set| set.len() + 1).sum::<usize>();
    schema.charge(
        1 + read.relations.len()
            + read.fields.len()
            + read.queries.len()
            + read.inputs.len()
            + 64 * fields
            + callee.writes.len()
            + callee.creates.len()
            + callee.creates_instances.len()
            + callee.removes.len()
            + callee.sends.len()
            + callee.effects.len()
            + callee.context.len(),
    )?;
    require(
        callee.reads.relations.is_subset(&caller.reads.relations)
            && callee.reads.fields.is_subset(&caller.reads.fields)
            && callee.reads.queries.is_subset(&caller.reads.queries)
            && callee.reads.inputs.is_subset(&caller.reads.inputs),
        UndeclaredRead,
    )?;
    require(callee.writes.is_subset(&caller.writes), UndeclaredWrite)?;
    for (declared, actual, rejection) in [
        (
            &caller.reads.through_parameters,
            &callee.reads.through_parameters,
            UndeclaredRead,
        ),
        (
            &caller.writes_through_parameters,
            &callee.writes_through_parameters,
            UndeclaredReferenceWrite,
        ),
    ] {
        for (&param, fields) in actual {
            if fields.is_empty() {
                continue;
            }
            let (sources, ty) = origin(param)?;
            require(sources != 0, InvalidReferenceOrigin)?;
            for source in origins(sources) {
                require(
                    declared
                        .get(&source)
                        .is_some_and(|allowed| fields.is_subset(allowed)),
                    rejection,
                )?;
            }
            if sources & UNBOUND != 0 {
                let kind = schema.reference(ty.ok_or(InvalidReferenceOrigin)?)?;
                let row = match *kind {
                    RefKind::RowRef { row_type }
                    | RefKind::FieldRef { row_type, .. }
                    | RefKind::Writable { row_type, .. } => row_type,
                    _ => return Err(InvalidReferenceKind),
                };
                let relations = schema.relations_for(row);
                require(!relations.is_empty(), InvalidReferenceOrigin)?;
                schema.charge(relations.len().saturating_mul(fields.len()))?;
                for &relation in relations {
                    for &field in fields {
                        let target = FieldUse { relation, field };
                        if rejection == UndeclaredRead {
                            require(
                                caller.reads.relations.contains(&relation)
                                    && caller.reads.fields.contains(&target),
                                UndeclaredRead,
                            )?;
                        } else {
                            require(caller.writes.contains(&target), UndeclaredWrite)?;
                        }
                    }
                }
            }
        }
    }
    require(
        callee.creates.is_subset(&caller.creates)
            && callee
                .creates_instances
                .is_subset(&caller.creates_instances),
        UndeclaredCreation,
    )?;
    require(callee.removes.is_subset(&caller.removes), UndeclaredRemoval)?;
    for target in &callee.sends {
        if let EventTarget::VerbParameter { parameter } = target {
            let (sources, _) = origin(*parameter)?;
            require(
                sources != 0
                    && sources & UNBOUND == 0
                    && origins(sources).all(|parameter| {
                        caller
                            .sends
                            .contains(&EventTarget::VerbParameter { parameter })
                    }),
                UndeclaredSend,
            )?;
        } else {
            require(caller.sends.contains(target), UndeclaredSend)?;
        }
    }
    require(callee.effects.is_subset(&caller.effects), UndeclaredEffect)?;
    require(callee.context.is_subset(&caller.context), UndeclaredContext)
}
