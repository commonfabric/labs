//! Facts about one declaration that many uses ask for. Each one is computed
//! once, so that its cost does not multiply with the number of uses.

use std::cell::{Cell, OnceCell};

use super::{
    reasons::*,
    schema::{Budget, scan_work},
    *,
};

pub(super) struct Facts<'a> {
    policies: PlanTable<PolicyId, PolicyFacts<'a>>,
    queries: PlanTable<QueryId, QueryFacts>,
    handlers: PlanTable<HandlerId, HandlerFacts>,
}

/// What one policy requires.
pub(super) struct PolicyFacts<'a> {
    /// The mandatory gesture.
    pub action: Option<&'a PolicyAtom>,
    contract: Option<UiContract>,
    pub adds_integrity: bool,
    pub write_conditions: bool,
    pub session_local: bool,
    /// The handlers that each clause with only reviewed writers admits.
    pub reviewed: Vec<PlanKeys<HandlerId>>,
}

#[derive(Default)]
struct QueryFacts {
    /// The room snapshot fields that the query reads.
    presence: OnceCell<PlanKeys<FieldUse>>,
    /// Whether the query of a rule reads state of one session.
    session: OnceCell<bool>,
}

#[derive(Default)]
struct HandlerFacts {
    /// The gestures of its reviewed writer conditions.
    contracts: Vec<UiContract>,
    /// The policies that require a gesture for the fields that it writes.
    gestures: Vec<PolicyId>,
    /// The fields of one session that the handler reads.
    session: OnceCell<PlanKeys<FieldUse>>,
    /// Whether the handler passed the check for a session-local event.
    local: Cell<bool>,
}

/// Returns the kept value, or computes it for the first use.
fn once<T>(kept: &OnceCell<T>, compute: impl FnOnce() -> Check<T>) -> Check<&T> {
    if let Some(value) = kept.get() {
        return Ok(value);
    }
    let value = compute()?;
    Ok(kept.get_or_init(|| value))
}

/// A stored predecessor supplies a schema for row carry only. Its original
/// handler-only gesture condition can never authorize a new execution.
fn writer_id(predecessor: bool, atom: &PolicyAtom) -> Option<HandlerId> {
    if predecessor && let Some(handler) = predecessor_writer(atom) {
        return Some(handler);
    }
    atom.writer().map(|(handler, _)| handler)
}

/// Finds the handlers that the clauses with only reviewed writers admit.
/// Ordinary writer restrictions are checked at commit. A reviewed writer must
/// also have a valid static binding.
fn reviewed_writers(policy: &PolicyDef, predecessor: bool) -> Vec<PlanKeys<HandlerId>> {
    let mut reviewed = Vec::new();
    for clause in policy.authorized_writers.iter().flat_map(|w| &w.clauses) {
        let mut writers = Vec::new();
        let (mut found, mut other) = (false, false);
        for atom in &clause.alternatives {
            found |= atom.kind == atom_kind::REVIEWED_HANDLER;
            other |= !matches!(atom.kind, atom_kind::HANDLER | atom_kind::REVIEWED_HANDLER);
            if let Some(id) = writer_id(predecessor, atom) {
                writers.push(id);
            }
        }
        if found && !other {
            reviewed.push(writers.into_iter().collect());
        }
    }
    reviewed
}

impl<'a> Facts<'a> {
    pub fn new(plan: &'a ExecutablePlan, budget: &Budget, predecessor: bool) -> Check<Self> {
        let policies = plan.policies.iter().map(|(&id, policy)| {
            let action = policy.condition(atom_kind::UI_ACTION);
            let facts = PolicyFacts {
                action,
                contract: action.and_then(PolicyAtom::ui_contract),
                adds_integrity: policy.condition(atom_kind::ADD_INTEGRITY).is_some(),
                write_conditions: policy.has_write_conditions(),
                session_local: policy.session_local(),
                reviewed: reviewed_writers(policy, predecessor),
            };
            (id, facts)
        });
        let policies: PlanTable<_, _> = policies.collect();
        let queries = plan.queries.keys().map(|&id| (id, QueryFacts::default()));
        let queries = queries.collect();
        let mut handlers = PlanTable::<_, HandlerFacts>::new();
        for (&id, handler) in &plan.handlers {
            // Each writable parameter compares its row type with every relation.
            let parameters = handler.effects.writes_through_parameters.len();
            budget.charge(1 + scan_work(parameters.saturating_mul(plan.relations.len())))?;
            let ceilings: PlanKeys<_> = plan.write_ceilings(id).collect();
            let mut facts = HandlerFacts::default();
            for &policy in &ceilings {
                let action = policies.get(&policy).and_then(|policy| policy.action);
                if action.is_some_and(|atom| atom.binds(id)) {
                    facts.gestures.push(policy);
                }
            }
            handlers.insert(id, facts);
        }
        for (id, contract) in plan.writer_actions() {
            if let Some(facts) = handlers.get_mut(&id) {
                facts.contracts.push(contract);
            }
        }
        Ok(Self {
            policies,
            queries,
            handlers,
        })
    }
}

