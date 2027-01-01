//! Evaluation of verified plans over one authenticated snapshot.

use std::collections::BTreeMap;

#[cfg(not(target_arch = "wasm32"))]
use crate::runtime::RepeatedCalls;
use crate::runtime::{ExecutionOrigin, Limit, Run, RunFault, SnapshotReader, Staged, execute};
use crate::{
    Datum, Refusal, RowKey, Value, VerifiedPlan, World,
    cfc::{self, Session},
};
use commonfabric_core_ir::{identity::SpaceIdentity, plan::*};
use commonfabric_core_kernel::{
    Clearance, FactoredLabel, IntegrityAtom, Label, LabelDictionary, Observed, TimedLabel,
};

#[cfg(not(target_arch = "wasm32"))]
pub mod composition;
mod derivations;
#[cfg(not(target_arch = "wasm32"))]
pub mod derived;
#[cfg(not(target_arch = "wasm32"))]
pub mod member;
pub use derivations::{DerivationCounters, ResultCounts};
#[cfg(any(feature = "server", not(target_arch = "wasm32")))]
pub mod indexed;
#[cfg(any(feature = "server", not(target_arch = "wasm32")))]
pub mod invalidation;
pub(crate) mod library;
pub(crate) mod order;
mod query;
#[cfg(not(target_arch = "wasm32"))]
pub use query::postings;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use query::{LookupCache, Slices};
pub(crate) mod types;
pub use types::{event as event_fields, with_presence};

pub use query::{OutputRow, QueryOutput};

// Input validation has a per-argument bound, independent of execution fuel.
// Even a zero-fuel run must deliver the machine's labeled exhaustion fault.
fn require_available(input: &Datum, labels: &mut LabelDictionary) -> Result<(), Refusal> {
    let mut remaining = types::MAX_INPUT_NODES as u64;
    if crate::availability::nested(input, labels, &mut remaining, 0)
        .map_err(crate::availability::TraversalError::refusal)?
        .is_some()
    {
        return Err(Refusal::Refused);
    }
    Ok(())
}

/// Work measured by the caller of the recomputing evaluator.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct EvalCounters {
    pub rows_scanned: u64,
    /// Rows examined to build or refresh secondary indexes.
    #[cfg(not(target_arch = "wasm32"))]
    pub index_rows: u64,
    pub rows_returned: u64,
    pub lookups: u64,
    pub function_steps: u64,
    pub query_evaluations: u64,
    pub fuel_used: u64,
    /// The bound a refused evaluation reached, where the evaluator knows it.
    /// It depends on everything the evaluation read.
    pub limit: Option<(Limit, u64)>,
    pub(crate) observations: Option<crate::runtime::Observations>,
    /// An unguarded wish that prevented the query from producing a result.
    pub refused_wish: Option<InputId>,
    /// Every input that stopped the query is pending, is syncing, or is a
    /// wish without a match.
    pub(crate) waiting: bool,
    /// The query stopped because the viewer could not observe a label or value.
    pub clearance_denied: bool,
    pub(crate) unavailable: Option<crate::availability::Unavailable>,
    pub(crate) query_fault_label: Option<TimedLabel>,
    /// The query stopped at a bound, whether or not `limit` names it.
    pub(crate) limited: bool,
}

impl EvalCounters {
    /// Separates the failure of a list from every other end of its query, so
    /// that a page can show the reason in the place of the list (VIEW-79).
    /// `result` is what the last query of these counters returned.
    ///
    /// A wish whose offer is unavailable fails a list as another failed value
    /// does. A wish that is not there yet, or that nothing answers, ends the page.
    ///
    /// Every reader must be allowed to know what the failure depends on.
    /// Otherwise the page ends, as it does for a list that is withheld: a page
    /// with a gap in one case and no page in the other would tell the reader
    /// something about a value that the reader may not see.
    pub fn listed<T>(
        &mut self,
        result: Result<T, Refusal>,
        readers: [&Clearance; 2],
        labels: &mut LabelDictionary,
    ) -> Result<crate::availability::Outcome<T>, Refusal> {
        let refused_wish = self.refused_wish.is_some();
        if matches!(result, Err(Refusal::Refused))
            && !self.clearance_denied
            && let Some(outcome) = self.unavailable.take_if(|outcome| {
                use crate::availability::Reason;
                let failed = matches!(outcome.reason, Reason::Error { .. });
                (failed || !refused_wish && outcome.reason != Reason::Refused)
                    && readers
                        .iter()
                        .all(|reader| labels.can_access_id(reader, &outcome.label) == Ok(true))
            })
        {
            return Ok(Err(outcome));
        }
        result.map(Ok)
    }

