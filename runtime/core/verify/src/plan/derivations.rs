//! Conservative label bounds for verified functions and their observations.

use super::{
    PlanRejection::*,
    flows::{Flows, Join},
    *,
};

pub(super) struct VerifiedLabels {
    pub sites: PlanSet<LabelTarget>,
    pub views: PlanSet<ViewId>,
}

#[derive(Default)]
struct Bound {
    declared: Join,
    runtime: bool,
    unbounded: bool,
}

impl Schema<'_> {
    pub fn derivations(&mut self, flows: &Flows<'_>) -> Check<VerifiedLabels> {
        // Every call (including an array comparator) was checked against
        // this graph. Only facts outside EffectSummary need propagation.
        let mut pending = Vec::new();
        for (index, function) in self.plan.functions.iter().enumerate() {
            let id = FunctionId(index as u32);
            if self.runtime_reads[index].get() {
                pending.push(id);
            }
            for callee in &function.calls {
                self.callers[callee.0 as usize].push(id);
            }
        }
        while let Some(id) = pending.pop() {
            for &caller in &self.callers[id.0 as usize] {
                if !self.runtime_reads[caller.0 as usize].replace(true) {
                    pending.push(caller);
                }
            }
        }
        let mut sites = Vec::new();
        let mut views = Vec::new();
        for (index, definition) in self.plan.functions.iter().enumerate() {
            let function = FunctionId(index as u32);
            let target = LabelTarget::FunctionResult { function };
            if self.derive(flows, &target, &definition.result_label)?
                && !self.plan.labels.contains_key(&target)
            {
                sites.push(target);
            }
        }
        for (&effect, definition) in &self.plan.effects {
            let target = LabelTarget::EffectRequest { effect };
            if self.derive(flows, &target, &definition.request_label)?
                && !self.plan.labels.contains_key(&target)
            {
                sites.push(target);
            }
        }
        for (target, expression) in &self.plan.labels {
            if self.derive(flows, target, expression)? {
                sites.push(target.clone());
            }
        }
        for (&id, view) in &self.plan.views {
            let output = self.plan.interface.outputs.get(&id);
            if view.label == LabelExpr::Dynamic
                && output.is_none_or(|o| o.label == LabelExpr::Dynamic)
            {
                continue;
            }
            let mut bound = Bound::default();
            bound.query(self, view.query)?;
            if flows.derive(self, &mut bound.declared, &view.label)? && !bound.runtime {
                views.push(id);
            }
            if let Some(output) = output {
                flows.derive(self, &mut bound.declared, &output.label)?;
            }
        }
        Ok(VerifiedLabels {
            sites: sites.into_iter().collect(),
            views: views.into_iter().collect(),
        })
    }

    fn derive(
        &self,
        flows: &Flows<'_>,
        target: &LabelTarget,
        expression: &LabelExpr,
    ) -> Check<bool> {
        if *expression == LabelExpr::Dynamic {
            return Ok(false);
        }
        let mut bound = Bound::default();
        match *target {
            LabelTarget::FunctionResult { function } => bound.result(self, function)?,
            LabelTarget::EffectRequest { effect } => {
                bound.function(self, self.effect(effect)?.request)?;
                for (index, caller) in self.plan.functions.iter().enumerate() {
                    self.charge(1)?;
                    if caller.effects.effects.contains(&effect) {
                        bound.function(self, FunctionId(index as u32))?;
                    }
                }
            }
            LabelTarget::SinkValue { ref site }
            | LabelTarget::SinkBranch { ref site }
            | LabelTarget::SinkDestination { ref site } => {
                // A helper runs under the branch label of every caller
                // that can reach the site, even through a recursive call.
                bound.function(self, site.function)?;
                let callers = &self.callers[site.function.0 as usize];
                if !callers.is_empty() {
                    self.charge(self.callers.len() + callers.len())?;
                    let mut visited = vec![false; self.callers.len()];
                    visited[site.function.0 as usize] = true;
                    let mut pending = callers.clone();
                    while let Some(id) = pending.pop() {
                        if !std::mem::replace(&mut visited[id.0 as usize], true) {
                            bound.function(self, id)?;
                            let callers = &self.callers[id.0 as usize];
                            self.charge(callers.len())?;
                            pending.extend(callers);
                        }
                    }
                }
            }
            LabelTarget::OperatorColumn { query, node, .. }
            | LabelTarget::ElementExistence { query, node }
            | LabelTarget::ElementOrder { query, node } => {
                let operator = &self.query(query)?.nodes[node.0 as usize].operator;
                if let Operator::Scan { relation } = operator {
                    // A scan exposes membership independently of each field.
                    let relation = self.relation(*relation)?;
                    bound.membership(relation);
                    if let LabelTarget::OperatorColumn { field, .. } = *target {
                        bound.field(relation, field)?;
                    }
                } else {
                    bound.query(self, query)?;
                }
            }
            LabelTarget::TemplateExistence { template, .. } => {
                bound.query(self, self.view(self.template(template)?.view)?.query)?;
            }
        }
        let proved = flows.derive(self, &mut bound.declared, expression)?;
        require(!proved || !bound.unbounded, UnderivableFlow)?;
        Ok(proved && !bound.runtime)
    }
}

