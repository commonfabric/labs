//! Effect contracts and compositional checks at calls and handler entries.

use super::{reasons::*, *};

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
            self.storable(handler.argument_row_type)?;
            self.storable(handler.result)?;
            require(
                parameters.first() == Some(&handler.argument_row_type)
                    && result == handler.result
                    && parameters.len() == 1 + handler.state.len(),
                FunctionSignature,
            )?;
            for (&parameter, &input_id) in &handler.state {
                require(parameter.0 != 0, FunctionSignature)?;
                let input = self.input(input_id)?;
                require(
                    parameter_type(parameters, parameter)? == input.ty,
                    FunctionSignature,
                )?;
                if let InputKind::Reference { reads, writes } = &input.kind {
                    if binding_reference(self.reference(input.ty)?) {
                        for summary in [&function.effects.reads, &handler.effects.reads] {
                            let expected = binding_obligation(self, summary, parameter, input.ty)?;
                            require(expected.is_none_or(|id| id == input_id), UndeclaredRead)?;
                        }
                    } else if let Some(actual) =
                        handler.effects.reads.through_parameters.get(&parameter)
                    {
                        require(actual.is_subset(reads), UndeclaredRead)?;
                    }
                    if let Some(actual) = handler.effects.writes_through_parameters.get(&parameter)
                    {
                        require(actual.is_subset(writes), UndeclaredReferenceWrite)?;
                    }
                }
            }
            self.effect_summary(&handler.effects, parameters, false)?;
            let effects = &handler.effects;
            for relation in effects
                .creates
                .iter()
                .chain(&effects.removes)
                .chain(effects.writes.iter().map(|f| &f.relation))
            {
                require(
                    !self
                        .plan
                        .rules
                        .get(&RuleId(relation.0))
                        .is_some_and(|r| matches!(r.principal, RulePrincipal::Writer { .. })),
                    InvalidRule,
                )?;
            }
            let check_writer = |policy: Option<PolicyId>| -> Check {
                let Some(policy) = policy else {
                    return Ok(());
                };
                let reviewed = &self.policy(policy)?.reviewed;
                self.charge(reviewed.len())?;
                require(
                    reviewed.iter().all(|writers| writers.contains(&id)),
                    InvalidPolicy,
                )
            };
            for field in &handler.effects.writes {
                let relation = &self.plan.relations[&field.relation];
                check_writer(relation.fields[&field.field].write_ceiling)?;
            }
            for relation in handler
                .effects
                .creates
                .iter()
                .chain(&handler.effects.removes)
            {
                check_writer(self.plan.relations[relation].policies.authorized_writers)?;
            }
            cover(
                self,
                &handler.effects,
                &function.effects,
                parameters,
                &|param| Ok((1_u128 << param.0, None)),
            )?;
            if let Some(verb) = handler.exported_verb {
                require(
                    self.plan
                        .interface
                        .verbs
                        .get(&verb)
                        .ok_or(UnknownVerb(verb))?
                        .handler
                        == id,
                    FunctionSignature,
                )?;
            }
        }
        for effect in self.plan.effects.values() {
            let (_, request) = self.durable_pure(effect.request)?;
            require(!effect.sink.index_key().is_empty(), InvalidBinding)?;
            self.storable(request)?;
            self.storable(effect.response)?;
            require(
                !matches!(self.ty(request)?, TypeDef::Signature { .. }),
                FunctionSignature,
            )?;
            require(
                effect.response == self.durable_handler(effect.receiver)?.argument_row_type,
                FunctionSignature,
            )?;
        }
        // One pass over the bodies finds the rules that each function issues for.
        let mut issues = Vec::new();
        if !self.plan.rules.is_empty() {
            for function in &self.plan.functions {
                let mut rules = Vec::new();
                let mut visited = 0;
                function.body.contains_op(|op| {
                    visited += 1;
                    if let Operation::Issue { rule, .. } = op {
                        rules.push(*rule);
                    }
                    false
                });
                self.charge_scan(visited)?;
                issues.push(rules);
            }
        }
        for (&id, rule) in &self.plan.rules {
            let query = self.durable_query(rule.query)?;
            require(!self.reads_session(rule.query)?, InvalidRule)?;
            let handler = self.durable_handler(rule.handler)?;
            if let RulePrincipal::Writer {
                scope,
                output,
                agent,
                ceiling,
                ..
            } = rule.principal
            {
                let marker = self.relation(RelationId(id.0))?;
                let dependencies = query.dependencies(self.plan);
                // The scope check walks the same entries again.
                self.charge(dependencies.work.saturating_mul(2))?;
                let mut issued = false;
                for function in dependencies.functions {
                    let rules = issues.get(function.0 as usize);
                    let rules = rules.ok_or(UnknownFunction(function))?;
                    self.charge_scan(rules.len())?;
                    issued |= rules.contains(&id);
                }
                require(
                    rule.mode == RuleMode::LatestState
                        && rule.trigger == RuleTrigger::Change
                        && rule.budget.effects > 0
                        && scope != Scope::PerSession
                        && marker.scope == scope
                        && marker.source == RelationSource::Stored
                        && marker.fields.len() == 12
                        && marker
                            .fields
                            .get(&FieldId(11))
                            .is_some_and(|f| f.ty.ty == output && f.ty.optional)
                        && issued
                        && self.plan.issue_scope_allows(query, scope),
                    InvalidRule,
                )?;
                for slot in 0..11 {
                    let field = &marker.fields.get(&FieldId(slot)).ok_or(InvalidRule)?.ty;
                    let expected = match slot {
                        3 | 4 | 6 | 8 | 9 => TypeDef::Int,
                        _ => TypeDef::Bytes,
                    };
                    require(
                        field.optional == (slot >= 9) && self.ty(field.ty)? == &expected,
                        InvalidRule,
                    )?;
                }
                self.storable(output)?;
                if let Some(policy) = ceiling {
                    require(
                        agent && self.plan.policies.contains_key(&policy),
                        InvalidRule,
                    )?;
                }
                let TypeDef::Record { fields } = self.ty(output)? else {
                    return Err(InvalidRule);
                };
                require(
                    (if agent {
                        matches!(fields.len(), 4 | 5)
                    } else {
                        fields.len() == 3
                    }) && fields
                        .get(&1)
                        .is_some_and(|f| !f.optional && matches!(self.ty(f.ty), Ok(TypeDef::Bool))),
                    InvalidRule,
                )?;
                let error = fields.get(&0).ok_or(InvalidRule)?;
                let result = fields.get(&if agent { 3 } else { 2 }).ok_or(InvalidRule)?;
                require(
                    error.optional && self.ty(error.ty)? == &TypeDef::String && result.optional,
                    InvalidRule,
                )?;
                if agent {
                    // A four-field plan reads only the message of a failure.
                    if fields.len() == 5 {
                        let class = fields.get(&4).ok_or(InvalidRule)?;
                        let TypeDef::Enum { cases } = self.ty(class.ty)? else {
                            return Err(InvalidRule);
                        };
                        let classes = commonfabric_core_ir::agent::AgentFailure::ALL;
                        require(
                            class.optional
                                && cases.len() == classes.len()
                                && classes.into_iter().all(|c| {
                                    cases
                                        .get(&(c as u32))
                                        .is_some_and(|name| name.index_key() == c.name().as_bytes())
                                }),
                            InvalidRule,
                        )?;
                    }
                    let milestone = fields.get(&2).ok_or(InvalidRule)?;
                    let TypeDef::Record { fields: detail } = self.ty(milestone.ty)? else {
                        return Err(InvalidRule);
                    };
                    require(milestone.optional && detail.len() == 3, InvalidRule)?;
                    for (index, ty) in [TypeDef::String, TypeDef::Number, TypeDef::Number]
                        .into_iter()
                        .enumerate()
                    {
                        let part = detail.get(&(index as u32)).ok_or(InvalidRule)?;
                        require(!part.optional && self.ty(part.ty)? == &ty, InvalidRule)?;
                    }
                }
                if agent {
                    let effect = self.effect(EffectId(id.0))?;
                    let body = &self.function(handler.function)?.body;
                    require(
                        handler.exported_verb.is_none()
                            && handler.state.is_empty()
                            && effect.response == marker.row_type
                            && !effect.repeatable
                            && effect.sink == Text::from("harness")
                            && matches!(body.instructions.as_slice(),[Instruction{operation:Operation::Enqueue{effect,request:ValueId(0)},..}] if effect.0==id.0),
                        InvalidRule,
                    )?;
                } else {
                    require(
                        handler.exported_verb.is_some()
                            && !self.plan.effects.contains_key(&EffectId(id.0)),
                        InvalidRule,
                    )?;
                }
            } else {
                require(
                    query.output.row_type == handler.argument_row_type,
                    InvalidRule,
                )?;
            }
            match &rule.trigger {
                RuleTrigger::Demand { view } => {
                    self.view(*view)?;
                    // A consumer selects the stored rows a prompt is made
                    // from. It cannot supply any part of the prompt itself.
                    if !self.predecessor && self.plan.reply(id).is_some() {
                        for parameter in &query.parameters {
                            require(
                                parameter.source != ParameterSource::Caller
                                    || matches!(
                                        self.ty(parameter.ty)?,
                                        TypeDef::Reference {
                                            kind: RefKind::RowRef { .. }
                                        }
                                    ),
                                InvalidRule,
                            )?;
                        }
                    }
                    let effects = &handler.effects;
                    require(effects.sends.is_empty(), InvalidRule)?;
                    self.charge(effects.effects.len())?;
                    for &id in &effects.effects {
                        require(self.effect(id)?.repeatable, InvalidRule)?;
                    }
                }
                RuleTrigger::Freshness { seconds } => require(*seconds > 0, InvalidRule)?,
                RuleTrigger::Schedule { schedule } => {
                    require(!schedule.index_key().is_empty(), InvalidRule)?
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

    /// Finds state of one session in the inputs of a query and in the reads of
    /// the functions that it calls. CLIENT-56 also applies to submitted plans
    /// without author source.
    pub(super) fn session_query(&self, query: &QueryDef) -> Check<bool> {
        let session_field = |field: &FieldUse| {
            self.plan.interface.field_scopes.get(field) == Some(&Scope::PerSession)
                || self
                    .plan
                    .relations
                    .get(&field.relation)
                    .is_some_and(|r| r.scope == Scope::PerSession)
        };
        for input in &query.inputs {
            let session = match input {
                ViewInput::Relation { relation }
                | ViewInput::NextExpiry { relation }
                | ViewInput::Members {
                    collection: CollectionSource::Relation { relation },
                    ..
                } => self.relation(*relation)?.scope == Scope::PerSession,
                ViewInput::Binding { input }
                | ViewInput::MirrorPosition { input }
                | ViewInput::Members {
                    collection: CollectionSource::Binding { input },
                    ..
                } => self.input(*input)?.scope == Some(Scope::PerSession),
                ViewInput::BindingRelation { input, relation } => {
                    self.input(*input)?.scope == Some(Scope::PerSession)
                        || self.relation(*relation)?.scope == Scope::PerSession
                }
                ViewInput::ThroughField { target, field } => {
                    self.relation(*target)?.scope == Scope::PerSession || session_field(field)
                }
                ViewInput::Override { field }
                | ViewInput::Members {
                    collection: CollectionSource::Field { field },
                    ..
                } => session_field(field),
                _ => false,
            };
            if session {
                return Ok(true);
            }
        }
        let dependencies = query.dependencies(self.plan);
        self.charge(dependencies.work)?;
        for function in dependencies.functions {
            let reads = &self.function(function)?.effects.reads;
            if reads.fields.iter().any(session_field) {
                return Ok(true);
            }
            for &relation in &reads.relations {
                if self.relation(relation)?.scope == Scope::PerSession {
                    return Ok(true);
                }
            }
            for &input in &reads.inputs {
                if self.input(input)?.scope == Some(Scope::PerSession) {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    pub fn effect_summary(&self, effects: &EffectSummary, params: &[TypeId], pure: bool) -> Check {
        self.limit(params.len() <= MAX_PARAMETERS)?;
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
        for (uses, write) in [
            (&effects.reads.through_parameters, false),
            (&effects.writes_through_parameters, true),
        ] {
            for (&param, fields) in uses {
                let ty = parameter_type(params, param)?;
                let reference = self.reference(ty)?;
                if !write && binding_reference(reference) {
                    binding_obligation(self, &effects.reads, param, ty)?;
                } else {
                    for &field in fields {
                        self.reference_field(reference, field, write)?;
                    }
                }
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
                    self.durable_handler(handler)?;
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
        let reads = &self.function(function)?.effects.reads;
        let stated = binding_obligation(self, reads, parameter, ty)?;
        let states = self.states_for(function);
        if states.is_empty() {
            if stated.is_some() {
                return Ok(stated);
            }
            // A singleton binding contract has an unambiguous formal and input.
            if parameters
                .iter()
                .filter(|&&parameter| parameter == ty)
                .count()
                != 1
            {
                return Ok(None);
            }
            self.charge(reads.inputs.len())?;
            let mut binding = None;
            for &input in &reads.inputs {
                if self.input(input)?.ty == ty {
                    require(binding.is_none(), UndeclaredRead)?;
                    binding = Some(input);
                }
            }
            Ok(binding)
        } else {
            self.charge(states.len())?;
            let declared = |state: &PlanTable<ParameterId, InputId>| {
                state
                    .get(&parameter)
                    .copied()
                    .filter(|id| reads.inputs.contains(id))
            };
            let binding = declared(states[0]);
            require(
                stated.is_none_or(|input| binding == Some(input))
                    && states.iter().all(|state| declared(state) == binding),
                UndeclaredRead,
            )?;
            Ok(binding)
        }
    }

    pub fn cover_binding(
        &self,
        caller: FunctionId,
        callee: FunctionId,
        parameter: ParameterId,
        ty: TypeId,
        sources: u128,
    ) -> Check {
        if let Some(expected) = self.required_binding(callee, parameter, ty)? {
            require(
                sources != 0 && sources & (UNBOUND | LOCAL) == 0,
                UndeclaredRead,
            )?;
            for source in origins(sources) {
                require(
                    self.parameter_binding(caller, source, ty)? == Some(expected),
                    UndeclaredRead,
                )?;
            }
        }
        Ok(())
    }

    /// Returns the input whose identity a caller must establish for the argument.
    pub fn required_binding(
        &self,
        function: FunctionId,
        parameter: ParameterId,
        ty: TypeId,
    ) -> Check<Option<InputId>> {
        match self.ty(ty)? {
            TypeDef::Reference { kind } if binding_reference(kind) => {
                self.parameter_binding(function, parameter, ty)
            }
            _ => Ok(None),
        }
    }
}

fn binding_reference(kind: &RefKind) -> bool {
    matches!(
        kind,
        RefKind::Collection { .. } | RefKind::Query { .. } | RefKind::Output { .. }
    )
}

/// These references have no field slots. Their per-parameter read entry uses
/// one slot to name the binding ID, which must also appear in the input set.
fn binding_obligation(
    schema: &Schema<'_>,
    reads: &ReadSummary,
    parameter: ParameterId,
    ty: TypeId,
) -> Check<Option<InputId>> {
    let Some(slots) = reads.through_parameters.get(&parameter) else {
        return Ok(None);
    };
    require(slots.len() == 1, UndeclaredRead)?;
    let input = InputId(slots.first().ok_or(UndeclaredRead)?.0);
    require(
        reads.inputs.contains(&input) && schema.input(input)?.ty == ty,
        UndeclaredRead,
    )?;
    Ok(Some(input))
}

pub(super) fn parameter_type(types: &[TypeId], param: ParameterId) -> Check<TypeId> {
    types
        .get(param.0 as usize)
        .copied()
        .ok_or(UnknownParameter(param))
}

pub(super) const UNBOUND: u128 = 1 << MAX_PARAMETERS;

pub(super) const LOCAL: u128 = UNBOUND << 1;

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
    fields: &PlanTable<ParameterId, PlanKeys<FieldId>>,
    parameter: ParameterId,
    field: FieldId,
    rejection: Failure,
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
    parameters: &[TypeId],
    origin: &dyn Fn(ParameterId) -> Check<(u128, Option<TypeId>)>,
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
    for (declared, actual, reading) in [
        (
            &caller.reads.through_parameters,
            &callee.reads.through_parameters,
            true,
        ),
        (
            &caller.writes_through_parameters,
            &callee.writes_through_parameters,
            false,
        ),
    ] {
        for (&param, fields) in actual {
            if fields.is_empty()
                || (reading
                    && binding_reference(schema.reference(parameter_type(parameters, param)?)?))
            {
                continue;
            }
            let (sources, ty) = origin(param)?;
            require(
                sources != 0 && sources & UNBOUND == 0,
                InvalidReferenceOrigin,
            )?;
            for source in origins(sources) {
                require(
                    declared
                        .get(&source)
                        .is_some_and(|allowed| fields.is_subset(allowed)),
                    if reading {
                        UndeclaredRead
                    } else {
                        UndeclaredReferenceWrite
                    },
                )?;
            }
            if sources & LOCAL != 0 {
                let kind = schema.reference(ty.ok_or(InvalidReferenceOrigin)?)?;
                let row = match *kind {
                    RefKind::RowRef { row_type }
                    | RefKind::FieldRef { row_type, .. }
                    | RefKind::Writable { row_type, .. } => row_type,
                    _ => return Err(InvalidReferenceKind),
                };
                let relations = schema.relations_for(row)?;
                require(!relations.is_empty(), InvalidReferenceOrigin)?;
                schema.charge(relations.len().saturating_mul(fields.len()))?;
                for &relation in relations {
                    for &field in fields {
                        let target = FieldUse { relation, field };
                        if reading {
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
                    && sources & (UNBOUND | LOCAL) == 0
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