    /// Gives a delivered list, or fails as the query of the list did.
    pub(crate) fn delivered<'a>(
        &mut self,
        list: &'a crate::availability::Outcome<QueryOutput>,
    ) -> Result<&'a QueryOutput, Refusal> {
        self.clearance_denied = false;
        self.refused_wish = None;
        self.unavailable = list.as_ref().err().cloned();
        list.as_ref().map_err(|_| Refusal::Refused)
    }

    /// Takes the failed value that left a view without a result.
    pub fn take_failure(&mut self) -> Option<Datum> {
        let outcome = self.unavailable.take()?;
        matches!(outcome.reason, crate::availability::Reason::Error { .. })
            .then(|| Datum::new(Value::Reason(UnavailableReason::Error), outcome.label))
    }

    /// Why the query of an expression has no result, if a value that it needs
    /// failed (VIEW-79) or is withheld from the reader (VIEW-83).
    pub(crate) fn lacking(&self) -> Option<UnavailableReason> {
        use crate::availability::Reason;
        match self.unavailable.as_ref()?.reason {
            Reason::Error { .. } => Some(UnavailableReason::Error),
            Reason::Refused if !self.clearance_denied && self.refused_wish.is_none() => {
                Some(UnavailableReason::Refused)
            }
            _ => None,
        }
    }

    /// Takes the failed value, or the bound that was reached, that left a view
    /// without a result, with the label of everything its query observed until
    /// then. Whatever else ended the query is a refusal, and none of these.
    pub fn take_failure_or_bound(&mut self) -> Option<Datum> {
        let label = self.query_fault_label.take();
        self.take_failure().or_else(|| {
            let label = label.filter(|_| self.limited)?;
            Some(Datum::new(Value::Reason(UnavailableReason::Error), label))
        })
    }
}

/// One row's version and the label of the writes that advanced it.
pub struct RowVersion {
    pub version: i64,
    pub label: TimedLabel,
}

/// An optimistic precondition on the version of a row.
pub struct VersionGuard {
    pub row: RowKey,
    pub expected: i64,
}

/// Authenticated reads of bindings that belong to other plan instances.
pub trait QueryBindings {
    /// Resolves one input's parameters against the current snapshot.
    fn input(
        &self,
        input: InputId,
        parameters: &PlanTable<ParameterId, Datum>,
    ) -> Result<QueryOutput, Refusal>;

    /// Resolves a point reference within a field-owned collection.
    fn collection_point(&self, field: &FieldUse, reference: &Datum)
    -> Result<QueryOutput, Refusal>;

    /// Resolves sub-pattern and member projections for the supplied input rows.
    fn project(&self, operator: &Operator, rows: &[OutputRow]) -> Result<QueryOutput, Refusal>;
}

/// Transactional audit sink for skipped row observations.
pub type Audit<'a> = dyn Fn(&RowKey) -> Result<(), Refusal> + 'a;

/// Shares allocation ordinals across handlers in one atomic ingress.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
pub struct EventAllocations(pub(crate) std::cell::Cell<(PlanTable<SiteId, u64>, u64)>);

pub use commonfabric_core_ir::plan::EventOrigin;

/// Snapshot inputs resolved by the authenticated execution host.
pub struct Evaluator<'a> {
    /// A firing inherits the entire trigger even if the verb ignores its argument.
    pub trigger: Option<&'a TimedLabel>,
    /// Receives the label of what a rule's handler used.
    #[cfg(not(target_arch = "wasm32"))]
    pub used: Option<&'a crate::firing::Used>,
    /// A host that runs a session's own event states so. The default attests
    /// no authorship.
    pub origin: EventOrigin,
    /// A binding of a view sent the event, so controls filled in its texts. A
    /// host that runs a call by the verb's export, or does not know, leaves
    /// this unset.
    pub from_view: bool,
    /// The authenticated delegate named in an `AuthoredFor` claim.
    pub delegate: Option<&'a str>,
    pub(crate) plan: &'a VerifiedPlan<'a>,
    pub world: &'a World,
    pub session: &'a Session,
    pub identity: &'a SpaceIdentity,
    #[cfg(not(target_arch = "wasm32"))]
    pub allocations: Option<&'a EventAllocations>,
    /// Authenticated CLIENT-53 inputs for this event only.
    pub session_inputs: Option<&'a PlanTable<(RowKey, FieldId), Datum>>,
    /// Only the originating browser applies the session part of a committed event.
    pub(crate) committed_session: bool,
    /// Optional measurements for trusted execution and replay.
    pub derivations: Option<&'a DerivationCounters>,
    pub audit: Option<&'a Audit<'a>>,
    #[cfg(any(feature = "server", not(target_arch = "wasm32")))]
    pub reader: Option<&'a dyn SnapshotReader>,
    pub seek: Option<&'a crate::runtime::Seek<'a>>,
    /// Supplies the edits of a shared text that the host left out of the world.
    pub text_edits: Option<&'a crate::runtime::collaborative::ReadEdits<'a>>,
    pub query_bindings: Option<&'a dyn QueryBindings>,
    pub bindings: &'a PlanTable<InputId, Vec<OutputRow>>,
    pub policies: Option<&'a PlanTable<PolicyId, TimedLabel>>,
    pub writer_authority: &'a PlanTable<RelationId, TimedLabel>,
    #[cfg(not(target_arch = "wasm32"))]
    pub postings: Option<&'a postings::Postings<'a>>,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) slice_view: Option<QueryId>,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) mounted: Option<indexed::Mount<'a>>,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) provider_indexes: Option<member::Lookup<'a>>,
    /// A scoped world excludes global reads even if no index qualifies.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) instance_scoped: bool,
    #[cfg(not(target_arch = "wasm32"))]
    pub prepared_search: Option<&'a postings::Prepared>,
    /// The calls that the paint has computed so far. Evaluators of the same
    /// paint share them.
    #[cfg(not(target_arch = "wasm32"))]
    pub repeated_calls: Option<&'a RepeatedCalls>,
    pub(crate) delivered: Option<(&'a crate::client::views::Delivered, &'a [Datum])>,
    pub(crate) empty_rooms: Option<&'a PlanTable<QueryId, PlanKeys<FieldUse>>>,
    pub(crate) depth: usize,
    /// Set where a view is read. A failed expression of the view then gives a
    /// reason in its place (VIEW-79). For a handler, an effect or a rule the
    /// whole query fails.
    pub(crate) isolated: bool,
    /// A finished call whose result the reader may not read reads as pending.
    pub(crate) unread_as_pending: bool,
    /// Set once an expression of the query needed such a result.
    pub(crate) needed_unread: Option<&'a std::cell::Cell<bool>>,
    /// Set where the world lacks relations that the plan reads. An expression
    /// that needs one of them fails by itself, and none can ask whether it is
    /// there.
    pub(crate) partial: bool,
}

