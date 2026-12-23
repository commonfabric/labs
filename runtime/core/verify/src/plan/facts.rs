//! Facts about one declaration that many uses ask for. Each one is computed
//! once, so that its cost does not multiply with the number of uses.

use std::cell::{Cell, OnceCell};

use super::{reasons::*, schema::scan_work, *};

pub(super) struct Facts<'a> {
    policies: PlanTable<PolicyId, PolicyFacts<'a>>,
    queries: PlanTable<QueryId, QueryFacts>,
    handlers: PlanTable<HandlerId, HandlerFacts>,
    /// The gestures that a policy admits for a write by each handler.
    actions: OnceCell<PlanKeys<(HandlerId, UiContract)>>,
}

/// What one policy requires.
pub(super) struct PolicyFacts<'a> {
    /// The mandatory gesture.
    pub action: Option<&'a PolicyAtom>,
    pub adds_integrity: bool,
    pub write_conditions: bool,
    pub session_local: bool,
    /// The handlers that every clause with a reviewed writer admits. None
    /// means that no clause limits them.
    pub reviewed: Option<PlanKeys<HandlerId>>,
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
    gestures: OnceCell<Vec<PolicyId>>,
    session: OnceCell<SessionReads>,
    /// Whether the handler passed the check for a session-local event.
    local: Cell<bool>,
}

/// What a handler reads that belongs to one session.
pub(super) struct SessionReads {
    pub fields: PlanKeys<FieldUse>,
    /// Whether one of its queries reads a room snapshot.
    pub room: bool,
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

/// Finds the handlers that all clauses with a reviewed writer admit.
fn reviewed_writers(policy: &PolicyDef, predecessor: bool) -> Option<PlanKeys<HandlerId>> {
    let mut admitted: Option<PlanKeys<HandlerId>> = None;
    for clause in policy.authorized_writers.iter().flat_map(|w| &w.clauses) {
        // Ordinary writer restrictions are checked at commit. A reviewed
        // writer must also have a valid static binding.
        let has = |test: fn(u32) -> bool| clause.alternatives.iter().any(|a| test(a.kind));
        if !has(|kind| kind == atom_kind::REVIEWED_HANDLER)
            || has(|kind| !matches!(kind, atom_kind::HANDLER | atom_kind::REVIEWED_HANDLER))
        {
            continue;
        }
        let writers: PlanKeys<_> = clause
            .alternatives
            .iter()
            .filter_map(|atom| writer_id(predecessor, atom))
            .collect();
        if let Some(admitted) = &mut admitted {
            admitted.retain(|id| writers.contains(id));
        } else {
            admitted = Some(writers);
        }
    }
    admitted
}

impl<'a> Facts<'a> {
    pub fn new(plan: &'a ExecutablePlan, predecessor: bool) -> Self {
        Self {
            policies: plan
                .policies
                .iter()
                .map(|(&id, policy)| {
                    let facts = PolicyFacts {
                        action: policy.condition(atom_kind::UI_ACTION),
                        adds_integrity: policy.condition(atom_kind::ADD_INTEGRITY).is_some(),
                        write_conditions: policy.has_write_conditions(),
                        session_local: policy.session_local(),
                        reviewed: reviewed_writers(policy, predecessor),
                    };
                    (id, facts)
                })
                .collect(),
            queries: plan
                .queries
                .keys()
                .map(|&id| (id, QueryFacts::default()))
                .collect(),
            handlers: plan
                .handlers
                .keys()
                .map(|&id| (id, HandlerFacts::default()))
                .collect(),
            actions: OnceCell::new(),
        }
    }
}

impl<'a> Schema<'a> {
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
        once(&self.facts.queries[&id].presence, || {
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
        let query = self.query(id)?;
        once(&self.facts.queries[&id].session, || {
            self.session_query(query)
        })
        .copied()
    }

    /// Finds the policies that require a gesture for the fields that a handler
    /// writes.
    pub fn gestures(&self, id: HandlerId) -> Check<&[PolicyId]> {
        let Some(facts) = self.facts.handlers.get(&id) else {
            return Ok(&[]);
        };
        let gestures = once(&facts.gestures, || {
            // Each writable parameter compares its row type with every relation.
            let parameters = self.handler(id)?.effects.writes_through_parameters.len();
            self.charge_scan(parameters.saturating_mul(self.plan.relations.len()))?;
            let mut policies: PlanKeys<_> = self.plan.write_ceilings(id).collect();
            policies.retain(|policy| {
                self.policy(*policy)
                    .is_ok_and(|facts| facts.action.is_some_and(|atom| atom.binds(id)))
            });
            Ok(policies.into_iter().collect())
        })?;
        Ok(gestures)
    }

    /// Checks the handler and gesture together for each writer alternative and
    /// for the fields that the handler writes.
    pub fn admits_action(&self, handler: HandlerId, contract: UiContract) -> Check<bool> {
        self.charge(contract_work(&contract))?;
        let actions = once(&self.facts.actions, || {
            let mut actions: Vec<_> = self.plan.writer_actions().collect();
            for &id in self.plan.handlers.keys() {
                for &policy in self.gestures(id)? {
                    if let Some(contract) = self
                        .policy(policy)?
                        .action
                        .and_then(PolicyAtom::ui_contract)
                    {
                        self.charge(contract_work(&contract))?;
                        actions.push((id, contract));
                    }
                }
            }
            Ok(actions.into_iter().collect())
        })?;
        Ok(actions.contains(&(handler, contract)))
    }

    /// Collects the session reads that each event of a handler has to declare.
    pub fn session_reads(&self, id: HandlerId) -> Check<&SessionReads> {
        let handler = self.handler(id)?;
        once(&self.facts.handlers[&id].session, || {
            let function = self.function(handler.function)?;
            let reads = &function.effects.reads;
            let mut room = false;
            for &query in &handler.effects.reads.queries {
                room |= self.reads_room(query)?;
            }
            let session = |id: RelationId| self.plan.relations[&id].scope == Scope::PerSession;
            self.charge(reads.fields.len())?;
            let mut fields: Vec<_> = reads
                .fields
                .iter()
                .filter(|field| session(field.relation))
                .cloned()
                .collect();
            // A captured writable singleton is a field even when the handler
            // accesses it through a parameter instead of a row instruction.
            for (&parameter, slots) in &reads.through_parameters {
                if let RefKind::Writable { row_type, field } = self.reference(
                    effects::parameter_type(&function.body.parameters, parameter)?,
                )? && slots.contains(field)
                {
                    let relations = self.relations_for(*row_type)?.iter().copied();
                    fields.extend(
                        relations
                            .filter(|id| session(*id))
                            .map(|relation| FieldUse {
                                relation,
                                field: *field,
                            }),
                    );
                }
            }
            Ok(SessionReads {
                fields: fields.into_iter().collect(),
                room,
            })
        })
    }

    /// Runs the check of a handler that a session-local event can call, unless
    /// it passed for an earlier event.
    pub fn session_local(&self, id: HandlerId) -> Check {
        self.handler(id)?;
        let passed = &self.facts.handlers[&id].local;
        if !passed.get() {
            self.local_handler(id)?;
            passed.set(true);
        }
        Ok(())
    }
}

/// Counts the units for reading a contract.
fn contract_work(contract: &UiContract) -> usize {
    let words = contract.required_event_integrity.iter();
    1 + scan_work(contract.action.len() + contract.trusted_pattern.len())
        + words.map(|word| 1 + scan_work(word.len())).sum::<usize>()
}