impl Bound {
    // Body verification checks every operand, arm, loop edge and call against
    // this transitive contract. Using its union at every observation keeps
    // control dependencies through merges, early exits, faults and mutations.
    fn function(&mut self, schema: &Schema<'_>, id: FunctionId) -> Check {
        // Sinks inherit the authenticated entry's control label.
        self.runtime |= !schema.states_for(id).is_empty();
        self.result(schema, id)
    }

    fn result(&mut self, schema: &Schema<'_>, id: FunctionId) -> Check {
        let function = schema.function(id)?;
        let effects = &function.effects;
        let reads = &effects.reads;
        schema.charge(
            1 + reads.relations.len()
                + reads.fields.len()
                + reads.queries.len()
                + reads.through_parameters.len()
                + effects.writes.len()
                + effects.removes.len()
                + effects.writes_through_parameters.len(),
        )?;
        let parameters = schema.parameter_reads[id.0 as usize].get();
        // A scalar argument or context value has no plan-declared ceiling.
        // Row and reference reads also have a fixed part, checked below.
        self.unbounded |= !effects.context.is_empty();
        for parameter in effects::origins(u128::from(parameters)) {
            let ty = function.body.parameters[parameter.0 as usize];
            self.unbounded |= !matches!(
                schema.ty(ty)?,
                TypeDef::Row { .. } | TypeDef::Reference { .. }
            );
        }
        // Result bounds are relative to incoming control. A stateless handler
        // that never reads its event has no argument contribution. Every
        // binding of a function has the same verified state arity.
        self.runtime |= parameters != 0
            || schema
                .states_for(id)
                .first()
                .is_some_and(|state| !state.is_empty())
            || !effects.context.is_empty()
            || !reads.inputs.is_empty()
            || schema.runtime_reads[id.0 as usize].get();
        // An overwrite also observes membership and the label of the
        // previous field when the batch is admitted.
        for &relation in reads.relations.iter().chain(&effects.removes) {
            self.membership(schema.relation(relation)?);
        }
        for field in reads.fields.iter().chain(&effects.writes) {
            let relation = schema.relation(field.relation)?;
            self.membership(relation);
            self.field(relation, field.field)?;
        }
        for (&parameter, fields) in reads
            .through_parameters
            .iter()
            .chain(&effects.writes_through_parameters)
        {
            let ty = function.body.parameters[parameter.0 as usize];
            let row = match *schema.reference(ty)? {
                RefKind::RowRef { row_type }
                | RefKind::FieldRef { row_type, .. }
                | RefKind::Writable { row_type, .. } => row_type,
                _ => continue,
            };
            let relations = schema.relations_for(row);
            schema.charge(relations.len().saturating_mul(1 + fields.len()))?;
            for &id in relations {
                let relation = schema.relation(id)?;
                self.membership(relation);
                for &field in fields {
                    self.field(relation, field)?;
                }
            }
        }
        for &query in &reads.queries {
            self.query(schema, query)?;
        }
        Ok(())
    }

    fn membership(&mut self, relation: &RelationDef) {
        let policies = &relation.policies;
        self.runtime |= policies.existence.is_none() && policies.write_ceiling.is_none()
            || !matches!(relation.source, RelationSource::Stored);
        for policy in [policies.existence, policies.write_ceiling]
            .into_iter()
            .flatten()
        {
            self.declared.policy(policy);
        }
    }

    fn field(&mut self, relation: &RelationDef, field: FieldId) -> Check {
        let slot = relation.fields.get(&field).ok_or(UnknownField(field))?;
        let policies = &relation.policies;
        let ceiling = slot.write_ceiling.or(policies.write_ceiling).or(slot.floor);
        self.runtime |= ceiling.is_none() || slot.ty.requires_integrity.is_some();
        for policy in [policies.declared_floor, slot.floor, ceiling]
            .into_iter()
            .flatten()
        {
            self.declared.policy(policy);
        }
        Ok(())
    }

    fn query(&mut self, schema: &Schema<'_>, id: QueryId) -> Check {
        let query = schema.query(id)?;
        schema.charge(1 + query.inputs.len())?;
        self.runtime |= query.viewer_dependent || !query.parameters.is_empty();
        for input in &query.inputs {
            match *input {
                ViewInput::Relation { relation } => self.scan(schema, relation)?,
                ViewInput::ThroughField { ref field, target } => {
                    self.scan(schema, field.relation)?;
                    self.scan(schema, target)?;
                }
                ViewInput::BindingRelation { relation, .. } => {
                    self.runtime = true;
                    self.scan(schema, relation)?;
                }
                ViewInput::Override { ref field } => self.scan(schema, field.relation)?,
                _ => self.runtime = true,
            }
        }
        Ok(())
    }

    fn scan(&mut self, schema: &Schema<'_>, id: RelationId) -> Check {
        let relation = schema.relation(id)?;
        self.membership(relation);
        schema.charge(1 + relation.fields.len())?;
        for &field in relation.fields.keys() {
            self.field(relation, field)?;
        }
        Ok(())
    }
}
