//! A single output trace can include a predicate, a comparator, slice bounds
//! and a final projection. The compiler can assign the same function number
//! to a slice bound and the first predicate. Keep both kinds of evidence.

use super::*;
use crate::PlanLock;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct QueryMatch {
    pub site: QuerySite,
    pub aspect: Aspect,
    pub via: Evidence,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Evidence {
    /// The function containing the read can run in this operator.
    Function,
    /// The operator consumes the same input ID as the read.
    Input,
    /// A candidate when the trace carries only a name. A same-named row
    /// field may also match. This association supplies no policy evidence.
    LockName,
}

#[derive(Default)]
pub(super) struct Uses {
    nodes: Set<QuerySite>,
    inputs: Map<InputId, Vec<(QuerySite, Aspect)>>,
    relations: Map<RelationId, Vec<(QuerySite, Aspect)>>,
}

impl PlanReport {
    /// Connects a flow to its enclosing query stages, their upstream sources
    /// and any queries in the function's conservative read summary.
    pub(super) fn consumers(
        &mut self,
        flow: usize,
        function: FunctionId,
        budget: &mut Budget,
    ) -> Result<Uses> {
        let mut uses = Uses::default();
        let mut pending = vec![];
        let plan = &self.executable;
        for context in self.contexts.get(&function).into_iter().flatten() {
            budget.charge("plan", 16)?;
            if let Context::Query(site, _) = context {
                pending.push(*site);
            }
        }
        for &id in &plan.functions[function.0 as usize].effects.reads.queries {
            budget.charge("plan", 16)?;
            pending.push((id, plan.queries[&id].output.node));
        }
        while let Some(site @ (id, _)) = pending.pop() {
            budget.charge("plan", 48)?;
            if !uses.nodes.insert(site) {
                continue;
            }
            let node = self
                .queries
                .get_mut(&site)
                .ok_or_else(|| invalid("missing query stage"))?;
            node.flow_indices.push(flow);
            for observation in &node.observations {
                budget.charge("plan", 32)?;
                let key = (site, observation.aspect);
                match observation.source {
                    Source::Node(from) | Source::Column(from, _) => pending.push((id, from)),
                    Source::Query(q) => pending.push((q, plan.queries[&q].output.node)),
                    Source::Function(callback) => {
                        let reads = &plan.functions[callback.0 as usize].effects.reads.queries;
                        budget.charge("plan", 16 * reads.len())?;
                        pending.extend(reads.iter().map(|&q| (q, plan.queries[&q].output.node)));
                    }
                    Source::Relation(relation) => {
                        uses.relations.entry(relation).or_default().push(key)
                    }
                    Source::Input(input) => uses.inputs.entry(input).or_default().push(key),
                    Source::Parameter(parameter) => {
                        let params = &plan.queries[&id].parameters;
                        budget.charge("plan", params.len())?;
                        if let Some(Parameter {
                            source: ParameterSource::Input { input },
                            ..
                        }) = params.iter().find(|p| p.id == parameter)
                        {
                            uses.inputs.entry(*input).or_default().push(key);
                        }
                    }
                    _ => {}
                }
            }
        }
        Ok(uses)
    }
}

impl Uses {
    pub(super) fn matches(
        &self,
        plan: &PlanReport,
        lock: &PlanLock,
        read: &flow::Influence,
        budget: &mut Budget,
    ) -> Result<Set<QueryMatch>> {
        let mut matches = Set::new();
        if self.nodes.is_empty() {
            return Ok(matches);
        }
        for context in plan
            .contexts
            .get(&FunctionId(read.function))
            .into_iter()
            .flatten()
        {
            budget.charge("plan", 32)?;
            if let Context::Query(site, aspect) = context
                && self.nodes.contains(site)
            {
                matches.insert(QueryMatch {
                    site: *site,
                    aspect: *aspect,
                    via: Evidence::Function,
                });
            }
        }
        if read.input.is_none() {
            budget.charge("plan", 2 * (8 + plan.root.len() + read.read.len()))?;
        }
        let mut add = |keys: Option<&Vec<(QuerySite, Aspect)>>, via| -> Result<()> {
            for &(site, aspect) in keys.into_iter().flatten() {
                budget.charge("plan", 32)?;
                matches.insert(QueryMatch { site, aspect, via });
            }
            Ok(())
        };
        if let Some(id) = read.input {
            add(self.inputs.get(&InputId(id)), Evidence::Input)?;
        } else {
            let path = format!("{}.{}", plan.root, read.read);
            if let Some(&id) = lock.relations.active.get(&path) {
                add(self.relations.get(&RelationId(id)), Evidence::LockName)?;
            }
            if let Some(&id) = lock.exports.active.get(&format!("input:{path}")) {
                add(self.inputs.get(&InputId(id)), Evidence::LockName)?;
            }
        }
        Ok(matches)
    }
}