impl<'a> Schema<'a> {
    fn query_facts(&self, id: QueryId) -> Check<&QueryFacts> {
        self.facts.queries.get(&id).ok_or(UnknownQuery(id))
    }

    fn handler_facts(&self, id: HandlerId) -> Check<&HandlerFacts> {
        self.facts.handlers.get(&id).ok_or(UnknownHandler(id))
    }

    pub(super) fn writer_id(&self, atom: &PolicyAtom) -> Option<HandlerId> {
        writer_id(self.predecessor, atom)
    }

    pub fn policy(&self, id: PolicyId) -> Check<&PolicyFacts<'a>> {
        self.facts.policies.get(&id).ok_or(UnknownPolicy(id))
    }

    /// Collects the room snapshot fields that a query reads, directly or
    /// through another query.
    pub fn presence(&self, id: QueryId) -> Check<&PlanKeys<FieldUse>> {
        let query = self.query(id)?;
        once(&self.query_facts(id)?.presence, || {
            let dependencies = query.dependencies(self.plan);
            self.charge(dependencies.work)?;
            Ok(dependencies.presence)
        })
    }

    /// Reports whether a query reads a room snapshot, directly or through
    /// another query.
    pub fn reads_room(&self, id: QueryId) -> Check<bool> {
        self.charge(1)?;
        Ok(!self.presence(id)?.is_empty())
    }

    /// Reports whether a query or a function that it calls reads state of one
    /// session.
    pub fn reads_session(&self, id: QueryId) -> Check<bool> {
        let kept = &self.query_facts(id)?.session;
        once(kept, || self.session_query(self.query(id)?)).copied()
    }

    /// Lists the policies that require a gesture for the fields that a handler
    /// writes. A handler that is not declared has none.
    pub fn gestures(&self, id: HandlerId) -> &[PolicyId] {
        self.facts
            .handlers
            .get(&id)
            .map_or(&[], |facts| facts.gestures.as_slice())
    }

    /// Checks the handler and gesture together for each writer alternative and
    /// for the fields that the handler writes.
    pub fn admits_action(&self, handler: HandlerId, contract: &UiContract) -> Check<bool> {
        let HandlerFacts {
            contracts,
            gestures,
            ..
        } = self.handler_facts(handler)?;
        // The event compares its text with each of them.
        let mut text = contract.action.len() + contract.trusted_pattern.len();
        for word in &contract.required_event_integrity {
            text += word.len();
        }
        self.charge_scan(text.saturating_mul(contracts.len() + gestures.len()))?;
        Ok(
            (contracts.is_empty() && gestures.is_empty() && self.plan.reviews_membership(handler))
                || contracts.contains(contract)
                || gestures.iter().any(|&id| {
                    self.policy(id)
                        .is_ok_and(|policy| policy.contract.as_ref() == Some(contract))
                }),
        )
    }

    /// Collects the fields of one session that a handler reads. Each event that
    /// calls the handler has to declare them.
    pub fn session_reads(&self, id: HandlerId) -> Check<&PlanKeys<FieldUse>> {
        once(&self.handler_facts(id)?.session, || {
            let function = self.function(self.handler(id)?.function)?;
            let reads = &function.effects.reads;
            let session = |id: &RelationId| self.plan.relations[id].scope == Scope::PerSession;
            let mut expected = Vec::new();
            self.charge(reads.fields.len())?;
            for field in &reads.fields {
                if session(&field.relation) {
                    expected.push(field.clone());
                }
            }
            // A captured writable singleton is a field even when the handler
            // accesses it through a parameter instead of a row instruction.
            let params = &function.body.parameters;
            for (&parameter, fields) in &reads.through_parameters {
                if let RefKind::Writable { row_type, field } =
                    self.reference(effects::parameter_type(params, parameter)?)?
                    && fields.contains(field)
                {
                    for &relation in self.relations_for(*row_type)? {
                        if session(&relation) {
                            expected.push(FieldUse {
                                relation,
                                field: *field,
                            });
                        }
                    }
                }
            }
            Ok(expected.into_iter().collect())
        })
    }

    /// Runs the check of a handler that a session-local event can call, unless
    /// it passed for an earlier event.
    pub fn session_local(&self, id: HandlerId) -> Check {
        let passed = &self.handler_facts(id)?.local;
        if !passed.get() {
            self.local_handler(id)?;
            passed.set(true);
        }
        Ok(())
    }
}