impl<'a> Evaluator<'a> {
    /// Borrow the posting snapshot only while evaluating the mounted views.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn with_postings<'b>(&'b self, postings: &'b postings::Postings<'b>) -> Evaluator<'b> {
        Evaluator {
            postings: Some(postings),
            ..*self
        }
    }

    /// Uses the results of equal calls that the same paint has computed.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn with_repeated_calls<'b>(&'b self, calls: &'b RepeatedCalls) -> Evaluator<'b> {
        Evaluator {
            repeated_calls: Some(calls),
            ..*self
        }
    }

    /// Returns the optional host read capability. Browser execution has
    /// only the rows and views supplied by delivery.
    pub(crate) fn snapshot_reader(&self) -> Option<&'a dyn SnapshotReader> {
        #[cfg(any(feature = "server", not(target_arch = "wasm32")))]
        {
            self.reader
        }
        #[cfg(all(not(feature = "server"), target_arch = "wasm32"))]
        {
            None
        }
    }

    /// Starts an evaluator from a verifier-issued handle.
    pub fn new(
        plan: &'a VerifiedPlan<'a>,
        world: &'a World,
        session: &'a Session,
        identity: &'a SpaceIdentity,
        bindings: &'a PlanTable<InputId, Vec<OutputRow>>,
        writer_authority: &'a PlanTable<RelationId, TimedLabel>,
    ) -> Self {
        Self {
            plan,
            trigger: None,
            #[cfg(not(target_arch = "wasm32"))]
            used: None,
            origin: EventOrigin::default(),
            from_view: false,
            delegate: None,
            world,
            session,
            identity,
            bindings,
            policies: Some(&world.policies),
            #[cfg(not(target_arch = "wasm32"))]
            allocations: None,
            session_inputs: None,
            committed_session: false,
            writer_authority,
            #[cfg(any(feature = "server", not(target_arch = "wasm32")))]
            reader: None,
            derivations: None,
            audit: None,
            seek: None,
            text_edits: None,
            query_bindings: None,
            #[cfg(not(target_arch = "wasm32"))]
            postings: None,
            #[cfg(not(target_arch = "wasm32"))]
            slice_view: None,
            #[cfg(not(target_arch = "wasm32"))]
            mounted: None,
            #[cfg(not(target_arch = "wasm32"))]
            provider_indexes: None,
            #[cfg(not(target_arch = "wasm32"))]
            instance_scoped: false,
            #[cfg(not(target_arch = "wasm32"))]
            prepared_search: None,
            #[cfg(not(target_arch = "wasm32"))]
            repeated_calls: None,
            delivered: None,
            empty_rooms: None,
            depth: 0,
            isolated: false,
            unread_as_pending: false,
            needed_unread: None,
            partial: false,
        }
    }

    /// Resolves the key before any row, tombstone, or ordering observation.
    pub(crate) fn in_scope(&self, key: &RowKey) -> bool {
        match self.plan.relations.get(&key.relation).map(|def| &def.scope) {
            Some(Scope::PerSpace) => true,
            Some(_) => self
                .world
                .partitions
                .get(key)
                .is_some_and(|owner| owner == self.session.partition()),
            None => false,
        }
    }

    /// Requires a live row and readable existence for every nested row argument.
    pub fn may_name(&self, value: &Datum, labels: &mut LabelDictionary) -> bool {
        match &*value.value {
            Value::Reference(
                crate::Reference::Row(key) | crate::Reference::Field { row: key, .. },
            ) => {
                self.in_scope(key)
                    && self.world.rows.get(key).is_some_and(|row| {
                        labels.can_access_id(self.session.clearance(), &row.existence) == Ok(true)
                    })
            }
            _ => value.children().all(|value| self.may_name(value, labels)),
        }
    }

    /// Returns the verified executable used for this snapshot.
    pub fn plan(&self) -> &'a VerifiedPlan<'a> {
        self.plan
    }

    pub(crate) fn delivered_slot(
        &self,
        query: QueryId,
        slot: u32,
        arguments: &[Datum],
    ) -> Result<Option<&crate::availability::Outcome<QueryOutput>>, Refusal> {
        let Some((outputs, params)) = self.delivered else {
            return Ok(None);
        };
        let guarded = self.empty_rooms.and_then(|rooms| rooms.get(&query));
        // A prediction may have opened a room since the confirmed frame.
        // Check the actual paint world, including pending and local edits.
        if let Some(fields) = guarded
            && fields.iter().any(|field| {
                // A cleared default may still be present in the server baseline.
                self.plan.relations[&field.relation].fields[&field.field]
                    .default
                    .is_some()
                    || self.world.own_presence(field).is_some()
                    || self
                        .world
                        .presence
                        .get(field)
                        .is_some_and(|rows| !rows.is_empty())
            })
        {
            return Err(Refusal::Missing);
        }
        let caller = self
            .plan
            .queries
            .get(&query)
            .ok_or(Refusal::Missing)?
            .parameters
            .iter()
            .filter(|p| p.source == ParameterSource::Caller)
            .count();
        if arguments.len() != caller || (caller != 0 && arguments != params) {
            return Ok(None);
        }
        Ok(outputs.get(&(query, slot)))
    }

    /// Computes one query, using caller arguments in the declared signature order.
    pub fn query(
        &self,
        query: QueryId,
        arguments: &[Datum],
        labels: &mut LabelDictionary,
        budget: u64,
        counters: &mut EvalCounters,
    ) -> Result<QueryOutput, Refusal> {
        if let Some(output) = self.delivered_slot(query, 0, arguments)? {
            return counters.delivered(output).cloned();
        }
        self.query_with_branch(
            query,
            arguments,
            labels.observed_public(),
            labels,
            budget,
            counters,
        )
    }

    /// Reads the query of a view, where each expression fails by itself.
    pub fn as_view(&self) -> Self {
        Self {
            isolated: true,
            ..*self
        }
    }

    /// Evaluates a view with its authorized unavailable outcome.
    pub fn available_query(
        &self,
        query: QueryId,
        args: &[Datum],
        labels: &mut LabelDictionary,
        budget: u64,
        counters: &mut EvalCounters,
    ) -> crate::availability::Outcome<QueryOutput> {
        use crate::availability::{Reason, Unavailable};
        self.as_view()
            .query(query, args, labels, budget, counters)
            .map_err(|error| {
                counters
                    .unavailable
                    .clone()
                    .unwrap_or_else(|| Unavailable {
                        label: counters
                            .query_fault_label
                            .clone()
                            .unwrap_or_else(|| labels.public()),
                        reason: match error {
                            Refusal::Refused => Reason::Refused,
                            Refusal::Missing => Reason::Syncing,
                            Refusal::InvalidInput | Refusal::Limit => Reason::Error {
                                kind: format!("{error:?}"),
                                message: "Query evaluation failed".into(),
                            },
                        },
                    })
                    .deliver(self.session.clearance(), labels)
            })
    }

    /// Starts recomputation in the calling function's control context.
    pub(crate) fn query_with_branch(
        &self,
        query: QueryId,
        arguments: &[Datum],
        branch: Observed,
        labels: &mut LabelDictionary,
        budget: u64,
        counters: &mut EvalCounters,
    ) -> Result<QueryOutput, Refusal> {
        query::recompute(self, query, arguments, branch, labels, budget, counters)
    }

    pub(crate) fn view_label(
        &self,
        expr: &LabelExpr,
        query: QueryId,
        args: &[Datum],
        labels: &mut LabelDictionary,
    ) -> Result<TimedLabel, Refusal> {
        self.expression_label(expr, Some(query), args, labels)
    }

    fn expression_label(
        &self,
        expr: &LabelExpr,
        query: Option<QueryId>,
        args: &[Datum],
        labels: &mut LabelDictionary,
    ) -> Result<TimedLabel, Refusal> {
        match expr {
            LabelExpr::Dynamic => Ok(labels.public()),
            LabelExpr::Declared { policy } => self
                .policies
                .and_then(|labels| labels.get(policy))
                .cloned()
                .ok_or(Refusal::Refused),
            LabelExpr::Field { field } => self
                .world
                .field_labels
                .get(&(field.relation, field.field))
                .cloned()
                .ok_or(Refusal::Refused),
            LabelExpr::Existence { relation } => self
                .world
                .existence
                .get(relation)
                .cloned()
                .ok_or(Refusal::Refused),
            LabelExpr::Context { value } => match value {
                ContextValue::Principal | ContextValue::SessionKey => {
                    Ok(self.session.principal_label())
                }
                ContextValue::Time => Ok(labels.public()),
                _ => self
                    .world
                    .context
                    .get(value)
                    .map(|value| value.label.clone())
                    .ok_or(Refusal::Refused),
            },
            LabelExpr::Param { parameter } => {
                let query = query.ok_or(Refusal::Refused)?;
                let definition = self.plan().queries.get(&query).ok_or(Refusal::Refused)?;
                let mut caller = args.iter();
                for param in &definition.parameters {
                    let value = self.parameter_value(query, param, &mut caller, labels)?;
                    if param.id == *parameter {
                        return value.map(|value| value.label).ok_or(Refusal::Refused);
                    }
                }
                Err(Refusal::Refused)
            }
            LabelExpr::Join { terms } => {
                let mut result = None;
                for term in terms {
                    let operand = self.expression_label(term, query, args, labels)?;
                    result = Some(match result {
                        Some(previous) => cfc::join(labels, &previous, &operand)?,
                        None => operand,
                    });
                }
                Ok(result.unwrap_or_else(|| labels.public()))
            }
        }
    }

    /// Checks preconditions against versions resolved at the evaluator's snapshot.
    pub fn check_versions(
        &self,
        guards: &[VersionGuard],
        versions: &BTreeMap<RowKey, RowVersion>,
        labels: &mut LabelDictionary,
    ) -> Result<(), Refusal> {
        for guard in guards {
            if !self.in_scope(&guard.row) {
                return Err(Refusal::Refused);
            }
            let seen = versions.get(&guard.row).ok_or(Refusal::Refused)?;
            if !labels
                .can_access_id(self.session.clearance(), &seen.label)
                .map_err(|_| Refusal::Refused)?
                || seen.version != guard.expected
            {
                return Err(Refusal::Refused);
            }
        }
        Ok(())
    }

    /// Runs an event and returns its admitted overlay to the transaction owner.
    pub fn handler(
        &self,
        handler: HandlerId,
        args: Vec<Datum>,
        ingress: u64,
        labels: &mut LabelDictionary,
        budget: u64,
    ) -> Result<Vec<Staged>, Refusal> {
        Ok(self
            .run_handler(handler, args, ingress, labels, budget)?
            .changes)
    }

    /// Executes a verified handler, retaining the observations for prediction.
    pub fn run_handler(
        &self,
        handler: HandlerId,
        args: Vec<Datum>,
        ingress: u64,
        labels: &mut LabelDictionary,
        budget: u64,
    ) -> Result<Run, Refusal> {
        let reads = &mut Default::default();
        let run = self.predict_handler(handler, args, ingress, labels, budget, reads)?;
        if run.result.is_err() {
            return Err(Refusal::Refused);
        }
        Ok(run)
    }

    /// Trusted replay only. The result includes labeled faults, work and staged
    /// writes before admission. Use run_handler for a committing transaction.
    pub fn trace_handler(
        &self,
        handler: HandlerId,
        args: Vec<Datum>,
        ingress: u64,
        labels: &mut LabelDictionary,
        budget: u64,
    ) -> Result<Run, Refusal> {
        self.execute_handler(handler, args, ingress, labels, budget)
            .map(|(run, _)| run)
    }

    fn execute_handler(
        &self,
        handler: HandlerId,
        args: Vec<Datum>,
        ingress: u64,
        labels: &mut LabelDictionary,
        budget: u64,
    ) -> Result<(Run, Option<FunctionId>), Refusal> {
        let definition = self.plan().handlers.get(&handler).ok_or(Refusal::Missing)?;
        for input in args
            .iter()
            .chain(definition.state.values().filter_map(|id| {
                let (key, field) = self.world.inputs.get(id)?;
                let value = self.world.rows.get(key)?.fields.get(field)?;
                // A handler can replace a pattern that is not resolved. It is
                // refused where it reads the field.
                let named = matches!(
                    self.plan().types[self.plan().inputs[id].ty.0 as usize],
                    TypeDef::Reference {
                        kind: RefKind::Writable { .. }
                    }
                );
                let column = FieldUse {
                    relation: key.relation,
                    field: *field,
                };
                let replaceable = named && crate::client::unresolved(self.plan(), &column, value);
                (!replaceable).then_some(value)
            }))
        {
            require_available(input, labels)?;
        }
        if definition
            .state
            .keys()
            .any(|param| self.world.reasons.contains_key(param))
        {
            return Err(Refusal::Refused);
        }
        if let Some(policy) = definition
            .exported_verb
            .and_then(|verb| self.plan().interface.verbs.get(&verb))
            .and_then(|verb| verb.caller_requirements)
        {
            let label = self
                .policies
                .and_then(|labels| labels.get(&policy))
                .ok_or_else(|| cfc::Cause::Policy.refused())?;
            if !labels
                .can_access_id(self.session.clearance(), label)
                .map_err(|_| Refusal::Refused)?
            {
                return Err(cfc::Cause::Policy.refused());
            }
        }
        // Every way to call a handler ends here.
        let mut args = args;
        if let Some(event) = args.first_mut() {
            types::event(self.plan(), definition.argument_row_type, event, labels)?;
        }
        self.check_arguments(definition.function, &args)?;
        if let Some(event) = args.first_mut() {
            self.mark_entered(handler, event, labels)?;
        }
        // Every dispatch path observes the event floor on the unchanged field.
        if let Some(floors) = self.plan().interface.event_floors.get(&handler) {
            let event = args.first_mut().ok_or(Refusal::InvalidInput)?;
            let Value::Record(fields) = std::rc::Rc::make_mut(&mut event.value) else {
                return Err(Refusal::InvalidInput);
            };
            for (field, policy) in floors {
                let value = fields.get_mut(&field.0).ok_or(Refusal::InvalidInput)?;
                let floor = self.world.policies.get(policy).ok_or(Refusal::Refused)?;
                value.label = labels
                    .declare(&value.label, floor)
                    .map_err(|_| Refusal::Refused)?;
            }
        }
        let mut world = self.world.clone();
        if let Some(inputs) = self.session_inputs {
            for ((key, field), value) in inputs {
                if !self.in_scope(key)
                    || self.plan.relations[&key.relation].scope != Scope::PerSession
                {
                    return Err(Refusal::InvalidInput);
                }
                require_available(value, labels)?;
                world
                    .rows
                    .get_mut(key)
                    .ok_or(Refusal::Missing)?
                    .fields
                    .insert(*field, value.clone());
            }
        }
        self.session.context(&mut world, labels);
        self.bind_viewer(&mut world, labels);
        let run = execute(
            self,
            &world,
            definition.function,
            args,
            ExecutionOrigin::Event(ingress, handler),
            labels,
            budget,
        )?;
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(used) = self.used {
            used.record(&run.0, labels);
        }
        Ok(run)
    }

    /// Marks each text of the event that a person entered into a control. A text
    /// keeps the mark wherever code passes it on, and a computed one has none.
    fn mark_entered(
        &self,
        handler: HandlerId,
        event: &mut Datum,
        labels: &mut LabelDictionary,
    ) -> Result<(), Refusal> {
        if self.origin != EventOrigin::Session || !self.from_view {
            return Ok(());
        }
        let Value::Record(values) = &*event.value else {
            return Ok(());
        };
        let mut marked = Vec::new();
        for (&id, value) in values {
            // The host labels the event and its arguments with the sender.
            if !matches!(*value.value, Value::Text(_))
                || value.label != event.label
                || !self.plan.person_input(handler, FieldId(id))
            {
                continue;
            }
            let label = labels.resolve(&value.label).map_err(|_| Refusal::Refused)?;
            let [
                author @ IntegrityAtom::AuthoredBy {
                    sender,
                    message_id: None,
                },
            ] = label.integrity()
            else {
                continue;
            };
            if !sender.starts_with("did:") || !self.session.is_reader(&Text::from(sender.as_str()))
            {
                continue;
            }
            let label = FactoredLabel::new(
                Label {
                    confidentiality: label.confidentiality().to_vec(),
                    integrity: vec![author.clone(), crate::runtime::direct_event(sender.clone())],
                },
                label.exchange_units().to_vec(),
            )
            .and_then(|label| labels.intern(label))
            .map_err(|_| Refusal::Refused)?;
            marked.push((id, Datum::new((*value.value).clone(), label)));
        }
        if !marked.is_empty() {
            let mut values = values.clone();
            values.extend(marked);
            event.replace_data(&Datum::new(Value::Record(values), event.label.clone()));
        }
        Ok(())
    }

    /// Runs a handler for a caller that acts on some failures. A run that lacks
    /// support, reached a limit, or ended with a `throw` or a refused library
    /// call returns without its writes if the session may know why it ended.
    /// `reads` gets what a refused run read.
    pub(crate) fn predict_handler(
        &self,
        handler: HandlerId,
        args: Vec<Datum>,
        ingress: u64,
        labels: &mut LabelDictionary,
        budget: u64,
        reads: &mut crate::runtime::Observations,
    ) -> Result<Run, Refusal> {
        let (mut run, shared) = self.execute_handler(handler, args, ingress, labels, budget)?;
        if let Err(fault) = &run.result
            && match fault.fault {
                RunFault::MissingRow => {
                    run.observations.missing_list
                        || run.observations.rows.iter().any(|key| {
                            !self.world.rows.contains_key(key)
                                && !run.observations.allocations.contains_key(&key.id)
                        })
                }
                RunFault::FailedAssertion(_) => true,
                _ => run.bound.is_some(),
            }
            && [&fault.label, &run.fuel_label]
                .iter()
                .all(|label| labels.can_access_id(self.session.clearance(), label) == Ok(true))
        {
            run.observations.allocations.clear();
            return Ok(run);
        }
        if let Err(refusal) = self.admit(&run, shared, labels) {
            reads.extend_reads(run.observations);
            return Err(refusal);
        }
        Ok(run)
    }

    /// Whether the session may know the result of a run and make its writes.
    fn admit(
        &self,
        run: &Run,
        shared: Option<FunctionId>,
        labels: &mut LabelDictionary,
    ) -> Result<(), Refusal> {
        if let Some(source) = shared {
            self.record_reuse(source);
            let result = run.result.as_ref().map_err(|_| Refusal::Refused)?;
            if !crate::cfc::readable(result, self.session.clearance(), labels)
                .map_err(|_| Refusal::Refused)?
            {
                return Err(Refusal::Refused);
            }
        } else {
            crate::cfc::event_admitted(run, self.session.clearance(), labels)?;
        }
        for entry in &run.changes {
            use crate::runtime::Destination;
            let relation = match entry.destination {
                Destination::Field(relation, _) | Destination::Membership(relation) => relation,
                _ => continue,
            };
            crate::cfc::check_roles(
                self.plan(),
                relation,
                self.policies,
                self.writer_authority.get(&relation),
                self.session.clearance(),
                labels,
            )?;
        }
        Ok(())
    }

    /// Runs a verified pure function against this snapshot.
    pub fn function(
        &self,
        function: FunctionId,
        args: Vec<Datum>,
        labels: &mut LabelDictionary,
        budget: u64,
    ) -> Result<Run, Refusal> {
        for input in &args {
            require_available(input, labels)?;
        }
        self.function_in(function, args, &[], ExecutionOrigin::Pure, labels, budget)
            .map(|(run, _)| run)
    }

    /// Computes what a mounted row gives to an event or a child. A failed field
    /// of the row matters only where the function reads it, and then the result
    /// is unavailable.
    pub(crate) fn capture_function(
        &self,
        function: FunctionId,
        args: Vec<Datum>,
        labels: &mut LabelDictionary,
        budget: u64,
    ) -> Result<Run, Refusal> {
        self.as_view()
            .function_in(function, args, &[], ExecutionOrigin::Pure, labels, budget)
            .map(|(run, _)| run)
    }

    /// Accepts path projections from verified guards, including unavailable values.
    pub(crate) fn function_in(
        &self,
        function: FunctionId,
        args: Vec<Datum>,
        guarded: &[usize],
        origin: ExecutionOrigin,
        labels: &mut LabelDictionary,
        budget: u64,
    ) -> Result<(Run, Option<FunctionId>), Refusal> {
        let definition = self
            .plan()
            .functions
            .get(function.0 as usize)
            .ok_or(Refusal::Missing)?;
        if definition.kind != FunctionKind::Pure {
            return Err(Refusal::Refused);
        }
        let contextual;
        let world = if definition.effects.context.is_empty() {
            self.world
        } else {
            let mut world = self.world.clone();
            self.session.context(&mut world, labels);
            contextual = world;
            &contextual
        };
        self.check_arguments_except(function, &args, guarded)?;
        execute(self, world, function, args, origin, labels, budget)
    }

    pub(crate) fn check_arguments(
        &self,
        function: FunctionId,
        args: &[Datum],
    ) -> Result<(), Refusal> {
        self.check_arguments_except(function, args, &[])
    }

    fn check_arguments_except(
        &self,
        function: FunctionId,
        args: &[Datum],
        guarded: &[usize],
    ) -> Result<(), Refusal> {
        let function = self
            .plan()
            .functions
            .get(function.0 as usize)
            .ok_or(Refusal::Missing)?;
        if function.body.parameters.len() != args.len() {
            return Err(Refusal::InvalidInput);
        }
        function
            .body
            .parameters
            .iter()
            .zip(args)
            .enumerate()
            .filter_map(|(index, pair)| guarded.binary_search(&index).is_err().then_some(pair))
            .try_for_each(|(ty, value)| {
                types::check_bound(self.plan(), *ty, value, Some(self.world), self.isolated)
            })
    }

    fn bind_viewer(&self, world: &mut World, labels: &LabelDictionary) {
        for (id, query) in &self.plan().queries {
            for param in &query.parameters {
                if let Some(value) = self.session.parameter(&param.source, labels) {
                    world.query_parameters.insert((*id, param.id), value);
                }
            }
        }
    }

    /// The row `key` of this tab, if everybody may know that it exists.
    pub(crate) fn public_session_row(
        &self,
        key: &RowKey,
        labels: &mut LabelDictionary,
    ) -> Option<&crate::Row> {
        let relation = &self.plan.relations[&key.relation];
        if relation.scope != Scope::PerSession || relation.presence() || !self.in_scope(key) {
            return None;
        }
        let row = self.world.rows.get(key)?;
        let membership = cfc::row_membership(self.world, key, labels).ok()?;
        (labels.is_public(&row.existence) && labels.is_public(&membership)).then_some(row)
    }

    /// Captures a declared session input independently of a failed prediction.
    /// The wire carries no labels, so only public values qualify on this path.
    /// The integrity of a value may be lost, because the server takes each value
    /// as the sender's own (CLIENT-53).
    pub(crate) fn public_session_input(
        &self,
        key: &RowKey,
        field: FieldId,
        labels: &mut LabelDictionary,
    ) -> Option<Datum> {
        let row = self.public_session_row(key, labels)?;
        let relation = &self.plan.relations[&key.relation];
        let value = cfc::project_field(
            self.world,
            (key.relation, field),
            &relation.fields[&field].ty,
            row.fields.get(&field),
            labels,
        )
        .ok()?;
        require_available(&value, labels).ok()?;
        (cfc::is_public(&value, labels)
            && cfc::readable(&value, self.session.clearance(), labels).ok()?)
        .then_some(value)
    }

    /// Resolves a declared instance input against the current overlay.
    pub fn input(&self, id: InputId, labels: &mut LabelDictionary) -> Result<Datum, Refusal> {
        let def = self.plan.inputs.get(&id).ok_or(Refusal::Missing)?;
        self.world.withheld.read_input(&id);
        let Some((row, field)) = self.world.inputs.get(&id) else {
            #[cfg(any(feature = "server", not(target_arch = "wasm32")))]
            if def.wish.is_some() {
                return self.wish(id, labels).map_err(|error| {
                    self.waits_for(error);
                    Refusal::Refused
                });
            }
            // An omitted optional input denotes absence and supplies no evidence (§8.10.3.1).
            // SPEC-PENDING https://github.com/commonfabric/specs/pull/176
            if def.default.is_none() && self.world.left_out.contains_key(&id) {
                return Ok(Datum::new(Value::Undefined, labels.public()));
            }
            return self.constant(def.default.ok_or(Refusal::Missing)?, labels);
        };
        if !self.in_scope(row) {
            return Err(Refusal::Refused);
        }
        let data = self.world.rows.get(row);
        let mut binding = cfc::row_membership(self.world, row, labels)?;
        if let Some(existence) = data
            .map(|r| &r.existence)
            .or_else(|| self.world.tombstones.get(row))
        {
            binding = cfc::observe(labels, &binding, existence)?;
        }
        if matches!(
            self.plan.types.get(def.ty.0 as usize),
            Some(TypeDef::Reference {
                kind: RefKind::Collection { .. }
            })
        ) {
            // A collection binding carries the relation and row existence
            // confidentiality without reading an individual field's content.
            return Ok(Datum::new(
                Value::Reference(crate::Reference::Handle(row.id)),
                binding,
            ));
        }
        data.ok_or(Refusal::Missing)?;
        if let InputKind::Reference { writes, .. } = &def.kind
            && !matches!(
                self.plan.types[def.ty.0 as usize],
                TypeDef::Reference {
                    kind: RefKind::Instance { .. }
                        | RefKind::Verb { .. }
                        | RefKind::PatternRef { .. }
                }
            )
        {
            // A field reference names the slot without reading its content;
            // every dereference observes the field's declared label.
            return Ok(Datum::new(
                Value::Reference(crate::Reference::Field {
                    row: row.clone(),
                    field: *field,
                    writable: writes.contains(field),
                }),
                binding,
            ));
        }
        let value = self.stored_input(row, *field, &binding, labels)?;
        Ok(with_presence(self.plan(), def.ty, value))
    }

    /// Reads the field that holds an input. `binding` is the label of the link to it.
    fn stored_input(
        &self,
        row: &RowKey,
        field: FieldId,
        binding: &TimedLabel,
        labels: &mut LabelDictionary,
    ) -> Result<Datum, Refusal> {
        let declared = self
            .world
            .field_labels
            .get(&(row.relation, field))
            .ok_or(Refusal::Refused)?;
        let data = self.world.rows.get(row).ok_or(Refusal::Missing)?;
        let value = data.fields.get(&field);
        let value = self
            .session_inputs
            .and_then(|inputs| inputs.get(&(row.clone(), field)))
            .or(value);
        let mut value = value
            .cloned()
            .unwrap_or_else(|| Datum::new(Value::Undefined, labels.public()));
        value.label = cfc::declare(labels, &value.label, declared)?;
        value.label = cfc::observe(labels, &value.label, binding)?;
        // A view goes on without an input that its reader may not read. Whether
        // the instance is there, its label says itself (VIEW-83).
        if self.isolated {
            let clearance = self.session.clearance();
            let refused = |_| Refusal::Refused;
            if labels.can_access_id(clearance, binding).map_err(refused)? {
                if !cfc::readable(&value, clearance, labels).map_err(refused)? {
                    return cfc::withheld(binding, self.session, labels).map_err(refused);
                }
                // A child can take the value in an input that requires no evidence
                // (LABEL-92).
                let relation = self.plan.relations.get(&row.relation);
                let column = relation.and_then(|r| r.fields.get(&field));
                if column.is_some_and(|column| {
                    cfc::has_evidence(self.world, &column.ty, &value.label, labels) != Ok(true)
                }) {
                    cfc::Cause::Integrity.refused();
                    let reason = Value::Reason(UnavailableReason::Refused);
                    return Ok(Datum::new(reason, value.label));
                }
            }
        }
        Ok(value)
    }

    /// Reads the field that `link` names, for a child that takes its value. The
    /// reader of the view may lack the value, and the child then goes on without it.
    pub fn passed_field(
        &self,
        (row, field): (&RowKey, FieldId),
        link: &TimedLabel,
        labels: &mut LabelDictionary,
    ) -> Result<Datum, Refusal> {
        self.as_view().stored_input(row, field, link, labels)
    }

    /// Reads an input that a view passes to its child.
    pub fn passed_input(
        &self,
        id: InputId,
        labels: &mut LabelDictionary,
    ) -> Result<Datum, Refusal> {
        self.as_view().input(id, labels)
    }

    /// Reads an input that holds a list, for a view that shows its elements.
    /// An absent list has none.
    pub fn list_input(&self, id: InputId, labels: &mut LabelDictionary) -> Result<Datum, Refusal> {
        let input = self.input(id, labels)?;
        let mut list = match &*input.value {
            Value::Array(_) => return Ok(input),
            Value::Some(list) => list.clone(),
            Value::Undefined => Datum::new(Value::Array(vec![]), input.label.clone()),
            Value::Reason(_) => return Err(Refusal::Refused),
            _ => return Err(Refusal::InvalidInput),
        };
        list.label = cfc::observe(labels, &list.label, &input.label)?;
        Ok(list)
    }

    /// Reads and labels a verified data constant.
    pub fn constant(&self, id: ConstantId, labels: &LabelDictionary) -> Result<Datum, Refusal> {
        self.constant_with_label(id, &labels.public())
    }

    fn constant_with_label(&self, id: ConstantId, label: &TimedLabel) -> Result<Datum, Refusal> {
        let Some(Constant::Value { value, .. }) = self.plan().constants.get(id.0 as usize) else {
            return Err(Refusal::InvalidInput);
        };
        Ok(constant_datum(value, label))
    }
}

/// Inputs the page leaves out (DATA-37). A named part reads its declared
/// default or, for an optional input without a default, `undefined`. The
/// viewer's own fields, wishes and instance members have separate sources.
pub fn left_out(
    part: &ExecutablePlan,
    named: bool,
    passed: impl Fn(&InputId) -> bool,
) -> impl Iterator<Item = InputId> {
    part.inputs.iter().filter_map(move |(id, input)| {
        let optional = named
            && input.scope != Some(Scope::PerUser)
            && matches!(part.types[input.ty.0 as usize], TypeDef::Optional { .. });
        let omitted = (input.default.is_some() || optional)
            && input.wish.is_none()
            && input.scope != Some(Scope::PerSession)
            && !part.interface.member_inputs.contains_key(id)
            && !passed(id);
        omitted.then_some(*id)
    })
}

/// Converts a portable literal into a labeled value.
pub fn constant_datum(value: &Literal, label: &TimedLabel) -> Datum {
    let value = Value::literal(value, label);
    Datum::new(value, label.clone())
}
