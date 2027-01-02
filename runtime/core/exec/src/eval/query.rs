//! Recomputing query graph, with per-read work accounting.

use crate::try_map;
#[cfg(not(target_arch = "wasm32"))]
use std::collections::BTreeMap;
use std::{cell::Cell, cmp::Ordering, rc::Rc};

use crate::runtime::{
    ExecutionOrigin, KnownWrites, Limit, Positions, QueryCursor, QueryInputs, QueryOrder, ScanRows,
};
use commonfabric_core_ir::{
    identity::{Cause, Derivation, Id, SpaceIdentity, mint},
    plan::*,
};
use commonfabric_core_kernel::{Clearance, LabelDictionary, LedBy, Observed, TimedLabel};
use commonfabric_core_oplib::{
    Fuel,
    collections::{MAX_ELEMENTS, MAX_VALUE_BYTES},
    text::relative_index,
};
use commonfabric_core_verify::reads_only_length;

use super::{
    EvalCounters, Evaluator,
    order::{self, Key},
};
use crate::{Datum, Reference, Refusal, RowKey, Value, cfc};

mod aggregate;
#[cfg(not(target_arch = "wasm32"))]
mod display;
#[cfg(not(target_arch = "wasm32"))]
type QueryMask = display::Mask;
#[cfg(target_arch = "wasm32")]
struct QueryMask;
#[cfg(not(target_arch = "wasm32"))]
mod lookup;
#[cfg(not(target_arch = "wasm32"))]
mod rows;
#[cfg(not(target_arch = "wasm32"))]
mod slice;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use lookup::LookupCache;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use slice::Slices;
#[cfg(not(target_arch = "wasm32"))]
pub mod postings;
mod search;

enum DerivedKey {
    Group,
    Distinct,
    SubKey(Id),
}

/// A row of a query's output, with its stable identity, values, and order.
#[derive(Clone)]
pub struct OutputRow {
    pub id: Id,
    pub record: Datum,
    pub order: Rc<QueryOrder>,
    /// What decided that the row is there, where that is known to be less than
    /// the label of the record has.
    pub existence: Option<TimedLabel>,
}

impl OutputRow {
    /// The label of what decided that the row is there.
    pub fn existence(&self) -> &TimedLabel {
        self.existence.as_ref().unwrap_or(&self.record.label)
    }

    /// Makes the row depend on something else, which leaves its values unchanged.
    fn depend(&mut self, labels: &mut LabelDictionary, on: &Observed) -> Result<(), Refusal> {
        self.record.label = labels
            .passed_on(&[&self.record.label], LedBy::Data(on))
            .map_err(|_| Refusal::Refused)?;
        match &mut self.existence {
            Some(existence) => cfc::include(labels, on, existence),
            None => Ok(()),
        }
    }

    /// Adds to what decided that the row is there.
    fn because(&mut self, labels: &mut LabelDictionary, of: &Observed) -> Result<(), Refusal> {
        let mut existence = self.existence().clone();
        cfc::include(labels, of, &mut existence)?;
        self.existence = Some(existence);
        Ok(())
    }

    /// Looks up a projected column.
    pub fn field(&self, field: FieldId) -> Result<&Datum, Refusal> {
        self.fields()?.get(&field.0).ok_or(Refusal::Missing)
    }

    /// The columns of the result row.
    pub fn fields(&self) -> Result<&PlanTable<u32, Datum>, Refusal> {
        record(&self.record)
    }
}

pub(super) fn record(value: &Datum) -> Result<&PlanTable<u32, Datum>, Refusal> {
    match &*value.value {
        Value::Record(fields) => Ok(fields),
        _ => Err(Refusal::InvalidInput),
    }
}

/// A single fresh read at the host snapshot's position.
#[derive(Clone)]
pub struct QueryOutput {
    pub rows: Vec<OutputRow>,
    pub existence: TimedLabel,
    pub cursors: PlanTable<Id, QueryCursor>,
}

impl QueryOutput {
    /// Each occurrence in a singleton array field has its own identity.
    /// Membership carries the input label even when there are no elements.
    pub fn array_input(
        identity: &SpaceIdentity,
        collection: Id,
        input: InputId,
        array: Datum,
    ) -> Option<Self> {
        Self::array_rows(identity, collection, input, &array, false)
    }

    // A row that an instance reads from another one keeps its identity there.
    // A list that the other instance puts together can hold a row twice. The
    // second time it is known by its position.
    pub(crate) fn array_rows(
        identity: &SpaceIdentity,
        collection: Id,
        input: InputId,
        array: &Datum,
        member: bool,
    ) -> Option<Self> {
        let Value::Array(items) = &*array.value else {
            return None;
        };
        let mut seen = crate::runtime::Seen::default();
        let rows = items
            .iter()
            .enumerate()
            .map(|(index, record)| {
                let occurrence = record
                    .query_cursor()
                    .filter(|cursor| member && seen.insert(cursor.id));
                OutputRow {
                    existence: None,
                    id: mint(
                        identity,
                        &Cause::Occurrence {
                            collection: occurrence.map_or(collection, |cursor| cursor.id),
                            ingress: u64::from(input.0),
                            ordinal: if occurrence.is_some() {
                                0
                            } else {
                                index as u64
                            },
                        },
                    ),
                    record: record.clone(),
                    order: ordinal(index),
                }
            })
            .collect();
        Some(Self {
            rows,
            existence: array.label.clone(),
            cursors: Default::default(),
        })
    }
}

pub(super) fn recompute(
    evaluator: &Evaluator<'_>,
    query: QueryId,
    arguments: &[Datum],
    branch: Observed,
    labels: &mut LabelDictionary,
    budget: u64,
    counts: &mut EvalCounters,
) -> Result<QueryOutput, Refusal> {
    evaluate(
        evaluator,
        (query, arguments, None),
        branch,
        labels,
        budget,
        counts,
        #[cfg(not(target_arch = "wasm32"))]
        None,
    )
}

/// Each selected group carries its first source row for identity and cursor
/// construction. Its count comes from the same snapshot's durable partials.
pub(super) fn evaluate(
    evaluator: &Evaluator<'_>,
    (query, arguments, display): (QueryId, &[Datum], Option<(ViewId, &Clearance)>),
    branch: Observed,
    labels: &mut LabelDictionary,
    budget: u64,
    counts: &mut EvalCounters,
    #[cfg(not(target_arch = "wasm32"))] grouped_counts: Option<BTreeMap<Id, i64>>,
) -> Result<QueryOutput, Refusal> {
    #[cfg(not(target_arch = "wasm32"))]
    let original = (evaluator.mounted.is_some()
        || evaluator.slice_view == Some(query)
        || evaluator.provider_indexes.is_some())
    .then(|| (counts.clone(), branch.clone()));
    counts.query_evaluations += 1;
    counts.unavailable = None;
    counts.refused_wish = None;
    counts.waiting = false;
    counts.clearance_denied = false;
    let own = Cell::new(false);
    let needed_unread = evaluator.needed_unread.unwrap_or(&own);
    let watched = Evaluator {
        needed_unread: Some(needed_unread),
        ..*evaluator
    };
    let mut read = Read::new(&watched, branch.clone(), labels, budget, counts);
    #[cfg(not(target_arch = "wasm32"))]
    {
        read.grouped_counts = grouped_counts;
    }
    read.display = display;
    let result = read.query(query, arguments);
    // VIEW-8 includes the first refusal and its observation. Check headroom
    // after the final projection, whose cost depends on the returned rows.
    #[cfg(not(target_arch = "wasm32"))]
    if read.omitted_fuel != 0
        && (result.is_err() || read.fuel.remaining() < read.omitted_fuel)
        && let Some((before, branch)) = original
    {
        *read.counts = before;
        if evaluator.mounted.is_some_and(|m| m.page_bound.is_some()) {
            return Err(Refusal::Missing);
        }
        return evaluate(
            &Evaluator {
                mounted: None,
                provider_indexes: None,
                slice_view: None,
                ..*evaluator
            },
            (query, arguments, display),
            branch,
            read.labels,
            budget,
            read.counts,
            None,
        );
    }
    // Comparisons and operation-library calls charge the shared meter directly.
    if matches!(result, Err(Refusal::Limit)) && read.fuel.exhausted() {
        read.out_of_fuel();
    }
    // A query can need the result of a call to choose or order its rows. The
    // reader would lose the whole list if they may not read it, so the query
    // runs again, and such a call then reads as pending (LANG-136). The fuel of
    // the first run does not count, so nobody reaches a limit only because of
    // what they may not read.
    #[cfg(not(target_arch = "wasm32"))]
    let grouped = read.grouped_counts.is_some();
    #[cfg(target_arch = "wasm32")]
    let grouped = false;
    if evaluator.isolated
        && !evaluator.unread_as_pending
        && !grouped
        && needed_unread.get()
        && result.is_err()
        && let Some(outcome) = &read.counts.unavailable
        && matches!(outcome.reason, crate::availability::Reason::Error { .. })
    {
        read.counts.limit = None;
        return evaluate(
            &Evaluator {
                unread_as_pending: true,
                ..*evaluator
            },
            (query, arguments, display),
            branch,
            read.labels,
            budget,
            read.counts,
            #[cfg(not(target_arch = "wasm32"))]
            None,
        );
    }
    read.counts.fuel_used += budget - read.fuel.remaining();
    read.label_failure()?;
    let existence = read.labels.computed(&read.observation);
    read.counts.query_fault_label = result.is_err().then(|| existence.clone());
    read.counts.limited = matches!(result, Err(Refusal::Limit));
    let (mut rows, cursors) = result?;
    let row_type = evaluator.plan.queries[&query].output.row_type;
    for row in &mut rows {
        // A failure outside the fields of a row belongs to all of them, and
        // not to another row (CORE-58).
        if evaluator.isolated
            && row.record.failed()
            && let TypeDef::Row { fields } = &evaluator.plan.types[row_type.0 as usize]
        {
            let failed = &row.record;
            let fields = crate::map_vec(fields.keys(), |id| (id.0, failed.clone()));
            row.record = Datum::new(Value::Record(crate::table(fields)), failed.label.clone());
        }
        row.depend(read.labels, &read.shared)?;
    }
    read.counts.rows_returned += rows.len() as u64;
    Ok(QueryOutput {
        rows,
        existence,
        cursors,
    })
}

#[cfg(not(target_arch = "wasm32"))]
impl Evaluator<'_> {
    /// Resolve the same verified prefix used by a mounted display read.
    /// The host must load these IDs and re-run the checked query at this cut.
    pub fn instance_window_ids(
        &self,
        view: ViewId,
        display: &Clearance,
        arguments: &[Datum],
        labels: &mut LabelDictionary,
        budget: u64,
    ) -> Option<Vec<Id>> {
        let id = self.plan.views.get(&view)?.query;
        let query = self.plan.queries.get(&id)?;
        let reads = |id: FunctionId| &self.plan.functions[id.0 as usize].effects.reads;
        // A second scan or a nested query would see only the candidates.
        for node in query.nodes.iter().skip(1) {
            let function = match &node.operator {
                Operator::Project {
                    sources,
                    function,
                    arguments,
                    ..
                } if sources.is_empty()
                    && QueryArgument::shared_function(arguments).is_none_or(|shared| {
                        reads(shared).queries.is_empty() && reads(shared).relations.is_empty()
                    }) =>
                {
                    function
                }
                Operator::Sort { compare, .. } => compare,
                Operator::Window { .. } => continue,
                _ => return None,
            };
            if !reads(*function).queries.is_empty() {
                return None;
            }
        }
        let mut counts = EvalCounters::default();
        let mut read = Read::new(self, labels.observed_public(), labels, budget, &mut counts);
        read.queries.push(id);
        read.display = Some((view, display));
        let (params, _) = read.parameters(id, query, arguments).ok()?;
        read.window_prefix(id, &params)
    }
}

type Rows = Vec<OutputRow>;
type Params<'a> = PlanTable<ParameterId, (&'a Parameter, Datum)>;
type GraphOutput = (Rows, PlanTable<Id, QueryCursor>);

/// Liveness and window planning for one node. The output itself counts as a use.
#[derive(Clone)]
struct NodeUse {
    uses: usize,
    /// The number of rows can exceed the limit of one array.
    windowed: bool,
    fused: Option<(usize, (FieldId, Direction))>,
}

struct Read<'a, 'b> {
    evaluator: &'a Evaluator<'a>,
    labels: &'b mut LabelDictionary,
    counts: &'b mut EvalCounters,
    /// Labels what the current node depends on: what was read for it and for
    /// the nodes whose rows it takes. After a query it labels everything read,
    /// which the result as a whole and a refusal depend on.
    observation: Observed,
    /// Labels the part of `observation` that every later row depends on. What
    /// was read for one row alone is only in that row's label (LABEL-118).
    shared: Observed,
    /// Those two labels of the nodes before the current one.
    nodes: Vec<[Observed; 2]>,
    /// Labels everything that the current query has read for those nodes.
    seen: Observed,
    /// Labels what a row depended on before the current query.
    before: Observed,
    fuel: Fuel,
    budget: u64,
    queries: Vec<QueryId>,
    #[cfg(not(target_arch = "wasm32"))]
    grouped_counts: Option<BTreeMap<Id, i64>>,
    display: Option<(ViewId, &'a Clearance)>,
    #[cfg(not(target_arch = "wasm32"))]
    omitted_fuel: u64,
    row_bytes: usize,
    unavailable: Vec<Unavailable>,
    /// The lists that the functions of this evaluation search for a row.
    positions: Positions,
    writes: KnownWrites,
    /// What decided that the last function gave its values.
    reached: Option<TimedLabel>,
    /// Labels every answer that a step has had for a row so far, also where the
    /// answer leaves the row out.
    answers: Observed,
}

/// The state of a read before a shortcut that may be abandoned.
#[cfg(not(target_arch = "wasm32"))]
struct Mark {
    observation: Observed,
    shared: Observed,
    counts: EvalCounters,
    fuel: u64,
    row_bytes: usize,
    answers: Observed,
}

struct Unavailable {
    parameter: ParameterId,
    path: Vec<FieldId>,
    ty: TypeId,
    reason: Datum,
}

impl<'a, 'b> Read<'a, 'b> {
    /// Starts to read under `label`, on which everything depends.
    fn new(
        evaluator: &'a Evaluator<'a>,
        label: Observed,
        labels: &'b mut LabelDictionary,
        budget: u64,
        counts: &'b mut EvalCounters,
    ) -> Self {
        Self {
            evaluator,
            labels,
            counts,
            observation: label.clone(),
            shared: label.clone(),
            nodes: Vec::new(),
            seen: label.clone(),
            before: label,
            fuel: Fuel::new(budget),
            budget,
            queries: Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            grouped_counts: None,
            display: None,
            #[cfg(not(target_arch = "wasm32"))]
            omitted_fuel: 0,
            row_bytes: 0,
            unavailable: Vec::new(),
            positions: Default::default(),
            writes: Default::default(),
            reached: None,
            answers: Observed::default(),
        }
    }
}

impl Read<'_, '_> {
    /// A failure depends on everything that was read before it.
    fn label_failure(&mut self) -> Result<(), Refusal> {
        if let Some(outcome) = &mut self.counts.unavailable {
            cfc::depend(self.labels, &mut self.observation, &outcome.label)?;
            outcome.label = self.labels.computed(&self.observation);
        }
        Ok(())
    }

    fn charge(&mut self, amount: usize) -> Result<(), Refusal> {
        self.fuel
            .charge(amount as u64)
            .map_err(|_| self.out_of_fuel())
    }

    /// Records which bound refused the evaluation. The first one stands.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn bound(&mut self, limit: Limit, value: u64) -> Refusal {
        // A nested callback receives only the unspent portion of this read.
        let value = if limit == Limit::Fuel {
            self.budget
        } else {
            value
        };
        self.counts.limit.get_or_insert((limit, value));
        Refusal::Limit
    }

    fn out_of_fuel(&mut self) -> Refusal {
        self.bound(Limit::Fuel, self.budget)
    }

    // Window inputs may exceed the array length limit. Bound intermediate
    // storage as rows are produced, including fan-out from joins and flat maps.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn push_row(&mut self, rows: &mut Rows, row: OutputRow) -> Result<(), Refusal> {
        self.reserve_rows(&row, 1)?;
        rows.push(row);
        Ok(())
    }

    fn reserve_rows(&mut self, row: &OutputRow, count: usize) -> Result<(), Refusal> {
        self.reserve_values(&row.record.value, count)
    }

    fn reserve_values(&mut self, value: &Value, count: usize) -> Result<(), Refusal> {
        const ROW_BYTES: usize = 256;
        const _: () = assert!(ROW_BYTES >= core::mem::size_of::<OutputRow>());
        self.row_bytes = self.row_bytes.saturating_add(
            ROW_BYTES
                .saturating_add(value.allocation_bytes())
                .saturating_mul(count),
        );
        if self.row_bytes > MAX_VALUE_BYTES {
            return Err(self.bound(Limit::ValueBytes, MAX_VALUE_BYTES as u64));
        }
        Ok(())
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn mark(&self) -> Mark {
        Mark {
            observation: self.observation.clone(),
            shared: self.shared.clone(),
            counts: self.counts.clone(),
            fuel: self.fuel.remaining(),
            row_bytes: self.row_bytes,
            answers: self.answers.clone(),
        }
    }

    /// Forgets what was read since `mark`, so that an abandoned shortcut
    /// leaves nothing in a label, a counter or the budget.
    #[cfg(not(target_arch = "wasm32"))]
    fn rewind(&mut self, mark: Mark) {
        self.observation = mark.observation;
        self.shared = mark.shared;
        *self.counts = mark.counts;
        self.fuel = Fuel::new(mark.fuel);
        self.row_bytes = mark.row_bytes;
        self.answers = mark.answers;
    }

    /// Adds a label to the current row, or to every later row outside a row.
    fn depend(&mut self, label: &TimedLabel) -> Result<(), Refusal> {
        let same = self.shared == self.observation;
        cfc::depend(self.labels, &mut self.observation, label)?;
        if same {
            self.share();
            return Ok(());
        }
        cfc::depend(self.labels, &mut self.shared, label)
    }

    /// The label of a value computed from everything read so far.
    fn computed(&self) -> TimedLabel {
        self.labels.computed(&self.observation)
    }

    /// The label of a value computed from what all later rows depend on.
    fn computed_shared(&self) -> TimedLabel {
        self.labels.computed(&self.shared)
    }

    /// Makes every later row depend on everything read so far.
    fn share(&mut self) {
        self.shared.clone_from(&self.observation);
    }

    fn observe(&mut self, label: &TimedLabel) -> Result<(), Refusal> {
        let clearance = self.evaluator.session.clearance();
        self.depend(label)?;
        // RULING-PENDING(LABEL-92)
        if !self
            .labels
            .can_access_id(clearance, label)
            .map_err(|_| Refusal::Refused)?
        {
            self.counts.clearance_denied = true;
            return Err(cfc::Cause::Clearance.refused());
        }
        Ok(())
    }

    /// Reads a value that decides something as a whole, as a key does. Its label is
    /// that of everything in it (LABEL-117).
    fn value(&mut self, value: &Datum) -> Result<(), Refusal> {
        if !cfc::readable(value, self.evaluator.session.clearance(), self.labels)
            .map_err(|_| Refusal::Refused)?
        {
            self.counts.clearance_denied = true;
            return Err(cfc::Cause::Clearance.refused());
        }
        self.complete(value)?;
        let label = value.joined_label(self.labels);
        self.observe(&label.map_err(|_| Refusal::Refused)?)
    }

    fn query(&mut self, id: QueryId, arguments: &[Datum]) -> Result<GraphOutput, Refusal> {
        const MAX_QUERIES: usize = 16;
        if self.queries.len() >= MAX_QUERIES || self.queries.contains(&id) {
            return Err(self.bound(Limit::CallDepth, MAX_QUERIES as u64));
        }
        self.queries.push(id);
        let parent = std::mem::take(&mut self.unavailable);
        let nodes = std::mem::take(&mut self.nodes);
        let seen = std::mem::replace(&mut self.seen, self.observation.clone());
        let before = std::mem::replace(&mut self.before, self.shared.clone());
        let result = self.graph(id, arguments);
        self.observation = cfc::both(self.labels, &self.seen, &self.observation)?;
        self.seen = seen;
        self.before = before;
        self.nodes = nodes;
        self.unavailable = parent;
        self.queries.pop();
        result
    }

    fn parameters<'q>(
        &mut self,
        id: QueryId,
        query: &'q QueryDef,
        arguments: &[Datum],
    ) -> Result<(Params<'q>, QueryMask), Refusal> {
        let mut caller = arguments.iter();
        let mut params = Vec::new();
        for parameter in &query.parameters {
            self.charge(1)?;
            let lacking = self.evaluator.partial
                && matches!(&parameter.source, ParameterSource::Input { input }
                    if !self.evaluator.world.inputs.contains_key(input)
                    && !self.evaluator.world.query_parameters.contains_key(&(id, parameter.id)));
            let value = if lacking {
                let reason = Value::Reason(UnavailableReason::Error);
                Datum::new(reason, self.labels.public())
            } else {
                self.evaluator
                    .query_parameter(id, parameter, &mut caller, self.labels)?
            };
            // Each expression that uses a failed value fails by itself, and so
            // does one that uses a wish whose offer is unavailable or cannot be
            // read now. Another value that is refused or not there yet stops
            // the query, and so does a required wish that nothing answers.
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(input) = self.isolated_wish(query, parameter, &value) {
                // If the view cannot be computed after all, this is why.
                self.counts.refused_wish = Some(input);
                let reason = Value::Reason(UnavailableReason::Error);
                let value = Datum::new(reason, value.label);
                params.push((parameter.id, (parameter, value)));
                continue;
            }
            let failed = self.evaluator.isolated && value.failed();
            if matches!(*value.value, Value::Reason(_))
                && !failed
                && matches!(parameter.source, ParameterSource::Input { .. })
            {
                self.unavailable.push(Unavailable {
                    parameter: parameter.id,
                    path: vec![],
                    ty: parameter.ty,
                    reason: value.clone(),
                });
                params.push((parameter.id, (parameter, value)));
                continue;
            }
            let plan = self.evaluator.plan();
            if failed
                && !matches!(
                    plan.types[parameter.ty.0 as usize],
                    TypeDef::Available { .. }
                )
            {
                params.push((parameter.id, (parameter, value)));
                continue;
            }
            // A list can hold a record of which one field failed.
            let isolated = self.evaluator.isolated;
            // Only the world knows the patterns that stored references name.
            let world = Some(self.evaluator.world);
            super::types::check_bound(plan, parameter.ty, &value, world, isolated)?;
            if let Some(reason) = self.evaluator.world.reasons.get(&parameter.id) {
                if !matches!(*reason.value, Value::Reason(_)) {
                    return Err(Refusal::Refused);
                }
                self.unavailable.push(Unavailable {
                    parameter: parameter.id,
                    path: vec![],
                    ty: parameter.ty,
                    reason: reason.clone(),
                });
            } else {
                self.availability(parameter.id, &mut Vec::new(), parameter.ty, &value)?;
            }
            params.push((parameter.id, (parameter, value)));
        }
        #[cfg(not(target_arch = "wasm32"))]
        let mask: QueryMask = self
            .display
            .take()
            .map(|(view, display)| self.mask_display(view, display, query, &mut params))
            .transpose()?
            .unwrap_or_default();
        #[cfg(target_arch = "wasm32")]
        let mask = {
            debug_assert!(self.display.is_none());
            QueryMask
        };
        let params: Params = crate::table(params);
        if caller.next().is_some() {
            return Err(Refusal::InvalidInput);
        }
        let unguarded = |input: &&Unavailable| {
            !query
                .guards
                .iter()
                .any(|g| g.parameter == input.parameter && g.path == input.path)
        };
        let reasons = self
            .unavailable
            .iter()
            .filter(unguarded)
            .inspect(|entry| {
                if entry.path.is_empty()
                    && let ParameterSource::Input { input } = params[&entry.parameter].0.source
                    && self.evaluator.plan.inputs[&input].wish.is_some()
                    && !self.evaluator.world.inputs.contains_key(&input)
                {
                    self.counts.refused_wish = Some(input);
                }
            })
            .filter_map(|input| crate::availability::Unavailable::from_datum(&input.reason));
        if let Some(reason) = crate::availability::Unavailable::first(reasons) {
            self.counts.unavailable = Some(reason);
            #[cfg(not(target_arch = "wasm32"))]
            {
                use UnavailableReason::{Pending, Syncing};
                let waits = |entry: &Unavailable| {
                    matches!(*entry.reason.value, Value::Reason(Pending | Syncing))
                        || entry.path.is_empty()
                            && matches!(
                                params[&entry.parameter].0.source,
                                ParameterSource::Input { input } if self.evaluator.unmatched(input)
                            )
                };
                self.counts.waiting = self.unavailable.iter().filter(unguarded).all(waits);
            }
            return Err(Refusal::Refused);
        }
        Ok((params, mask))
    }

    /// The wish in `parameter` if the view goes on without it. A query that
    /// guards the wish receives its reason instead.
    #[cfg(not(target_arch = "wasm32"))]
    fn isolated_wish(
        &self,
        query: &QueryDef,
        parameter: &Parameter,
        value: &Datum,
    ) -> Option<InputId> {
        let ParameterSource::Input { input } = parameter.source else {
            return None;
        };
        let evaluator = self.evaluator;
        let isolated = evaluator.isolated
            && matches!(*value.value, Value::Reason(_))
            && evaluator.plan.inputs[&input].wish.is_some()
            && !evaluator.world.inputs.contains_key(&input)
            && !query.guards.iter().any(|g| g.parameter == parameter.id)
            && (evaluator.optional_wish(input) || !evaluator.unmatched(input));
        isolated.then_some(input)
    }

    /// The complete world bounds every per-space scan. Each merge has
    /// at most ceil(log2(n)) levels with at most n comparisons per level.
    #[cfg(not(target_arch = "wasm32"))]
    fn cover_scan(
        &mut self,
        relation: RelationId,
        copies: usize,
        per_row: u64,
        per_level: u64,
    ) -> Result<(), Refusal> {
        let n = self
            .evaluator
            .mounted
            .and_then(|m| m.page_bound)
            .unwrap_or_else(|| self.evaluator.world.rows.len());
        let levels = u64::from(n.max(1).next_power_of_two().ilog2());
        self.omitted_fuel = (n as u64)
            .saturating_mul(per_row.saturating_add(levels * per_level))
            .saturating_add(1);
        self.reserve_values(
            &Value::Reference(Reference::Row(RowKey::start(relation))),
            n.saturating_mul(copies),
        )
    }

    /// Only the proved leading equality can narrow this scan. Reexecute
    /// the predicate on the candidates before the authored sort and window.
    #[cfg(not(target_arch = "wasm32"))]
    fn member_candidates(&mut self, id: QueryId, params: &Params<'_>) -> Option<(Vec<Id>, u64)> {
        let e = self.evaluator;
        let lookup = e.provider_indexes?;
        let world = e.world;
        if lookup.query != id
            || !std::ptr::eq(lookup.plan, e.plan())
            || !std::ptr::eq(lookup.world, world)
            || !std::ptr::eq(lookup.session, e.session)
            || self.queries.len() != 1
            || self.counts.observations.is_some()
            || e.derivations.is_some()
            || !self.unavailable.is_empty()
            || !world.reasons.is_empty()
            || !world.positions.is_empty()
            || !world.deferred.is_empty()
            || !world.references.is_empty()
            || world.rows.len() > MAX_VALUE_BYTES / 512
            || 64 * world.rows.len() as u64 > self.fuel.remaining()
        {
            return None;
        }
        let (relation, key) = commonfabric_core_verify::member_lookup(e.plan(), id)?;
        let membership = cfc::membership(world, relation, self.labels).ok()?;
        let field = world.field_labels.get(&(relation, key.field))?;
        if !self
            .labels
            .can_access_id(e.session.clearance(), field)
            .ok()?
            || e.plan().relations[&relation].fields[&key.field]
                .ty
                .requires_integrity
                .is_some()
            || e.plan().interface.field_scopes.contains_key(&FieldUse {
                relation,
                field: key.field,
            })
            || !self
                .labels
                .can_access_id(e.session.clearance(), &membership)
                .ok()?
        {
            return None;
        }
        let QueryArgument::Parameter { id } = key.argument else {
            return None;
        };
        let mut value = &params.get(&id)?.1;
        if let Some(field) = key.member {
            let Value::Record(fields) = &*value.value else {
                return None;
            };
            value = fields.get(&field)?;
        }
        let (rows, width) = lookup.indexes.try_borrow_mut().ok()?.candidates(
            e,
            (relation, key.field),
            value,
            self.counts,
            self.fuel.remaining(),
            self.labels,
        )?;
        Some((rows.into_iter().map(|row| row.id).collect(), width))
    }

    /// A verified slice with a final item projection can read its prefix
    /// directly. Keep the authored predicate and projection on those rows.
    /// Only public key streams can omit the other rows' observations.
    #[cfg(not(target_arch = "wasm32"))]
    fn window_prefix(&mut self, id: QueryId, params: &Params<'_>) -> Option<Vec<Id>> {
        use super::indexed::WindowRead;
        use commonfabric_core_store::schema::Index;
        use commonfabric_core_verify::Operand;

        let e = self.evaluator;
        let mount = e.mounted?;
        let query = mount.query;
        let access = mount.access;
        let source = access.source;
        if id != query
            || self.queries.len() != 1
            || self.counts.observations.is_some()
            || e.derivations.is_some()
            || !self.unavailable.is_empty()
            || !e.world.positions.is_empty()
            || !e.world.reasons.is_empty()
        {
            return None;
        }
        let plan = e.plan();
        if let Some((lookup, target)) = mount.target() {
            return self.reference_candidates(mount, target, lookup, params);
        }
        let declared = plan.interface.index_reads.get(&id)?;
        let read = commonfabric_core_verify::row_lookup(plan, id)?;
        let relation = read.relation;
        let def = &plan.relations[&relation];
        let spec = read.window?;
        if !matches!(
            plan.types[plan.queries[&id].nodes[0].row_type.0 as usize],
            TypeDef::Reference {
                kind: RefKind::RowRef { .. }
            }
        ) || !e.world.references.is_empty()
            || read.grouped.is_some()
            || !mount.supports(def.scope)
            || plan.queries[&id].row_set_mode != RowSetMode::Strict
            || plan.interface.listing_reads.contains_key(&id)
            || source.relation().lineage != plan.header.lineage
            || source.relation().relation != relation
        {
            return None;
        }
        let membership = cfc::membership(e.world, relation, self.labels).ok()?;
        if !self
            .labels
            .can_access_id(e.session.clearance(), &membership)
            .ok()?
        {
            return None;
        }
        let public = self.labels.public();
        if access.classes.get(&0) != Some(&public) {
            return None;
        }
        for field in read
            .sort
            .as_ref()
            .map(|s| s.0)
            .into_iter()
            .chain(read.filter.tests.iter().map(|test| test.field))
        {
            if def.fields[&field].ty.requires_integrity.is_some()
                || e.world.field_labels.get(&(relation, field))? != &public
                || plan
                    .interface
                    .field_scopes
                    .contains_key(&FieldUse { relation, field })
            {
                return None;
            }
        }
        let mut argument = |arg: &QueryArgument| {
            let value = match arg {
                QueryArgument::Constant { id } => {
                    e.constant_with_label(*id, &self.computed()).ok()?
                }
                QueryArgument::Parameter { id } => {
                    let (parameter, value) = params.get(id)?;
                    if self.parameter_integrity(parameter).ok()?.is_some() {
                        return None;
                    }
                    value.clone()
                }
                _ => return None,
            };
            cfc::readable(&value, e.session.clearance(), self.labels)
                .ok()?
                .then_some(value)
        };
        let count = argument(&spec.count)?;
        let Value::Number(n) = *count.value else {
            return None;
        };
        let end = f64::from_bits(n.bits());
        if !(1.0..=MAX_ELEMENTS as f64).contains(&end) || end.fract() != 0.0 {
            return None;
        }
        if let Some(offset) = &spec.offset {
            let offset = argument(offset)?;
            if !matches!(*offset.value, Value::Number(n) if f64::from_bits(n.bits()) == 0.0) {
                return None;
            }
        }
        let mut prefix = Vec::new();
        for test in &read.filter.tests {
            let (bound, member) = match &test.value {
                Operand::Argument { argument, member } => (argument, member),
                Operand::NegatedZero => {
                    prefix.push(Some(commonfabric_core_store::schema::Value::number(0.)));
                    continue;
                }
                Operand::Flag(value) => {
                    let value = commonfabric_core_store::schema::Value::Bool(*value);
                    prefix.push(Some(value));
                    continue;
                }
                Operand::Absent => {
                    prefix.push(None);
                    continue;
                }
            };
            let value = argument(bound)?;
            if member.is_some()
                || !matches!(*value.value, Value::Number(n) if f64::from_bits(n.bits()).is_finite() && f64::from_bits(n.bits()) != 0.)
            {
                return None;
            }
            prefix.push(Some(
                crate::client::encode_field(plan, def.fields[&test.field].ty.ty, &value).ok()?,
            ));
        }
        let index = Index::Declared(declared.index.0);
        let now = e.session.event_time();
        // Only the storage result is reusable. The checks above run again
        // with the hydrated world and the query's actual arguments.
        if let Some(saved) = mount.prefix.and_then(|p| p.get())
            && saved.index == index
            && saved.now == now
            && saved.count == end as usize
            && saved.prefix == prefix
            && saved.sorted == read.sort.is_some()
        {
            return Some(saved.ids.clone());
        }
        let classes = mount.classes(index, now)?;
        if classes != [0] {
            return None;
        }
        if read.sort.is_some() {
            // Subtraction ties NaN with every rank. Only the full input
            // order can reproduce the comparator in that case.
            let mut unordered = prefix.clone();
            unordered.push(Some(commonfabric_core_store::schema::Value::number(
                f64::NAN,
            )));
            let mut probe = WindowRead::new(index, 1);
            probe.now = now;
            probe.prefix = &unordered;
            if !probe.public_ids(mount)?.is_empty() {
                return None;
            }
        }
        let mut seek = WindowRead::new(index, end as usize);
        seek.now = now;
        seek.prefix = &prefix;
        let mut rows = seek.public_ids(mount)?;
        // A miss still observes every bound reached by a partial match.
        for length in (0..prefix.len()).rev() {
            if !rows.is_empty() {
                break;
            }
            seek.prefix = &prefix[..length];
            seek.count = 1;
            rows = seek.public_ids(mount)?;
        }
        let ids: Vec<_> = rows.into_iter().map(Id::from_bytes).collect();
        if let Some(saved) = mount.prefix
            && saved.get().is_none()
        {
            let _ = saved.set(super::indexed::PublicPrefix {
                index,
                now,
                count: end as usize,
                prefix,
                sorted: read.sort.is_some(),
                ids: ids.clone(),
            });
        }
        Some(ids)
    }

    /// Look up all targets of the bound value, then every source referencing
    /// one of them. Neither seek may stop at the authored window size because
    /// the predicate can reject candidates and inverse keys are in ID order.
    #[cfg(not(target_arch = "wasm32"))]
    fn reference_candidates(
        &mut self,
        source: super::indexed::Mount<'_>,
        target: super::indexed::Mount<'_>,
        lookup: commonfabric_core_verify::ReferenceLookup,
        params: &Params<'_>,
    ) -> Option<Vec<Id>> {
        use super::indexed::{EqualitySeek, WindowRead};
        use commonfabric_core_store::schema::{Index, Value as Stored};

        const TARGETS: usize = 32;
        const CANDIDATES: usize = 4096;
        let e = self.evaluator;
        let plan = e.plan();
        let public = self.labels.public();
        if !e.world.references.is_empty() || source.access.classes.get(&0) != Some(&public) {
            return None;
        }
        // Index visibility joins can discard value-bound integrity claims.
        // A miss reads one reference in a fresh machine, which can refuse
        // conflicting representations on that reference alone.
        for label in source.access.classes.values() {
            if self
                .labels
                .resolve(label)
                .ok()?
                .integrity()
                .iter()
                .filter(|a| {
                    matches!(
                        a,
                        commonfabric_core_kernel::IntegrityAtom::RepresentsPrincipal { .. }
                    )
                })
                .nth(1)
                .is_some()
            {
                return None;
            }
        }
        let index = EqualitySeek::column(plan, lookup.target, lookup.key)?.index;
        let inverse = Index::Inverse(lookup.reference.0);
        let now = e.session.event_time();
        for (mount, field, index) in [
            (source, lookup.reference, inverse),
            (target, lookup.key, index),
        ] {
            let relation = mount.access.source.relation().relation;
            let membership = cfc::membership(e.world, relation, self.labels).ok()?;
            if !self
                .labels
                .can_access_id(e.session.clearance(), &membership)
                .ok()?
                || e.world.field_labels.get(&(relation, field))? != &public
                || plan
                    .interface
                    .field_scopes
                    .contains_key(&FieldUse { relation, field })
                || mount.classes(Index::Owner, now)? != [0]
                || mount.classes(index, now)? != [0]
            {
                return None;
            }
        }
        let (parameter, value) = params.get(&lookup.parameter)?;
        if self.parameter_integrity(parameter).ok()?.is_some() {
            return None;
        }
        let Value::Number(n) = *value.value else {
            return None;
        };
        let n = f64::from_bits(n.bits());
        if !n.is_finite()
            || n == 0.0
            || !cfc::readable(value, e.session.clearance(), self.labels).ok()?
        {
            return None;
        }
        let mut parents = WindowRead::new(index, TARGETS + 1);
        parents.now = now;
        let prefix = [Some(Stored::number(n))];
        parents.prefix = &prefix;
        let parents = parents.public_ids(target)?;
        if parents.len() > TARGETS {
            return None;
        }
        let mut rows = Vec::new();
        for parent in parents {
            let mut children = WindowRead::new(inverse, CANDIDATES + 1 - rows.len());
            children.now = now;
            let prefix = [Some(Stored::Ref(parent))];
            children.prefix = &prefix;
            rows.extend(children.public_ids(source)?);
            if rows.len() > CANDIDATES {
                return None;
            }
        }
        if rows.is_empty() {
            // Every probe would miss. Execute one to observe the parameter
            // and the target membership, as on a nonempty scan.
            let mut sample = WindowRead::new(inverse, 1);
            sample.now = now;
            rows = sample.public_ids(source)?;
        }
        Some(rows.into_iter().map(Id::from_bytes).collect())
    }

    fn graph(&mut self, id: QueryId, arguments: &[Datum]) -> Result<GraphOutput, Refusal> {
        let query = self
            .evaluator
            .plan()
            .queries
            .get(&id)
            .ok_or(Refusal::Missing)?;

        let (params, _mask) = self.parameters(id, query, arguments)?;
        #[cfg(not(target_arch = "wasm32"))]
        let mask = _mask;
        let end = query.output.node.0 as usize;
        self.charge(end + 1)?;
        let before = [self.observation.clone(), self.shared.clone()];
        let mut demand = node_uses(self.evaluator.plan, query);
        #[cfg(not(target_arch = "wasm32"))]
        for scan in mask.scans {
            demand[scan].uses = 0;
        }
        self.scope_legacy_guards(query, &demand)?;
        let mut results: Vec<Rows> = Vec::with_capacity(end + 1);
        // Only a single consumer can take ownership of a sort's order.
        for (i, node) in query.nodes.iter().take(end + 1).enumerate() {
            if let Operator::Window { from, spec } = &node.operator {
                let source = from.node.0 as usize;
                if demand[i].uses != 0
                    && demand[source].uses == 1
                    && let Operator::Sort { from, compare } = &query.nodes[source].operator
                    && let Some(key) = commonfabric_core_verify::numeric_window_sort(
                        self.evaluator.plan(),
                        *compare,
                        spec,
                    )
                {
                    demand[source].uses = 0;
                    demand[i].fused = Some((from.node.0 as usize, key));
                }
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        if demand.get(1).is_some_and(|node| node.uses != 0)
            && let Some(prepared) = self.evaluator.prepared_search
            && prepared.query == id
        {
            results.push(vec![]);
            results.push(self.search_hits(prepared, query)?);
            self.share();
        } else if demand.get(1).is_some_and(|node| node.uses != 0)
            && let Some(source) = self.evaluator.postings
            && let Some(site) = source.sites.get(&id)
            && (site.scan_only || !source.expired.contains(&site.relation))
        {
            results.push(vec![]);
            let prepared = self
                .select(source, site, id, &params, None)?
                .ok_or(Refusal::Missing)?;
            results.push(self.search_hits(&prepared, query)?);
            self.share();
        }
        #[cfg(not(target_arch = "wasm32"))]
        let sliced = results.len() == 2 && postings::slice(query).is_some();
        #[cfg(not(target_arch = "wasm32"))]
        let linked = self.evaluator.mounted.is_some_and(|m| m.target.is_some());
        #[cfg(not(target_arch = "wasm32"))]
        if results.is_empty()
            && demand[0].uses == 1
            && (!linked || demand.get(1).is_some_and(|node| node.uses != 0))
            && let Operator::Scan { relation } = query.nodes[0].operator
            && let Some((prefix, member)) = self
                .window_prefix(id, &params)
                .map(|rows| (rows, None))
                .or_else(|| {
                    demand.get(1).filter(|node| node.uses != 0)?;
                    self.member_candidates(id, &params)
                        .map(|(rows, width)| (rows, Some(width)))
                })
            && prefix.iter().all(|&id| {
                self.evaluator
                    .world
                    .rows
                    .contains_key(&RowKey { relation, id })
            })
        {
            if let Some(width) = member {
                // A string equality runs both order comparisons, each
                // inspecting and comparing both operands. Reserve the full scan in
                // case the available budget requires the ordinary evaluator.
                self.cover_scan(relation, 1, 64 + 4 * width, 2)?;
            } else if linked {
                // Each omitted miss costs two scan charges, two arguments,
                // two call units, at most six instructions and two exits,
                // one branch entry and 16 comparison units. Hits run in full.
                self.cover_scan(relation, 1, 32, 1)?;
            } else {
                // A direct window can copy references twice. Allow 32 units
                // per row for equality and node charges and 32 per level for
                // scan order, the numeric comparator and two-key window.
                self.cover_scan(relation, 2, 32, 32)?;
            }
            self.charge(1)?;
            self.existence(relation)?;
            let mut rows = Vec::with_capacity(prefix.len());
            for id in prefix {
                if member.is_some() {
                    self.counts.rows_scanned += 1;
                } else {
                    self.counts.index_rows += 1;
                }
                self.charge(1)?;
                let key = RowKey { relation, id };
                let row = &self.evaluator.world.rows[&key];
                let row = self.for_row(|read| read.scan_row(&key, row, true))?;
                self.push_row(&mut rows, row)?;
            }
            if linked {
                sort_rows(&mut rows, &mut self.fuel)?;
            }
            self.charge(rows.len())?;
            results.push(rows);
        } else if self
            .evaluator
            .mounted
            .is_some_and(|m| m.page_bound.is_some())
        {
            // A partial world is valid only for the proven candidate list.
            return Err(Refusal::Missing);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if results.is_empty()
            && end >= 2
            && demand[0].uses == 1
            && demand[1].uses == 1
            && demand[2].uses != 0
            && self.evaluator.slice_view == Some(id)
        {
            let start = self.mark();
            if let Some(rows) = self.indexed_slice(query, &params) {
                self.share();
                results.extend([vec![], vec![], rows]);
            } else {
                self.omitted_fuel = 0;
                self.rewind(start);
            }
        }
        let mut filtered: Option<Rows> = None;
        self.nodes = vec![[self.observation.clone(), self.shared.clone()]; results.len()];
        let mut lacking = std::collections::BTreeSet::new();
        for (i, node) in query
            .nodes
            .iter()
            .enumerate()
            .take(end + 1)
            .skip(results.len())
        {
            self.enter(node, i, &before)?;
            let usage = &demand[i];
            if self.evaluator.partial && usage.uses != 0 && self.lacks(node, &lacking) {
                if i == end {
                    return Err(Refusal::Refused);
                }
                lacking.insert(i);
                results.push(vec![self.missing_rows()]);
                continue;
            }
            // The first match depends on every row before it, also on those that
            // an earlier step rejected.
            let by_row = matches!(
                node.operator,
                Operator::Scan { .. }
                    | Operator::Project { first: false, .. }
                    | Operator::Lookup { .. }
                    | Operator::Filter { .. }
                    | Operator::Map { .. }
            );
            if !by_row && usage.uses != 0 {
                self.share();
            }
            let mut rows = if let Some(rows) = filtered.take() {
                rows
            } else if let Some((source, key)) = usage.fused.clone() {
                let Operator::Window { spec, .. } = &node.operator else {
                    unreachable!()
                };
                self.charge(2)?;
                self.window(&results[source], spec, &params, Some(key))?
            } else if usage.uses != 0 {
                self.charge(1)?;
                #[cfg(not(target_arch = "wasm32"))]
                if usage.uses == 1
                    && demand.get(i + 1).is_some_and(|node| node.uses != 0)
                    && let Operator::Scan { relation } = node.operator
                    && let Some(rows) =
                        self.indexed_filter(query, i, relation, usage.windowed, &params)
                {
                    // The lookup charges both nodes and the full scan output.
                    // The filter output still passes the graph's size checks.
                    results.push(Vec::new());
                    filtered = Some(rows);
                    continue;
                }
                #[cfg(not(target_arch = "wasm32"))]
                if i == 2 && sliced {
                    let mut rows = std::mem::take(&mut results[1]);
                    let spec = postings::slice(query).ok_or(Refusal::InvalidInput)?;
                    for row in &mut rows {
                        row.order = self.window_order(spec, row.id, row.order.clone(), &|_| {
                            Err(Refusal::InvalidInput)
                        })?;
                    }
                    self.charge(rows.len())?;
                    self.share();
                    results.push(rows);
                    continue;
                }
                self.node(
                    id,
                    query,
                    node,
                    &results,
                    &params,
                    #[cfg(not(target_arch = "wasm32"))]
                    if i == end { mask.reads.clone() } else { None },
                )?
            } else {
                Vec::new()
            };
            self.reasons(&node.operator, &mut rows)?;
            // A nested query can have read rows on their own. An applied function
            // has decided about that already.
            let applied = matches!(
                node.operator,
                Operator::Apply { .. } | Operator::ApplyWithArguments { .. }
            );
            if !by_row && !applied && usage.uses != 0 {
                self.share();
            }
            // Apply a provider-approved omission only at the requested edge.
            // In particular it must not pull older rows into a bounded window.
            if self.evaluator.plan.interface.listing_reads.get(&id) == Some(&NodeId(i as u32)) {
                self.charge(rows.len())?;
                let mut kept = Vec::new();
                for row in rows {
                    let key = row_key(&row.record)?;
                    // LABEL-41 keeps the private audit separate from the result.
                    if !self
                        .evaluator
                        .world
                        .listing_omissions
                        .contains_key(&(id, key.clone()))
                    {
                        kept.push(row)
                    }
                }
                rows = kept;
            }
            // A view returns rows, including when its caller will page them.
            // Only values assembled for another operation have an array bound.
            // Intermediate references can instead travel as a scan.
            let references = matches!(
                self.evaluator.plan.types[node.row_type.0 as usize],
                TypeDef::Reference {
                    kind: RefKind::RowRef { .. }
                }
            );
            // A scan feeding only the final one-to-one projection also
            // stays in rows. Neither operator builds a language array.
            let projected_scan = matches!(node.operator, Operator::Scan { .. })
                && usage.uses == 1
                && matches!(&query.nodes[end].operator,
                    Operator::Map { from, sub_key: None, .. }
                    | Operator::Project { from, filter: false, .. } if from.node.0 as usize == i);
            if i != end
                && !usage.windowed
                && rows.len() > MAX_ELEMENTS
                && !references
                && !projected_scan
            {
                return Err(self.bound(Limit::Elements, MAX_ELEMENTS as u64));
            }
            self.charge(rows.len())?;
            results.push(rows);
        }
        let mut cursors = Vec::new();
        #[cfg(not(target_arch = "wasm32"))]
        if !mask.fields.is_empty() {
            for row in results.last_mut().ok_or(Refusal::InvalidInput)? {
                let Value::Record(fields) = Rc::make_mut(&mut row.record.value) else {
                    return Err(Refusal::InvalidInput);
                };
                for key in &mask.fields {
                    fields.insert(*key, Datum::new(Value::Undefined, self.labels.public()));
                }
            }
        }
        let rows = results.pop().ok_or(Refusal::InvalidInput)?;
        if let Operator::Window { spec, .. } = &query.nodes[end].operator {
            for row in &rows {
                let QueryOrder::Tuple { keys, .. } = &*row.order else {
                    return Err(Refusal::InvalidInput);
                };
                let [fields @ .., input_order, _] = keys.as_slice() else {
                    return Err(Refusal::InvalidInput);
                };
                let mut values = PlanTable::new();
                for (key, part) in spec.order.iter().zip(fields) {
                    if let (OrderColumn::Field { field }, QueryOrder::Field { value, .. }) =
                        (&key.column, &**part)
                    {
                        values.insert(*field, value.clone());
                    }
                }
                cursors.push((
                    row.id,
                    QueryCursor {
                        id: row.id,
                        input_order: Rc::clone(input_order),
                        fields: values,
                    },
                ));
            }
        }
        Ok((rows, crate::table(cursors)))
    }

    /// Starts node `i`, which depends on what was read before the graph and on
    /// the nodes whose rows it takes. A list that only its function reads has
    /// a label of its own (LABEL-118).
    fn enter(&mut self, node: &QueryNode, i: usize, before: &[Observed; 2]) -> Result<(), Refusal> {
        self.seen = cfc::both(self.labels, &self.seen, &self.observation)?;
        if self.nodes.len() < i {
            let label = [self.observation.clone(), self.shared.clone()];
            self.nodes.push(label);
        }
        let mut label = before.clone();
        let mut result = Ok(());
        let mut depend = |edge: &QueryEdge| {
            for (part, of) in label.iter_mut().zip(&self.nodes[edge.node.0 as usize]) {
                match cfc::both(self.labels, part, of) {
                    Ok(both) => *part = both,
                    Err(refusal) => result = Err(refusal),
                }
            }
        };
        match &node.operator {
            Operator::Project { from, .. } => depend(from),
            // The list that the function gives has the label of what decided it.
            Operator::Apply { .. } | Operator::ApplyWithArguments { .. } => {}
            operator => operator.visit_inputs(depend),
        }
        result?;
        [self.observation, self.shared] = label;
        Ok(())
    }

    /// Keeps host reason scopes for verified consumers without explicit guard operands.
    fn scope_legacy_guards(&mut self, query: &QueryDef, demand: &[NodeUse]) -> Result<(), Refusal> {
        if self.unavailable.is_empty() {
            return Ok(());
        }
        let mut explicit = Vec::new();
        for (node, usage) in query.nodes.iter().zip(demand) {
            if usage.uses != 0
                && let Operator::ApplyWithArguments {
                    arguments,
                    function,
                    ..
                }
                | Operator::Project {
                    arguments,
                    function,
                    ..
                } = &node.operator
            {
                self.charge(arguments.len())?;
                // The function that the rows share gets the same arguments.
                let shared = QueryArgument::shared_function(arguments);
                for argument in arguments {
                    if let QueryArgument::GuardedParameter { id, path, .. } = argument {
                        for function in shared.iter().chain([function]) {
                            self.charge(path.len())?;
                            explicit.push((*function, *id, path.as_slice()));
                        }
                    }
                }
            }
        }
        self.charge(query.guards.len())?;
        let explicit: PlanKeys<_> = explicit.into_iter().collect();
        let legacy = query
            .guards
            .iter()
            .filter(|g| !explicit.contains(&(g.consumer, g.parameter, g.path.as_slice())))
            .map(|g| (g.parameter, g.path.as_slice()))
            .collect::<PlanKeys<_>>();
        self.unavailable
            .retain(|input| legacy.contains(&(input.parameter, input.path.as_slice())));
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn node(
        &mut self,
        id: QueryId,
        query: &QueryDef,
        node: &QueryNode,
        graph: &[Rows],
        params: &Params<'_>,
        #[cfg(not(target_arch = "wasm32"))] display_reads: Option<Rc<crate::runtime::DisplayReads>>,
    ) -> Result<Rows, Refusal> {
        let rows = |from: &QueryEdge| graph[from.node.0 as usize].as_slice();
        match &node.operator {
            Operator::Project { from, .. }
            | Operator::Lookup { from, .. }
            | Operator::Filter { from, .. }
            | Operator::Map { from, .. } => self.transform(
                &node.operator,
                rows(from),
                graph,
                params,
                #[cfg(not(target_arch = "wasm32"))]
                display_reads,
            ),
            Operator::FirstRows {
                from,
                key,
                compare,
                site,
            } => {
                let mut groups = crate::Positions::default();
                let mut output = Vec::<OutputRow>::new();
                for row in rows(from) {
                    self.charge(1)?;
                    let group = self.unary(*key, &row.record)?;
                    let id = self.derive(*site, &group, DerivedKey::Distinct)?;
                    let i = crate::position(&mut groups, id, output.len());
                    if i == output.len() {
                        // A singleton still contributes the label of the rank.
                        if let Some(compare) = compare {
                            let result = self
                                .function(*compare, vec![row.record.clone(), row.record.clone()])?;
                            self.observe(&result.label)?;
                        }
                        let record = if compare.is_some() {
                            row.record.clone()
                        } else {
                            group
                        };
                        self.push_row(
                            &mut output,
                            OutputRow {
                                existence: None,
                                id,
                                record,
                                order: if compare.is_some() {
                                    ordinal(i)
                                } else {
                                    row.order.clone()
                                },
                            },
                        )?;
                    } else if let Some(compare) = compare {
                        let result = self.function(
                            *compare,
                            vec![row.record.clone(), output[i].record.clone()],
                        )?;
                        self.observe(&result.label)?;
                        if crate::runtime::numeric::as_number(&result.value)
                            .map_err(|_| Refusal::InvalidInput)?
                            < 0.
                        {
                            output[i].record = row.record.clone();
                            output[i].existence = None;
                        }
                    } else {
                        self.equal_key(&mut output[i].record, &group)?;
                    }
                }
                if compare.is_none() {
                    for row in &mut output {
                        row.record = self.canonical_distinct(row.record.clone())?;
                    }
                }
                Ok(output)
            }
            Operator::Sort { from, compare } => {
                let input = rows(from);
                let sorted = crate::merge_order(self, input.len(), Self::charge, |read, i, j| {
                    let (a, b) = (&input[i].record, &input[j].record);
                    read.observe(&a.label)?;
                    read.observe(&b.label)?;
                    Ok(match (&*a.value, &*b.value) {
                        (_, Value::Undefined) => false,
                        (Value::Undefined, _) => true,
                        _ => {
                            let result = read.function(*compare, vec![a.clone(), b.clone()])?;
                            read.observe(&result.label)?;
                            crate::runtime::numeric::as_number(&result.value)
                                .map_err(|_| Refusal::InvalidInput)?
                                > 0.0
                        }
                    })
                })?;
                Ok(crate::map_vec(
                    sorted.into_iter().enumerate(),
                    |(i, source)| OutputRow {
                        order: ordinal(i),
                        ..input[source].clone()
                    },
                ))
            }
            op if self.evaluator.plan().member_scan(op).is_some() => {
                let args = self.evaluator.plan().member_scan(op).unwrap();
                let target = args
                    .first()
                    .map(|arg| self.argument(arg, params))
                    .transpose()?;
                if let Some(value) = &target {
                    self.value(value)?;
                }
                let list = self
                    .evaluator
                    .world
                    .space_members(
                        self.evaluator.session,
                        target.as_ref().map(|d| d.value.as_ref()),
                        self.labels,
                    )
                    .map_err(|_| Refusal::Refused)?;
                self.observe(&list.label)?;
                let members = list.for_plan(self.evaluator.plan(), node.row_type);
                self.charge(members.len())?;
                let mut rows = vec![];
                for (i, (id, record)) in members.enumerate() {
                    self.push_row(
                        &mut rows,
                        OutputRow {
                            existence: None,
                            id,
                            record,
                            order: ordinal(i),
                        },
                    )?;
                }
                Ok(rows)
            }
            Operator::Present { field } => self.present(
                field,
                matches!(
                    &self.evaluator.plan.types[node.row_type.0 as usize],
                    TypeDef::Record { fields } if fields.len() == 4
                ),
            ),
            Operator::Scan { relation } => self.scan(
                *relation,
                self.may_omit(NodeId(graph.len() as u32)),
                matches!(
                    self.evaluator.plan.types[node.row_type.0 as usize],
                    TypeDef::Reference {
                        kind: RefKind::RowRef { .. }
                    }
                ),
            ),
            Operator::Input { input, arguments } => {
                self.evaluator.world.withheld.read_input(input);
                if let Some(&owner) = self.evaluator.world.left_out.get(input) {
                    let list = self.evaluator.list_input(*input, self.labels)?;
                    let output = QueryOutput::array_rows(
                        self.evaluator.identity,
                        owner,
                        *input,
                        &list,
                        false,
                    )
                    .ok_or(Refusal::InvalidInput)?;
                    return self.bound_output(output);
                }
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(source) = self.evaluator.world.member_arrays.get(input) {
                    use crate::runtime::ArraySource;
                    let named;
                    let (handle, array, member) = match source {
                        ArraySource::Member(handle, interface, field, mark) => {
                            let world = self.evaluator.world;
                            let slot = (*handle, *interface, Some(*field));
                            let failed = || {
                                // A list that failed is the reason that its rows have.
                                let status = world.member_unavailable.get(&slot);
                                status.filter(|status| status.failed())
                            };
                            let array = world
                                .member_values
                                .get(&slot)
                                .or_else(failed)
                                .ok_or(Refusal::Refused)?;
                            let mut value = array.clone();
                            value.label = self
                                .labels
                                .observe(&array.label, mark)
                                .map_err(|_| Refusal::Refused)?;
                            named = value;
                            (*handle, &named, true)
                        }
                        ArraySource::Passed(handle, value) => (*handle, value, true),
                        ArraySource::Capture(parent, value) => (*parent, value, false),
                    };
                    self.known(array)?;
                    let declaration = &self.evaluator.plan.inputs[input];
                    if !self.meets_integrity(declaration.requires_integrity, array)? {
                        return Err(Refusal::Refused);
                    }
                    // The optional discriminator controls whether there can be rows.
                    let array = if matches!(
                        self.evaluator.plan.types[declaration.ty.0 as usize],
                        TypeDef::Optional { .. }
                    ) {
                        self.observe(&array.label)?;
                        match &*array.value {
                            Value::Some(value) => value,
                            Value::Undefined => return Ok(vec![]),
                            // The list is required where the instance is
                            // optional.
                            Value::Array(_) if member => array,
                            _ => return Err(Refusal::InvalidInput),
                        }
                    } else {
                        array
                    };
                    let output = QueryOutput::array_rows(
                        self.evaluator.identity,
                        handle,
                        *input,
                        array,
                        member,
                    )
                    .ok_or(Refusal::InvalidInput)?;
                    return self.bound_output(output);
                }
                if arguments.is_empty() && self.evaluator.bindings.contains_key(input) {
                    return self.binding(*input);
                }
                #[cfg(any(feature = "server", not(target_arch = "wasm32")))]
                if arguments.is_empty() && self.evaluator.plan.inputs[input].wish.is_some() {
                    let output =
                        self.evaluator
                            .wish_rows(*input, self.labels)
                            .inspect_err(|_| {
                                self.counts.refused_wish = Some(*input);
                            })?;
                    return self.bound_output(output);
                }
                let mut values = PlanTable::new();
                for (id, argument) in arguments {
                    let value = self.argument(argument, params)?;
                    self.value(&value)?;
                    values.insert(*id, value);
                }
                let provider = self.evaluator.query_bindings.ok_or(Refusal::Missing)?;
                self.bound_output(provider.input(*input, &values)?)
            }
            Operator::PointRead {
                relation,
                reference,
            } => {
                let key = self.argument(reference, params)?;
                let row = self.lookup(&key, Some(*relation))?;
                Ok(self.point(row_key(&key)?.id, row))
            }
            Operator::CollectionPointRead {
                collection,
                reference,
            } => {
                let key = self.argument(reference, params)?;
                self.value(&key)?;
                if let CollectionSource::Relation { relation } = collection {
                    let id = row_key(&key)?.id;
                    let row = self.lookup(&key, Some(*relation))?;
                    return Ok(self.point(id, row));
                }
                self.counts.lookups += 1;
                let id = row_key(&key)?.id;
                let collection = match collection {
                    CollectionSource::Binding { input } => self.binding(*input)?,
                    CollectionSource::Query { query } => self.query(*query, &[])?.0,
                    CollectionSource::Field { field } => {
                        let provider = self.evaluator.query_bindings.ok_or(Refusal::Missing)?;
                        self.bound_output(provider.collection_point(field, &key)?)?
                    }
                    CollectionSource::Relation { .. } => unreachable!("direct point read"),
                };
                Ok(self.point(id, collection.into_iter().find(|row| row.id == id)))
            }
            Operator::Join {
                left,
                right,
                on,
                kind,
                site,
            } => self.join(rows(left), rows(right), right.row_type, on, kind, *site),
            Operator::Group {
                from,
                key,
                aggregates,
                site,
            } => self.group(rows(from), *key, aggregates, (*site, node.row_type)),
            Operator::Distinct { from, key, site } => {
                self.distinct(rows(from), *key, *site, node.row_type)
            }
            Operator::Window { from, spec } => self.window(rows(from), spec, params, None),
            Operator::Union { sources } => {
                let mut output = Vec::new();
                let listing = self
                    .evaluator
                    .plan
                    .interface
                    .listing_reads
                    .get(&id)
                    .copied();
                let mut seen = crate::runtime::Seen::default();
                let mut branch = 0;
                for input in union_inputs(&query.nodes, sources, listing) {
                    self.charge(1)?;
                    let Some(from) = input else { continue };
                    let index = branch;
                    branch += 1;
                    let position = ordinal(index);
                    self.charge(rows(from).len())?;
                    for row in rows(from) {
                        self.push_row(
                            &mut output,
                            OutputRow {
                                existence: None,
                                id: if seen.insert(row.id) {
                                    row.id
                                } else {
                                    commonfabric_core_ir::identity::union_duplicate(
                                        self.evaluator.identity,
                                        graph.len(),
                                        row.id,
                                        index,
                                    )
                                },
                                order: ascending(position.clone(), row.order.clone()),
                                record: row.record.clone(),
                            },
                        )?;
                    }
                }
                Ok(output)
            }
            Operator::Apply { sources, function } => {
                let before = self.shared.clone();
                let counted = reads_only_length(self.evaluator.plan, *function, sources);
                let (args, inputs) = self.query_arrays(*function, sources, graph, counted)?;
                let (result, _) = self.call_observed(*function, args, &[], inputs)?;
                let mut site = self.evaluator.plan().header.lineage.0;
                let ordinal = (graph.len() as u32).to_le_bytes();
                for (index, byte) in id.0.to_le_bytes().into_iter().chain(ordinal).enumerate() {
                    site[index] ^= byte;
                }
                self.applied_rows(*function, result, before, SiteId(site), false)
            }
            Operator::ApplyWithArguments {
                sources,
                arguments,
                function,
                site,
            } => {
                let before = self.shared.clone();
                let counted = reads_only_length(self.evaluator.plan, *function, sources);
                let (mut args, inputs) = self.query_arrays(*function, sources, graph, counted)?;
                let guarded = self.append_arguments(&mut args, arguments, params)?;
                let (result, _) = self.call_observed(*function, args, &guarded, inputs)?;
                self.applied_rows(*function, result, before, *site, true)
            }
            Operator::IndexedSearch {
                sources,
                target,
                function,
                ..
            } => self.indexed_search(query, graph, params, sources, target, *function),
            Operator::RecomputedSearch {
                from,
                target,
                function,
                direction,
            } => self.recomputed_search(graph, params, from, target, *function, direction),
            Operator::TextSearch {
                from,
                index,
                text,
                mode,
                prefix,
            } => {
                let text = self.argument(text, params)?;
                self.text_search(
                    rows(from),
                    search::index(query, from, *index, self.evaluator.plan())?,
                    &text,
                    mode,
                    *prefix,
                )
            }
            Operator::Nearest {
                from,
                index,
                target,
            } => {
                let target = self.argument(target, params)?;
                self.nearest(
                    rows(from),
                    search::index(query, from, *index, self.evaluator.plan())?,
                    &target,
                )
            }
            Operator::PerRow { from, .. }
            | Operator::PerRowRef { from, .. }
            | Operator::Members { from, .. } => {
                let provider = self.evaluator.query_bindings.ok_or(Refusal::Missing)?;
                self.bound_output(provider.project(&node.operator, rows(from))?)
            }
        }
    }

    /// Preserves input order and identity unless a map expands a row.
    /// Project arguments belong to the operator, even for an empty input.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn transform(
        &mut self,
        operator: &Operator,
        input: &[OutputRow],
        graph: &[Rows],
        params: &Params<'_>,
        #[cfg(not(target_arch = "wasm32"))] display_reads: Option<Rc<crate::runtime::DisplayReads>>,
    ) -> Result<Rows, Refusal> {
        let mut output = Vec::new();
        let mut before = self.shared.clone();
        let (args, mut checked, inputs) = match operator {
            Operator::Project {
                function,
                sources,
                arguments,
                ..
            } => {
                // The shared values can read the elements that this function
                // leaves out.
                let (mut args, mut inputs) = self.query_arrays(*function, sources, graph, false)?;
                let (fixed, shared) = QueryArgument::split_shared(arguments);
                let mut guarded = self.append_arguments(&mut args, fixed, params)?;
                if !input.is_empty() && !shared.is_empty() {
                    self.append_shared(&mut args, shared, &mut guarded, &mut inputs)?;
                    before = self.shared.clone();
                }
                #[cfg(not(target_arch = "wasm32"))]
                let inputs = if input.len() > 1
                    && !args.is_empty()
                    && inputs.scans.is_empty()
                    && self.counts.observations.is_none()
                    && self.evaluator.derivations.is_none()
                    && self.unavailable.is_empty()
                {
                    let block = &self.evaluator.plan().functions[function.0 as usize].body;
                    QueryInputs {
                        projection: crate::runtime::Projection::for_block(block),
                        ..inputs
                    }
                } else {
                    inputs
                };
                (args, guarded, inputs)
            }
            _ => (Vec::new(), Vec::new(), QueryInputs::default()),
        };
        #[cfg(not(target_arch = "wasm32"))]
        let inputs = QueryInputs {
            display_reads,
            ..inputs
        };
        let first = matches!(operator, Operator::Project { first: true, .. });
        // Such a function decides what a row shows, and not that it is there.
        let shows = matches!(
            operator,
            Operator::Project {
                filter: false,
                first: false,
                ..
            }
        );
        for row in input {
            let start = output.len();
            self.for_answer(row, first, |read| {
                read.transform_row(operator, row, (&args, &checked, &inputs), &mut output)?;
                for shown in &mut output[start..] {
                    shown.depend(read.labels, &read.shared)?;
                    let mut because = before.clone();
                    if !shows {
                        cfc::depend(read.labels, &mut because, &shown.record.label)?;
                    } else if let Some(reached) = &read.reached {
                        cfc::depend(read.labels, &mut because, reached)?;
                    }
                    shown.existence = Some(row.existence().clone());
                    shown.because(read.labels, &because)?;
                }
                Ok(())
            })?;
            // Only the row changes after the first call. Checking a large
            // array again would cost its length for every row.
            if checked.len() != args.len() {
                checked = (0..args.len()).collect();
            }
            if first && !output.is_empty() {
                break;
            }
        }
        Ok(output)
    }

    /// Has a step answer for one row. Later rows depend on the answer only if the
    /// step looks for the `first` match.
    fn for_answer<T>(
        &mut self,
        row: &OutputRow,
        first: bool,
        answer: impl FnOnce(&mut Self) -> Result<T, Refusal>,
    ) -> Result<T, Refusal> {
        let shared = self.shared.clone();
        // The row is here because of what its label covers, even if the
        // function does not read it.
        self.depend(&row.record.label)?;
        let result = answer(self)?;
        self.answers = cfc::both(self.labels, &self.answers, &self.shared)?;
        if !first {
            self.shared = shared;
        }
        Ok(result)
    }

    /// Gives the rows of a step their reason, however the step found them. One that
    /// can leave a row out, or fail and leave no row at all, leaves each row because
    /// of all its answers (LABEL-119).
    fn reasons(&mut self, operator: &Operator, rows: &mut [OutputRow]) -> Result<(), Refusal> {
        let answers = std::mem::take(&mut self.answers);
        if matches!(
            operator,
            Operator::Filter { .. }
                | Operator::Map {
                    sub_key: Some(_),
                    ..
                }
                | Operator::Project { filter: true, .. }
        ) {
            for row in rows {
                row.because(self.labels, &answers)?;
            }
        }
        Ok(())
    }

    /// Appends the rows that `operator` makes from one input row.
    fn transform_row(
        &mut self,
        operator: &Operator,
        row: &OutputRow,
        (args, guarded, inputs): (&[Datum], &[usize], &QueryInputs),
        output: &mut Rows,
    ) -> Result<(), Refusal> {
        let record = match operator {
            Operator::Project {
                function, filter, ..
            } => {
                let Some(record) =
                    self.project_row(*function, args, guarded, *filter, row, inputs.clone())?
                else {
                    return Ok(());
                };
                record
            }
            Operator::Lookup { field, .. } => {
                self.lookup(row.field(*field)?, None)?
                    .unwrap_or_else(|| self.no_match(row.id))
                    .record
            }
            Operator::Filter { predicate, .. } => {
                if !self.predicate(*predicate, row)? {
                    return Ok(());
                }
                row.record.clone()
            }
            Operator::Map {
                function, sub_key, ..
            } => {
                let (record, _) =
                    self.call_row(*function, vec![row.record.clone()], &[], inputs.clone())?;
                if let Some(key) = sub_key {
                    self.known(&record)?;
                    let items = self.array_items(&record)?;
                    for (index, item) in items.iter().enumerate() {
                        let value = self.unary(key.key, item)?;
                        let id = self.derive(key.site, &value, DerivedKey::SubKey(row.id))?;
                        self.push_row(
                            output,
                            OutputRow {
                                existence: None,
                                id,
                                record: item.clone(),
                                order: ascending(row.order.clone(), ordinal(index)),
                            },
                        )?;
                    }
                    return Ok(());
                }
                record
            }
            _ => unreachable!("Row transformation"),
        };
        self.push_row(
            output,
            OutputRow {
                existence: None,
                id: row.id,
                order: row.order.clone(),
                record,
            },
        )
    }

    /// Observes the array shape and charges for visiting every element.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn array_items<'a>(&mut self, result: &'a Datum) -> Result<&'a [Datum], Refusal> {
        self.observe(&result.label)?;
        let Value::Array(items) = &*result.value else {
            return Err(Refusal::InvalidInput);
        };
        self.charge(items.len())?;
        Ok(items)
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn project_row(
        &mut self,
        function: FunctionId,
        args: &[Datum],
        guarded: &[usize],
        filter: bool,
        row: &OutputRow,
        inputs: QueryInputs,
    ) -> Result<Option<Datum>, Refusal> {
        self.charge(args.len() + 1)?;
        let mut bound = args.to_vec();
        bound.push(row.record.clone());
        let (result, _) = self.call_row(function, bound, guarded, inputs)?;
        let record = if filter {
            self.known(&result)?;
            self.observe(&result.label)?;
            match *result.value {
                Value::Bool(false) => return Ok(None),
                Value::Bool(true) => row.record.clone(),
                _ => return Err(Refusal::InvalidInput),
            }
        } else {
            result
        };
        Ok(Some(record))
    }

    /// Preserves the two positional identity schemes for untraced apply output.
    /// `before` is what this node depended on before it called the function.
    fn applied_rows(
        &mut self,
        function: FunctionId,
        result: Datum,
        mut before: Observed,
        site: SiteId,
        distinct: bool,
    ) -> Result<Rows, Refusal> {
        let items = self.array_items(&result)?;
        let mut rows = crate::map_vec(items.iter().enumerate(), |(index, record)| {
            let key = commonfabric_core_ir::identity::IdentityKey::Integer(index as i64);
            let from = if distinct {
                Derivation::Distinct(key)
            } else {
                Derivation::SubKey {
                    input: Id::from_bytes([0; 32]),
                    key,
                }
            };
            OutputRow {
                existence: None,
                id: mint(self.evaluator.identity, &Cause::Derived { site, from }),
                record: record.clone(),
                order: ordinal(index),
            }
        });
        // Such a function decides what its rows show, and not that they are
        // there. A page is the one row of such a function.
        let body = &self.evaluator.plan().functions[function.0 as usize].body;
        if body.returns_new_array() {
            if let Some(reached) = &self.reached {
                cfc::depend(self.labels, &mut before, reached)?;
            }
            let existence = self.labels.computed(&before);
            for row in &mut rows {
                row.depend(self.labels, &self.shared)?;
                row.existence = Some(existence.clone());
            }
            self.shared = before;
        } else {
            self.share();
        }
        Ok(rows)
    }

    /// Whether `node` needs rows that a partial world does not have. A function
    /// over whole arrays runs all the same, because it can use the others.
    fn lacks(&self, node: &QueryNode, lacking: &std::collections::BTreeSet<usize>) -> bool {
        match &node.operator {
            Operator::Scan { relation } => !self.evaluator.world.existence.contains_key(relation),
            Operator::Present { field } => !self
                .evaluator
                .world
                .field_labels
                .contains_key(&(field.relation, field.field)),
            Operator::Apply { .. } | Operator::ApplyWithArguments { .. } => false,
            operator => {
                let mut lacks = false;
                operator.visit_inputs(|edge| lacks |= lacking.contains(&(edge.node.0 as usize)));
                lacks
            }
        }
    }

    /// Stands for the rows of a relation that a partial world does not have.
    fn missing_rows(&self) -> OutputRow {
        let reason = Value::Reason(UnavailableReason::Error);
        OutputRow {
            existence: None,
            id: Id::from_bytes([0; 32]),
            record: Datum::new(reason, self.labels.public()),
            order: Rc::new(QueryOrder::Ordinal(0)),
        }
    }

    /// Passes large relation inputs as ordered keys. The parameter's array
    /// shape and each reference are checked before entering the machine.
    /// A `counted` input holds only the number of its rows.
    fn query_arrays(
        &mut self,
        function: FunctionId,
        sources: &[QueryEdge],
        graph: &[Rows],
        counted: bool,
    ) -> Result<(Vec<Datum>, QueryInputs), Refusal> {
        let mut inputs = QueryInputs::default();
        let mut bytes = 0usize;
        self.charge(sources.len())?;
        let mut args = Vec::with_capacity(sources.len());
        for source in sources {
            let rows = &graph[source.node.0 as usize];
            self.charge(rows.len())?;
            // Each expression that uses the missing array fails by itself.
            if self.evaluator.partial
                && let [row] = &rows[..]
                && row.record.failed()
            {
                args.push(row.record.clone());
                continue;
            }
            let [label, _] = &self.nodes[source.node.0 as usize];
            let label = self.labels.computed(label);
            if counted {
                inputs.scans.push((args.len(), ScanRows::Count(rows.len())));
                args.push(Datum::new(Value::Array(Vec::new()), label));
                continue;
            }
            bytes = bytes.saturating_add(rows.len().saturating_mul(128));
            if bytes > MAX_VALUE_BYTES {
                return Err(self.bound(Limit::ValueBytes, MAX_VALUE_BYTES as u64));
            }
            let items = if rows.len() > MAX_ELEMENTS {
                let plan = self.evaluator.plan();
                let ty = plan.functions[function.0 as usize].body.parameters[args.len()];
                let TypeDef::Array { element } = plan.types[ty.0 as usize] else {
                    return Err(Refusal::InvalidInput);
                };
                if rows.len() >= super::types::MAX_INPUT_NODES {
                    return Err(self.bound(Limit::Rows, super::types::MAX_INPUT_NODES as u64));
                }
                let keys = try_map(rows, |row| {
                    super::types::check_bound(
                        plan,
                        element,
                        &row.record,
                        Some(self.evaluator.world),
                        false,
                    )?;
                    Ok((row_key(&row.record)?.clone(), row.record.label.clone()))
                })?;
                inputs
                    .scans
                    .push((args.len(), ScanRows::Keys(Rc::new(keys))));
                Vec::new()
            } else {
                crate::map_vec(rows, |row| row.record.clone())
            };
            args.push(Datum::new(Value::Array(items), label));
        }
        Ok((args, inputs))
    }

    /// Records guarded argument positions after the leading source arrays.
    fn append_arguments(
        &mut self,
        args: &mut Vec<Datum>,
        arguments: &[QueryArgument],
        params: &Params<'_>,
    ) -> Result<Vec<usize>, Refusal> {
        let mut guarded = Vec::new();
        for argument in arguments {
            let mut value = self.argument(argument, params)?;
            if let QueryArgument::GuardedParameter { id, path, .. } = argument {
                guarded.push(args.len());
                if self.untested(*id, path, &value, arguments, params) {
                    value = Datum::new(Value::Reason(UnavailableReason::Error), value.label);
                }
            }
            args.push(value);
        }
        Ok(guarded)
    }

    /// Whether `value` is the reason of a missing input that another stage of the
    /// view tests, but not the function with these `arguments`. The function then
    /// goes on without the value, as a view does without a wish that it does not
    /// test. A test of a value also covers the fields inside it.
    fn untested(
        &self,
        id: ParameterId,
        path: &[FieldId],
        value: &Datum,
        arguments: &[QueryArgument],
        params: &Params<'_>,
    ) -> bool {
        let source = |id| params.get(id).map(|(parameter, _)| &parameter.source);
        self.evaluator.isolated
            && matches!(*value.value, Value::Reason(_))
            && !arguments.iter().any(|argument| {
                matches!(argument, QueryArgument::GuardedParameter { id: test, path: tested, available: true }
                    if source(test) == source(&id) && path.starts_with(tested))
            })
    }

    /// Calculates the values that every row of a projection reads. Each keeps
    /// the label it would have in the row's own function. A projection without
    /// rows skips this, so it observes nothing on their behalf.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn append_shared(
        &mut self,
        args: &mut Vec<Datum>,
        shared: &[QueryArgument],
        checked: &mut Vec<usize>,
        inputs: &mut QueryInputs,
    ) -> Result<(), Refusal> {
        let Some(QueryArgument::Shared { function, .. }) = shared.first() else {
            return Ok(());
        };
        let handed = crate::runtime::Handed::default();
        let calculation = QueryInputs {
            handed: Some(handed.clone()),
            ..inputs.clone()
        };
        // Each value has the label of what it was computed from. The label of a
        // row says that it is there.
        self.for_row(|read| {
            read.shared = read.before.clone();
            read.call_observed(*function, args.clone(), checked, calculation)
        })?;
        let (values, reached) = handed.0.take();
        if let Some(label) = &reached {
            // Without these values there are no rows.
            self.depend(label)?;
        }
        for argument in shared {
            let QueryArgument::Shared { field, .. } = argument else {
                return Err(Refusal::InvalidInput);
            };
            let value = values.get(*field as usize).ok_or(Refusal::InvalidInput)?;
            let (mut value, rows) = value.clone();
            if let Some(label) = &reached {
                value.label = cfc::observe(self.labels, &value.label, label)?;
            }
            inputs.scans.extend(rows.map(|rows| (args.len(), rows)));
            // The verifier fixed the type that this function returns.
            checked.push(args.len());
            args.push(value);
        }
        Ok(())
    }

    fn bound_output(&mut self, output: QueryOutput) -> Result<Rows, Refusal> {
        self.observe(&output.existence)?;
        self.observe_rows(&output.rows)?;
        Ok(output.rows)
    }

    fn binding(&mut self, input: InputId) -> Result<Rows, Refusal> {
        let rows = self
            .evaluator
            .bindings
            .get(&input)
            .ok_or(Refusal::Missing)?;
        self.observe_rows(rows)?;
        Ok(rows.clone())
    }

    fn observe_rows(&mut self, rows: &[OutputRow]) -> Result<(), Refusal> {
        self.charge(rows.len())?;
        for row in rows {
            self.observe(&row.record.label)?;
        }
        Ok(())
    }

    fn existence(&mut self, relation: RelationId) -> Result<(), Refusal> {
        let label = cfc::membership(self.evaluator.world, relation, self.labels)?;
        self.observe(&label)
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn present(&mut self, field: &FieldUse, numbered: bool) -> Result<Rows, Refusal> {
        let world = self.evaluator.world;
        let label = world
            .field_labels
            .get(&(field.relation, field.field))
            .ok_or(Refusal::Refused)?;
        self.observe(label)?;
        let mut rows = Vec::new();
        let viewer = self
            .evaluator
            .session
            .parameter(&ParameterSource::Viewer, self.labels);
        let mut entry = |number: u64, principal: Text, value: &Datum| -> Result<(), Refusal> {
            self.charge(1)?;
            let mut bytes = [0; 32];
            bytes[24..].copy_from_slice(&number.to_be_bytes());
            let id = Id::from_bytes(bytes);
            let mut fields: PlanTable<_, _> = [
                (0, Datum::new(Value::Bool(number == 0), label.clone())),
                (1, Datum::new(Value::Principal(principal), label.clone())),
                (2, value.clone()),
            ]
            .into();
            if numbered {
                fields.insert(
                    3,
                    Datum::new(Value::Number(Number::new(number as f64)), label.clone()),
                );
            }
            self.push_row(
                &mut rows,
                OutputRow {
                    existence: None,
                    id,
                    record: Datum::new(Value::Record(fields), label.clone()),
                    order: Rc::new(QueryOrder::Scan {
                        occurrence: None,
                        id,
                    }),
                },
            )
        };
        if let Some(value) = world.own_presence(field)
            && let Some(viewer) = viewer
            && let Value::Principal(principal) = &*viewer.value
        {
            let inner = match &*value.value {
                Value::Some(v) => v,
                _ => value,
            };
            entry(0, principal.clone(), inner)?;
        }
        if let Some(remote) = world.presence.get(field) {
            for (&number, (principal, value)) in remote {
                entry(number, principal.clone(), value)?;
            }
        }
        Ok(rows)
    }

    /// Reports whether this source may leave out the rows its reader may not see.
    /// A listing names the edge that omits. A scan ahead of that edge stays strict,
    /// because its window would otherwise fill up with older rows.
    fn may_omit(&self, source: NodeId) -> bool {
        let plan = self.evaluator.plan();
        self.queries.last().is_some_and(|id| {
            plan.queries[id].row_set_mode == RowSetMode::Skip
                && plan
                    .interface
                    .listing_reads
                    .get(id)
                    .is_none_or(|edge| *edge == source)
        })
    }

    fn scan(
        &mut self,
        relation: RelationId,
        skip: bool,
        references: bool,
    ) -> Result<Rows, Refusal> {
        if skip {
            if !self.evaluator.plan().relations[&relation].allow_skip {
                return Err(Refusal::Refused);
            }
            self.observe(
                self.evaluator
                    .world
                    .existence
                    .get(&relation)
                    .ok_or(Refusal::Refused)?,
            )?;
        } else {
            self.existence(relation)?;
        }
        if let Some(trace) = &mut self.counts.observations {
            trace.scans.insert(relation);
        }
        let mut output = Vec::new();
        let world = self.evaluator.world;
        for (key, row) in world
            .rows
            .range(RowKey::start(relation)..)
            .take_while(|(key, _)| key.relation == relation)
        {
            if !self.evaluator.in_scope(key) {
                continue;
            }
            self.counts.rows_scanned += 1;
            self.charge(1)?;
            if skip {
                let before = self.observation.clone();
                let denied = self.counts.clearance_denied;
                match self.for_row(|read| read.scan_row(key, row, references)) {
                    Ok(item)
                        if cfc::readable(
                            &item.record,
                            self.evaluator.session.clearance(),
                            self.labels,
                        )
                        .map_err(|_| Refusal::Refused)? =>
                    {
                        self.push_row(&mut output, item)?;
                    }
                    Err(Refusal::Refused) if self.counts.unavailable.is_some() => {
                        if self
                            .counts
                            .unavailable
                            .as_ref()
                            .is_some_and(|r| r.reason == crate::availability::Reason::Refused)
                        {
                            self.counts.unavailable = None;
                            self.observation = before;
                            self.counts.clearance_denied = denied;
                            self.evaluator.audit.ok_or(Refusal::Refused)?(key)?;
                        } else {
                            return Err(Refusal::Refused);
                        }
                    }
                    Ok(_) | Err(Refusal::Refused) => {
                        self.observation = before;
                        // A later failure must not show that a row was left out.
                        self.counts.clearance_denied = denied;
                        self.evaluator.audit.ok_or(Refusal::Refused)?(key)?;
                    }
                    Err(error) => return Err(error),
                }
            } else {
                let next = self.for_row(|read| read.scan_row(key, row, references))?;
                self.push_row(&mut output, next)?;
            }
        }
        sort_rows(&mut output, &mut self.fuel)?;
        Ok(output)
    }

    /// Runs `read` for one row. What it reads is part of this row's label and
    /// of the whole result's, and of no other row's.
    fn for_row<T>(
        &mut self,
        read: impl FnOnce(&mut Self) -> Result<T, Refusal>,
    ) -> Result<T, Refusal> {
        let shared = self.shared.clone();
        let result = read(self);
        self.shared = shared;
        result
    }

    fn scan_row(
        &mut self,
        key: &RowKey,
        row: &crate::Row,
        references: bool,
    ) -> Result<OutputRow, Refusal> {
        self.observe(&row.existence)?;
        let occurrence = self.evaluator.world.row_order.get(key);
        if let Some((_, label)) = occurrence {
            self.observe(label)?;
        }
        let value = if references {
            Value::Reference(Reference::Row(key.clone()))
        } else {
            self.row_fields(key, row)?
        };
        Ok(OutputRow {
            existence: None,
            id: key.id,
            record: Datum::new(value, self.computed_shared()),
            order: Rc::new(QueryOrder::Scan {
                occurrence: occurrence.map(|x| x.0),
                id: key.id,
            }),
        })
    }

    fn row_fields(&mut self, key: &RowKey, row: &crate::Row) -> Result<Value, Refusal> {
        let definition = self
            .evaluator
            .plan()
            .relations
            .get(&key.relation)
            .ok_or(Refusal::InvalidInput)?;
        let mut fields = PlanTable::new();
        for (field, column) in &definition.fields {
            self.charge(1)?;
            let stored = row.fields.get(field);
            let place = FieldUse {
                relation: key.relation,
                field: *field,
            };
            if self.evaluator.isolated && cfc::lost(self.evaluator.plan(), place, stored) {
                let slot = (key.relation, *field);
                let label = self.evaluator.world.field_labels.get(&slot);
                let mut label = label.ok_or(Refusal::Refused)?.clone();
                if let Some(absence) = stored {
                    let joined = self.labels.join_ids(&label, &absence.label);
                    label = joined.map_err(|_| Refusal::Refused)?;
                }
                fields.insert(
                    field.0,
                    Datum::new(Value::Reason(UnavailableReason::Error), label),
                );
                continue;
            }
            let value = cfc::project_field(
                self.evaluator.world,
                (key.relation, *field),
                &column.ty,
                stored,
                self.labels,
            )?;
            let mut remaining = self.fuel.remaining();
            let reason = crate::availability::nested(&value, self.labels, &mut remaining, 0)
                .map_err(|error| {
                    use crate::availability::TraversalError;
                    match error {
                        TraversalError::Depth => self.bound(
                            Limit::ValueDepth,
                            commonfabric_core_oplib::collections::MAX_DEPTH as u64,
                        ),
                        TraversalError::Fuel => self.out_of_fuel(),
                        TraversalError::Policy => Refusal::Refused,
                    }
                })?;
            self.charge((self.fuel.remaining() - remaining).saturating_sub(1) as usize)?;
            if let Some(reason) = reason {
                self.counts.unavailable = crate::availability::Unavailable::first(
                    self.counts.unavailable.take().into_iter().chain([reason]),
                );
            }
            fields.insert(field.0, value);
        }
        if self.counts.unavailable.is_some() {
            return Err(Refusal::Refused);
        }
        if let Some(trace) = &mut self.counts.observations {
            for (field, value) in &fields {
                trace
                    .fields
                    .insert((key.clone(), FieldId(*field)), value.clone());
            }
        }
        Ok(Value::Record(fields))
    }

    /// Point reads always contribute one row, including a labeled miss.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn point(&self, id: Id, row: Option<OutputRow>) -> Rows {
        vec![row.unwrap_or_else(|| self.no_match(id))]
    }

    fn no_match(&self, id: Id) -> OutputRow {
        OutputRow {
            existence: None,
            id,
            record: Datum::new(Value::Undefined, self.computed_shared()),
            order: Rc::new(QueryOrder::Identity(id)),
        }
    }

    fn lookup(
        &mut self,
        value: &Datum,
        relation: Option<RelationId>,
    ) -> Result<Option<OutputRow>, Refusal> {
        self.value(value)?;
        if *value.value == Value::Undefined {
            return Ok(None);
        }
        self.charge(1)?;
        self.counts.lookups += 1;
        let key = row_key(value)?;
        if let Some(trace) = &mut self.counts.observations {
            trace.rows.insert(key.clone());
        }
        // A row that this reader may not know of gives no match, under the label
        // of a row that is gone (DATA-15).
        let world = self.evaluator.world;
        let relation = relation.unwrap_or(key.relation);
        let label = cfc::membership_bound(world, relation, self.labels)?;
        self.observe(&label)?;
        // A point read of one collection cannot match a row of another,
        // even when the collections have the same row type (LABEL-80).
        if relation != key.relation || !self.evaluator.in_scope(key) {
            return Ok(None);
        }
        if let Some(tombstone) = world.tombstones.get(key) {
            self.observe(tombstone)?;
            return Ok(None);
        }
        if world.omitted.contains_key(key) {
            return Ok(None);
        }
        let row = match world.lookup_reference(self.evaluator.session, key) {
            Ok(Some(row)) => row,
            Ok(None) => return Ok(None),
            Err(label) => {
                self.observe(label)?;
                let reason = Value::Reason(UnavailableReason::Syncing);
                return Ok(Some(OutputRow {
                    record: Datum::new(reason, self.computed_shared()),
                    ..self.no_match(key.id)
                }));
            }
        };
        let reader = self.evaluator.session.clearance();
        if !self
            .labels
            .can_access_id(reader, &row.existence)
            .map_err(|_| Refusal::Refused)?
        {
            return Ok(None);
        }
        self.scan_row(key, row, false).map(Some)
    }

    fn argument(
        &mut self,
        argument: &QueryArgument,
        params: &Params<'_>,
    ) -> Result<Datum, Refusal> {
        match argument {
            QueryArgument::Parameter { id } => self.parameter(*id, params),
            QueryArgument::GuardedParameter { id, path, .. } => {
                self.guarded_parameter(*id, path, params)
            }
            QueryArgument::Constant { id } => self
                .evaluator
                .constant_with_label(*id, &self.computed_shared()),
            QueryArgument::Compute { function } => self.function(*function, Vec::new()),
            QueryArgument::ComputeWithParameter { id, function } => {
                let value = self.parameter(*id, params)?;
                self.function(*function, vec![value])
            }
            QueryArgument::Column { .. } | QueryArgument::Shared { .. } => {
                Err(Refusal::InvalidInput)
            }
        }
    }

    fn parameter(&mut self, id: ParameterId, params: &Params<'_>) -> Result<Datum, Refusal> {
        let (declaration, value) = params.get(&id).ok_or(Refusal::InvalidInput)?;
        let failed = self.evaluator.isolated && value.failed();
        if self.evaluator.world.reasons.contains_key(&id)
            || !failed && !self.meets_integrity(self.parameter_integrity(declaration)?, value)?
        {
            return Err(Refusal::Refused);
        }
        Ok(value.clone())
    }

    fn parameter_integrity(&self, declaration: &Parameter) -> Result<Option<PolicyId>, Refusal> {
        let ParameterSource::Input { input } = declaration.source else {
            return Ok(None);
        };
        // An input the page leaves out reads as the part's own default or
        // as absent. Neither needs evidence or gives any (§8.10.3.1).
        // SPEC-PENDING https://github.com/commonfabric/specs/pull/176
        if self.evaluator.world.left_out.contains_key(&input) {
            return Ok(None);
        }
        if self.evaluator.plan.inputs[&input].wish.is_some()
            && !self.evaluator.world.inputs.contains_key(&input)
        {
            return Ok(None);
        }
        Ok(self
            .evaluator
            .plan()
            .inputs
            .get(&input)
            .ok_or(Refusal::InvalidInput)?
            .requires_integrity)
    }

    fn meets_integrity(
        &mut self,
        requirement: Option<PolicyId>,
        value: &Datum,
    ) -> Result<bool, Refusal> {
        let Some(requirement) = requirement else {
            return Ok(true);
        };
        let floor = self
            .evaluator
            .world
            .integrity
            .get(&requirement)
            .ok_or(Refusal::Refused)?;
        self.observe(&value.label)?;
        self.labels
            .satisfies_integrity_id(floor, &value.label)
            .map_err(|_| Refusal::Refused)
    }

    fn guarded_integrity(
        &mut self,
        requirement: Option<PolicyId>,
        value: Datum,
    ) -> Result<Datum, Refusal> {
        if self.meets_integrity(requirement, &value)? {
            Ok(value)
        } else {
            Ok(Datum::new(
                Value::Reason(UnavailableReason::Refused),
                self.computed_shared(),
            ))
        }
    }

    /// Projects the verified path and passes its unavailable reason to the consumer.
    fn guarded_parameter(
        &mut self,
        id: ParameterId,
        path: &[FieldId],
        params: &Params<'_>,
    ) -> Result<Datum, Refusal> {
        let (declaration, value) = params.get(&id).ok_or(Refusal::InvalidInput)?;
        let mut ty = declaration.ty;
        let mut value = match self.evaluator.world.reasons.get(&id) {
            Some(reason) => reason.clone(),
            None => {
                self.guarded_integrity(self.parameter_integrity(declaration)?, value.clone())?
            }
        };
        for field in path {
            self.charge(1)?;
            self.observe(&value.label)?;
            if let Value::Some(child) = &*value.value {
                value = child.clone();
                self.observe(&value.label)?;
            }
            if matches!(*value.value, Value::Reason(_) | Value::Undefined) {
                break;
            }
            let fields = record(&value)?;
            let declared = match self.evaluator.plan().types.get(ty.0 as usize) {
                Some(TypeDef::Row { fields }) => fields.get(field),
                Some(TypeDef::Record { fields }) => fields.get(&field.0),
                _ => None,
            }
            .ok_or(Refusal::InvalidInput)?;
            ty = declared.ty;
            value = match fields.get(&field.0) {
                Some(value) => value.clone(),
                None if declared.optional => {
                    let by = self
                        .labels
                        .observed(&value.label)
                        .map_err(|_| Refusal::Refused)?;
                    Datum::new(Value::Undefined, self.labels.computed(&by))
                }
                None => return Err(Refusal::InvalidInput),
            };
            if let Value::Some(child) = &*value.value {
                self.observe(&value.label)?;
                value = child.clone();
            }
            value = self.guarded_integrity(declared.requires_integrity, value)?;
        }
        value.label = self
            .labels
            .passed_on(&[&value.label], LedBy::Data(&self.shared))
            .map_err(|_| Refusal::Refused)?;
        Ok(value)
    }

    fn availability(
        &mut self,
        parameter: ParameterId,
        path: &mut Vec<FieldId>,
        ty: TypeId,
        value: &Datum,
    ) -> Result<(), Refusal> {
        let first = self.unavailable.len();
        match (&self.evaluator.plan().types[ty.0 as usize], &*value.value) {
            (
                TypeDef::Optional { value: inner } | TypeDef::Available { value: inner },
                Value::Some(child),
            ) => self.availability(parameter, path, *inner, child)?,
            (TypeDef::Record { fields }, Value::Record(values)) => {
                for (key, child) in values {
                    path.push(FieldId(*key));
                    self.availability(parameter, path, fields[key].ty, child)?;
                    path.pop();
                }
            }
            (TypeDef::Available { .. }, Value::Reason(_)) => {
                self.unavailable.push(Unavailable {
                    parameter,
                    path: path.clone(),
                    ty,
                    reason: value.clone(),
                });
            }
            (TypeDef::Row { fields }, Value::Record(values)) => {
                for (key, child) in values {
                    path.push(FieldId(*key));
                    self.availability(parameter, path, fields[&FieldId(*key)].ty, child)?;
                    path.pop();
                }
            }
            _ => {}
        }
        for entry in &mut self.unavailable[first..] {
            entry.reason.label = cfc::join(self.labels, &value.label, &entry.reason.label)?;
        }
        Ok(())
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn unary(&mut self, id: FunctionId, argument: &Datum) -> Result<Datum, Refusal> {
        self.function(id, vec![argument.clone()])
    }

    fn function(&mut self, id: FunctionId, args: Vec<Datum>) -> Result<Datum, Refusal> {
        self.call(id, args, &[])
    }

    fn call(
        &mut self,
        id: FunctionId,
        args: Vec<Datum>,
        guarded: &[usize],
    ) -> Result<Datum, Refusal> {
        self.call_observed(id, args, guarded, QueryInputs::default())
            .map(|(value, _)| value)
    }

    fn call_observed(
        &mut self,
        id: FunctionId,
        args: Vec<Datum>,
        guarded: &[usize],
        inputs: QueryInputs,
    ) -> Result<(Datum, Option<FunctionId>), Refusal> {
        let result = self.call_row(id, args, guarded, inputs)?;
        self.known(&result.0)?;
        Ok(result)
    }

    /// Refuses the query where it cannot go on without this value. A record
    /// can hold a failed field that the query does not need.
    fn known(&mut self, value: &Datum) -> Result<(), Refusal> {
        if value.failed() {
            return self.complete(value);
        }
        Ok(())
    }

    /// Refuses a query that needs every part of this value, as a key.
    fn complete(&mut self, value: &Datum) -> Result<(), Refusal> {
        if self.evaluator.isolated && value.has_failure() {
            let label = value.joined_label(self.labels);
            self.counts.unavailable = Some(crate::availability::Unavailable {
                reason: UnavailableReason::Error.into(),
                label: label.map_err(|_| Refusal::Refused)?,
            });
            return Err(Refusal::Refused);
        }
        Ok(())
    }

    /// Calls a function whose result can be the unavailable value of a row.
    fn call_row(
        &mut self,
        id: FunctionId,
        args: Vec<Datum>,
        guarded: &[usize],
        mut inputs: QueryInputs,
    ) -> Result<(Datum, Option<FunctionId>), Refusal> {
        inputs.trace_reads = self.counts.observations.is_some();
        inputs.positions = Some(self.positions.clone());
        inputs.writes = self.writes.clone();
        let mut scoped;
        let evaluator = if self.unavailable.is_empty() {
            if self.evaluator.world.reasons.is_empty() {
                None
            } else {
                scoped = self.evaluator.world.clone();
                scoped.reasons.clear();
                Some(Evaluator {
                    world: &scoped,
                    ..*self.evaluator
                })
            }
        } else {
            let plan = self.evaluator.plan();
            let query = &plan.queries[self.queries.last().ok_or(Refusal::Refused)?];
            let parameters = &plan.functions[id.0 as usize].body.parameters;
            scoped = self.evaluator.world.clone();
            scoped.reasons.clear();
            for input in &self.unavailable {
                if !query.guards.iter().any(|g| {
                    g.consumer == id && g.parameter == input.parameter && g.path == input.path
                }) {
                    return Err(Refusal::Refused);
                }
                let mut slots = parameters
                    .iter()
                    .enumerate()
                    .filter(|(_, ty)| **ty == input.ty);
                let (index, _) = slots.next().ok_or(Refusal::Refused)?;
                if slots.next().is_some()
                    || scoped
                        .reasons
                        .insert(ParameterId(index as u32), input.reason.clone())
                        .is_some()
                {
                    return Err(Refusal::Refused);
                }
            }
            for reason in scoped.reasons.values() {
                if !cfc::readable(reason, self.evaluator.session.clearance(), self.labels)
                    .map_err(|_| Refusal::Refused)?
                {
                    self.counts.clearance_denied = true;
                    return Err(cfc::Cause::Clearance.refused());
                }
                self.observe(&reason.label)?;
            }
            Some(Evaluator {
                world: &scoped,
                ..*self.evaluator
            })
        };
        let (run, shared) = evaluator.as_ref().unwrap_or(self.evaluator).function_in(
            id,
            args,
            guarded,
            ExecutionOrigin::Query {
                branch: self.shared.clone(),
                legacy_reasons: !self.unavailable.is_empty(),
                inputs,
            },
            self.labels,
            self.fuel.remaining(),
        )?;
        if let Some(trace) = &mut self.counts.observations {
            trace.extend_reads(run.observations);
        }
        self.counts.function_steps += run.fuel_used;
        if self.fuel.charge(run.fuel_used).is_err() {
            return Err(self.out_of_fuel());
        }
        self.observe(&run.fuel_label)?;
        if let Some((limit, value)) = run.bound {
            self.bound(limit, value);
        }
        self.reached = run.reached;
        let value = run.result.map_err(|fault| cfc::query_fault(fault.fault))?;
        Ok((value, shared))
    }

    fn predicate(&mut self, function: FunctionId, row: &OutputRow) -> Result<bool, Refusal> {
        let (value, shared) = self.call_observed(
            function,
            vec![row.record.clone()],
            &[],
            QueryInputs::default(),
        )?;
        if let Some(source) = shared {
            self.evaluator.record_reuse(source);
        } else {
            self.observe(&value.label)?;
        }
        match *value.value {
            Value::Bool(result) => Ok(result),
            _ => Err(Refusal::InvalidInput),
        }
    }

    fn derive(&mut self, site: SiteId, value: &Datum, derive: DerivedKey) -> Result<Id, Refusal> {
        self.value(value)?;
        Ok(Key::new(&value.value)?.with(|key| {
            let from = match derive {
                DerivedKey::Group => Derivation::Group(key),
                DerivedKey::Distinct => Derivation::Distinct(key),
                DerivedKey::SubKey(input) => Derivation::SubKey { input, key },
            };
            mint(self.evaluator.identity, &Cause::Derived { site, from })
        }))
    }

    fn window_bounds(
        &mut self,
        spec: &Window,
        params: &Params<'_>,
        length: impl Into<Option<usize>>,
    ) -> Result<(usize, usize), Refusal> {
        Ok(if spec.anchor == WindowAnchor::Slice {
            let start = match &spec.offset {
                Some(start) => self.slice_index(start, params, 0.)?,
                None => 0.,
            };
            let end = self.slice_index(&spec.count, params, f64::INFINITY)?;
            // Without the original length, use the length that maximizes
            // the slice. An absolute end caps it even for a negative start.
            let length = length.into().unwrap_or_else(|| {
                let max = u32::MAX as usize;
                if end.trunc() < 0. {
                    max
                } else {
                    (end as usize).min(max)
                }
            });
            let offset = relative_index(start, length);
            let end = relative_index(end, length);
            (offset, end.saturating_sub(offset))
        } else {
            let count = self.argument(&spec.count, params)?;
            self.value(&count)?;
            let count = size(&count)?;
            let offset = if let Some(offset) = &spec.offset {
                let value = self.argument(offset, params)?;
                self.value(&value)?;
                size(&value)?
            } else {
                0
            };
            (offset, count)
        })
    }

    fn window(
        &mut self,
        rows: &[OutputRow],
        spec: &Window,
        params: &Params<'_>,
        sort: Option<(FieldId, Direction)>,
    ) -> Result<Rows, Refusal> {
        let (offset, count) = self.window_bounds(spec, params, rows.len())?;
        let limit = offset.saturating_add(count).min(rows.len());
        // Compare only keys and carry the input index through the merge.
        // The record and its identity are needed only for retained rows.
        enum WindowKey {
            Numeric(Option<f64>),
            Ordered(Rc<QueryOrder>),
        }
        let prefix =
            if sort.is_some() || matches!(spec.anchor, WindowAnchor::Start | WindowAnchor::Slice) {
                limit
            } else {
                rows.len()
            };
        self.charge(rows.len())?;
        let ranked = commonfabric_core_oplib::collections::sorted_prefix(
            self,
            rows.len(),
            prefix,
            |this, i| {
                let row = &rows[i];
                let key = match &sort {
                    // A singleton never invokes the authored comparator.
                    Some(_) if rows.len() == 1 => WindowKey::Numeric(Some(0.0)),
                    Some((field, _)) => {
                        this.observe(&row.record.label)?;
                        this.known(&row.record)?;
                        WindowKey::Numeric(numeric_key(row, *field, |key| this.value(key))?)
                    }
                    None => WindowKey::Ordered(this.window_order(
                        spec,
                        row.id,
                        row.order.clone(),
                        &|field| row.field(field).cloned(),
                    )?),
                };
                Ok((key, i))
            },
            |this, (a, _), (b, _)| match (a, b, &sort) {
                (WindowKey::Numeric(a), WindowKey::Numeric(b), Some((_, direction))) => {
                    this.charge(1)?;
                    Ok(numeric_order(*a, *b, direction))
                }
                (WindowKey::Ordered(a), WindowKey::Ordered(b), None) => {
                    order::compare(a, b, &mut this.fuel)
                }
                _ => unreachable!("All rows use the same window ordering"),
            },
        )?;
        let skip = if sort.is_some() { offset } else { 0 };
        let mut sorted = Vec::with_capacity(ranked.len().saturating_sub(skip));
        for (position, (key, i)) in ranked.into_iter().enumerate().skip(skip) {
            let row = &rows[i];
            let order = match key {
                WindowKey::Numeric(_) => {
                    self.window_order(spec, row.id, ordinal(position), &|field| {
                        row.field(field).cloned()
                    })?
                }
                WindowKey::Ordered(order) => order,
            };
            sorted.push(OutputRow {
                order,
                ..row.clone()
            });
        }
        if sort.is_some() {
            return Ok(sorted);
        }
        let start = match &spec.anchor {
            WindowAnchor::Start | WindowAnchor::Slice => 0,
            WindowAnchor::End => {
                sorted.reverse();
                0
            }
            WindowAnchor::Cursor { value } => {
                let value = self.argument(value, params)?;
                self.value(&value)?;
                let token = match &*value.value {
                    Value::Bytes(token) | Value::Opaque(token) => token,
                    _ => return Err(Refusal::InvalidInput),
                };
                let cursor = self
                    .evaluator
                    .world
                    .cursors
                    .get(token)
                    .ok_or(Refusal::Refused)?;
                let position =
                    self.window_order(spec, cursor.id, cursor.input_order.clone(), &|field| {
                        cursor.fields.get(&field).cloned().ok_or(Refusal::Refused)
                    })?;
                let mut start = 0;
                let mut end = sorted.len();
                while start < end {
                    let middle = start + (end - start) / 2;
                    if order::compare(&sorted[middle].order, &position, &mut self.fuel)?
                        == Ordering::Greater
                    {
                        end = middle;
                    } else {
                        start = middle + 1;
                    }
                }
                start
            }
        };
        let start = start.saturating_add(offset).min(sorted.len());
        sorted.truncate(start.saturating_add(count));
        sorted.drain(..start);
        Ok(sorted)
    }

    fn slice_index(
        &mut self,
        argument: &QueryArgument,
        params: &Params<'_>,
        missing: f64,
    ) -> Result<f64, Refusal> {
        let bound = self.argument(argument, params)?;
        self.known(&bound)?;
        self.observe(&bound.label)?;
        let value = match &*bound.value {
            Value::Undefined => return Ok(missing),
            Value::Some(value) => {
                self.observe(&value.label)?;
                &value.value
            }
            value => value,
        };
        crate::runtime::numeric::index(value).map_err(|_| Refusal::InvalidInput)
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn window_order(
        &mut self,
        spec: &Window,
        id: Id,
        input: Rc<QueryOrder>,
        field_value: &dyn Fn(FieldId) -> Result<Datum, Refusal>,
    ) -> Result<Rc<QueryOrder>, Refusal> {
        let mut keys = Vec::with_capacity(spec.order.len() + 2);
        for key in &spec.order {
            let part = match key.column {
                OrderColumn::Field { field } => {
                    let value = field_value(field)?;
                    self.value(&value)?;
                    Rc::new(QueryOrder::Field {
                        value,
                        direction: key.direction.clone(),
                    })
                }
                OrderColumn::InputOrder => tuple(vec![input.clone()], key.direction.clone()),
                OrderColumn::RowIdentity => tuple(
                    vec![Rc::new(QueryOrder::Identity(id))],
                    key.direction.clone(),
                ),
            };
            keys.push(part);
        }
        keys.push(input);
        keys.push(Rc::new(QueryOrder::Identity(id)));
        // End reads start at the opposite side of the specified direction.
        Ok(tuple(keys, spec.direction.clone()))
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn join(
        &mut self,
        left: &[OutputRow],
        right: &[OutputRow],
        right_type: TypeId,
        on: &[JoinKey],
        kind: &JoinKind,
        site: SiteId,
    ) -> Result<Rows, Refusal> {
        for key in on {
            for row in left {
                self.value(row.field(key.left)?)?;
            }
            for row in right {
                self.value(row.field(key.right)?)?;
            }
        }
        let mut output = Vec::new();
        let index = JoinIndex::build(left, right, on);
        for (i, l) in left.iter().enumerate() {
            let mut matched = false;
            let mut emit = |read: &mut Self, r: &OutputRow| {
                matched = true;
                read.charge(1)?;
                let next = read.join_row(l, Some(r), right_type, kind, site)?;
                read.push_row(&mut output, next)
            };
            if let Some((matches, cost)) = index
                .as_ref()
                .and_then(|index| index.probe(i, self.fuel.remaining()))
            {
                let before = self.fuel.remaining();
                self.fuel.charge(cost).map_err(|_| Refusal::Limit)?;
                for &j in matches {
                    if let Err(error) = emit(self, &right[j]) {
                        // A fan-out can hit the intermediate byte bound partway
                        // through a bucket. Charge only through the failing pair.
                        self.fuel = Fuel::new(before);
                        for r in &right[..=j] {
                            if join_equal(l, r, on, &mut self.fuel)? {
                                self.charge(1)?;
                            }
                        }
                        return Err(error);
                    }
                }
            } else {
                // Replay a partial final probe or ill-typed host input in pair
                // order so short-circuiting and the first refusal stay exact.
                for r in right {
                    if join_equal(l, r, on, &mut self.fuel)? {
                        emit(self, r)?;
                    }
                }
            }
            if !matched && matches!(kind, JoinKind::Left { .. }) {
                let next = self.join_row(l, None, right_type, kind, site)?;
                self.push_row(&mut output, next)?;
            }
        }
        Ok(output)
    }

    fn join_row(
        &mut self,
        left: &OutputRow,
        right: Option<&OutputRow>,
        right_type: TypeId,
        kind: &JoinKind,
        site: SiteId,
    ) -> Result<OutputRow, Refusal> {
        let id = mint(
            self.evaluator.identity,
            &Cause::Derived {
                site,
                from: Derivation::Join {
                    left: left.id,
                    right: right.map(|row| row.id),
                },
            },
        );
        let mut fields = left.fields()?.clone();
        if let Some(right) = right {
            fields.extend(right.fields()?.iter().map(|(&id, v)| (id, v.clone())));
        } else {
            for field in columns(self.evaluator.plan(), right_type)?.keys() {
                fields.insert(*field, Datum::new(Value::Undefined, self.computed()));
            }
        }
        if let JoinKind::Left { matched } = kind {
            fields.insert(
                matched.0,
                Datum::new(Value::Bool(right.is_some()), self.computed()),
            );
        }
        let mut keys = vec![left.order.clone()];
        if let Some(right) = right {
            keys.push(right.order.clone());
        }
        Ok(OutputRow {
            existence: None,
            id,
            order: tuple(keys, Direction::Ascending),
            record: Datum::new(Value::Record(fields), self.computed()),
        })
    }
}

/// Runs the reference comparison, including its short-circuit fuel charges.
fn join_equal(
    l: &OutputRow,
    r: &OutputRow,
    on: &[JoinKey],
    fuel: &mut Fuel,
) -> Result<bool, Refusal> {
    fuel.charge(1).map_err(|_| Refusal::Limit)?;
    for key in on {
        if order::values(&l.field(key.left)?.value, &r.field(key.right)?.value, fuel)?
            != Ordering::Equal
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Borrowed equality keys for the scalar types admitted by the verifier.
#[derive(Hash, Eq, Ord, PartialEq, PartialOrd)]
enum Atom<'a> {
    Absent,
    Integer(i64),
    Number(u64),
    Bytes(&'a [u8]),
    Row(u32, Id),
}

/// Returns the key and the operand's variable comparison cost. The verifier
/// fixes one type per key. Validate host values against the first present one.
fn atom<'a>(value: &'a Value, sample: &mut Option<&'a Value>) -> Option<(Atom<'a>, u64)> {
    if matches!(value, Value::Undefined) {
        return Some((Atom::Absent, 0));
    }
    let mut fuel = Fuel::new(u64::MAX);
    order::values(sample.get_or_insert(value), value, &mut fuel).ok()?;
    let key = match value {
        Value::Bool(v) => Atom::Integer(i64::from(*v)),
        Value::Int(v) | Value::Time(v) | Value::Date(v) => Atom::Integer(*v),
        Value::Decimal { coefficient, .. } => Atom::Integer(*coefficient),
        Value::Enum(v) => Atom::Integer(i64::from(*v)),
        Value::Number(v) => Atom::Number(if f64::from_bits(v.bits()) == 0.0 {
            0
        } else {
            v.bits()
        }),
        Value::Reference(Reference::Row(row)) => Atom::Row(row.relation.0, row.id),
        Value::Text(v) | Value::Principal(v) => {
            let bytes = v.index_key();
            return Some((Atom::Bytes(bytes), bytes.len().max(1) as u64));
        }
        Value::Bytes(v) | Value::Opaque(v) => return Some((Atom::Bytes(&v.0), v.0.len() as u64)),
        _ => return None,
    };
    Some((key, 0))
}

/// Pair comparisons reaching one key after all earlier keys matched.
#[derive(Clone, Default)]
struct Prefix {
    rows: u64,
    present: u64,
    bytes: u64,
}

/// Right input positions in encounter order, with one bucket and fuel cost
/// per left row. Bucket zero denotes an absent prefix.
struct JoinIndex {
    matches: Vec<Vec<usize>>,
    probes: Vec<(usize, u64)>,
}

impl JoinIndex {
    /// Returns a whole probe only when both comparisons and emissions fit.
    /// A partial probe must charge them in their original interleaved order.
    fn probe(&self, i: usize, remaining: u64) -> Option<(&[usize], u64)> {
        let (group, cost) = self.probes[i];
        let matches = &self.matches[group];
        (cost.checked_add(matches.len() as u64)? <= remaining).then_some((matches, cost))
    }

    /// Refines equal prefixes one column at a time. Only positions survive
    /// refinement, so temporary storage is linear even for composite keys.
    fn build(left: &[OutputRow], right: &[OutputRow], on: &[JoinKey]) -> Option<Self> {
        let mut probes = vec![(1, right.len() as u64); left.len()];
        let mut groups = vec![1; right.len()];
        let mut size = 2;
        for key in on {
            let mut costs = vec![Prefix::default(); size];
            let mut buckets = crate::positions(right.len());
            let mut sample = None;
            for (row, group) in right.iter().zip(&mut groups) {
                let (part, bytes) = atom(&row.field(key.right).ok()?.value, &mut sample)?;
                let cost = &mut costs[*group];
                cost.rows += 1;
                cost.present += u64::from(part != Atom::Absent);
                cost.bytes += bytes;
                let next = buckets.len() + 1;
                *group = crate::position(&mut buckets, (*group, part), next);
            }
            for (row, (group, cost)) in left.iter().zip(&mut probes) {
                if *group == 0 {
                    continue;
                }
                let (part, bytes) = atom(&row.field(key.left).ok()?.value, &mut sample)?;
                let prefix = &costs[*group];
                *cost += prefix.rows;
                if part != Atom::Absent {
                    *cost += prefix.present * bytes + prefix.bytes;
                }
                *group = buckets.get(&(*group, part)).copied().unwrap_or(0);
            }
            size = buckets.len() + 1;
        }
        let mut matches = vec![Vec::new(); size];
        for (i, group) in groups.into_iter().enumerate() {
            matches[group].push(i);
        }
        Some(Self { matches, probes })
    }
}

/// Sorts scan positions using the reference merge order and comparison budget.
fn sorted_positions<T>(
    rows: &[T],
    fuel: &mut Fuel,
    key: fn(&T) -> &QueryOrder,
) -> Result<Vec<usize>, Refusal> {
    fn merge<T>(
        rows: &[T],
        key: fn(&T) -> &QueryOrder,
        indices: &mut [usize],
        scratch: &mut [usize],
        fuel: &mut Fuel,
    ) -> Result<(), Refusal> {
        if indices.len() < 2 {
            return Ok(());
        }
        let (left, right) = indices.split_at_mut(indices.len() / 2);
        merge(rows, key, left, scratch, fuel)?;
        merge(rows, key, right, scratch, fuel)?;
        let (mut l, mut r) = (0, 0);
        for slot in &mut scratch[..left.len() + right.len()] {
            if r == right.len()
                || (l < left.len()
                    && order::compare(key(&rows[left[l]]), key(&rows[right[r]]), fuel)?
                        != Ordering::Greater)
            {
                *slot = left[l];
                l += 1;
            } else {
                *slot = right[r];
                r += 1;
            }
        }
        indices.copy_from_slice(&scratch[..indices.len()]);
        Ok(())
    }
    let mut indices = (0..rows.len()).collect::<Vec<_>>();
    merge(rows, key, &mut indices, &mut vec![0; rows.len()], fuel)?;
    Ok(indices)
}

/// Permutes records once so labels stay shared throughout the merge.
fn sort_rows(rows: &mut [OutputRow], fuel: &mut Fuel) -> Result<(), Refusal> {
    let indices = sorted_positions(rows, fuel, |row| &row.order)?;
    let mut destinations = vec![0; rows.len()];
    for (to, from) in indices.into_iter().enumerate() {
        destinations[from] = to;
    }
    for i in 0..rows.len() {
        while destinations[i] != i {
            let to = destinations[i];
            rows.swap(i, to);
            destinations.swap(i, to);
        }
    }
    Ok(())
}

fn row_key(datum: &Datum) -> Result<&RowKey, Refusal> {
    match &*datum.value {
        Value::Reference(Reference::Row(row)) => Ok(row),
        Value::Some(value) => row_key(value),
        _ => Err(Refusal::InvalidInput),
    }
}

pub(super) fn size(value: &Datum) -> Result<usize, Refusal> {
    match *value.value {
        Value::Int(value) if value >= 0 => Ok((value as u64).min(u64::from(u32::MAX)) as usize),
        Value::Number(value) => {
            let value = f64::from_bits(value.bits());
            if value.is_finite() && value >= 0.0 && value.fract() == 0.0 {
                Ok(value.min(f64::from(u32::MAX)) as usize)
            } else {
                Err(Refusal::InvalidInput)
            }
        }
        _ => Err(Refusal::InvalidInput),
    }
}

fn columns(plan: &ExecutablePlan, ty: TypeId) -> Result<PlanTable<u32, TypeId>, Refusal> {
    let mut columns = PlanTable::new();
    match plan.types.get(ty.0 as usize) {
        Some(TypeDef::Row { fields }) => {
            for (id, ty) in fields {
                columns.insert(id.0, ty.ty);
            }
        }
        Some(TypeDef::Record { fields }) => {
            for (&id, ty) in fields {
                columns.insert(id, ty.ty);
            }
        }
        _ => return Err(Refusal::InvalidInput),
    }
    Ok(columns)
}

#[cfg_attr(target_arch = "wasm32", inline(never))]
fn ordinal(index: usize) -> Rc<QueryOrder> {
    Rc::new(QueryOrder::Ordinal(index as u64))
}

#[cfg_attr(target_arch = "wasm32", inline(never))]
fn ascending(first: Rc<QueryOrder>, second: Rc<QueryOrder>) -> Rc<QueryOrder> {
    tuple(vec![first, second], Direction::Ascending)
}

fn tuple(keys: Vec<Rc<QueryOrder>>, direction: Direction) -> Rc<QueryOrder> {
    Rc::new(QueryOrder::Tuple { keys, direction })
}

/// How the nodes up to the output use each other. The output counts as one use.
fn node_uses(plan: &ExecutablePlan, query: &QueryDef) -> Vec<NodeUse> {
    let end = query.output.node.0 as usize;
    let mut demand = vec![
        NodeUse {
            uses: 0,
            windowed: true,
            fused: None
        };
        end + 1
    ];
    demand[end].uses = 1;
    demand[end].windowed = false;
    for index in (0..=end).rev() {
        if demand[index].uses != 0 {
            let op = &query.nodes[index].operator;
            // A final one-to-one map feeds a paged output directly.
            let windowed = demand[index].windowed
                || matches!(op, Operator::Window { .. })
                || matches!(op, Operator::Apply { sources, function }
                    | Operator::ApplyWithArguments { sources, function, .. }
                    if reads_only_length(plan, *function, sources))
                || (index == end && matches!(op, Operator::Map { sub_key: None, .. }));
            op.visit_inputs(|edge| {
                let source = &mut demand[edge.node.0 as usize];
                source.uses += 1;
                source.windowed &= windowed;
            });
        }
    }
    demand
}

impl Evaluator<'_> {
    fn query_parameter(
        &self,
        id: QueryId,
        parameter: &Parameter,
        caller: &mut std::slice::Iter<'_, Datum>,
        labels: &mut LabelDictionary,
    ) -> Result<Datum, Refusal> {
        self.parameter_value(id, parameter, caller, labels)?
            .ok_or(Refusal::InvalidInput)
    }

    /// Resolves parameters in signature order. A label expression can
    /// advance past an absent parameter to select a later one.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(super) fn parameter_value(
        &self,
        id: QueryId,
        parameter: &Parameter,
        caller: &mut std::slice::Iter<'_, Datum>,
        labels: &mut LabelDictionary,
    ) -> Result<Option<Datum>, Refusal> {
        // A wish must not stand in for a value the host withholds.
        self.world.withheld.read_parameter(&(id, parameter.id));
        Ok(match parameter.source {
            ParameterSource::Caller => caller.next().cloned(),
            #[cfg(any(feature = "server", not(target_arch = "wasm32")))]
            ParameterSource::Input { input } if self.goes_without(input).is_some() => self
                .goes_without(input)
                .map(|label| Datum::new(Value::Undefined, label.clone())),
            #[cfg(any(feature = "server", not(target_arch = "wasm32")))]
            ParameterSource::Input { input }
                if !self.world.inputs.contains_key(&input)
                    && !self
                        .world
                        .query_parameters
                        .contains_key(&(id, parameter.id))
                    && self.plan.inputs[&input].wish.is_some() =>
            {
                let optional = matches!(
                    self.plan.types[parameter.ty.0 as usize],
                    TypeDef::Optional { .. }
                );
                Some(self.looked_up(input, optional, labels)?)
            }
            ParameterSource::Input { input } if self.world.left_out.contains_key(&input) => {
                let value = self.input(input, labels)?;
                Some(super::with_presence(self.plan, parameter.ty, value))
            }
            ParameterSource::Input { input } if self.world.inputs.contains_key(&input) => {
                Some(self.input(input, labels)?)
            }
            _ => {
                let value = self
                    .session
                    .parameter(&parameter.source, labels)
                    .or_else(|| {
                        self.world
                            .query_parameters
                            .get(&(id, parameter.id))
                            .cloned()
                    });
                #[cfg(not(target_arch = "wasm32"))]
                if value.is_none()
                    && let ParameterSource::Input { input } = parameter.source
                    && crate::outbox::native::is_response_input(self.plan, input)
                {
                    return self.input(input, labels).map(Some);
                }
                value
            }
        })
    }

    /// Resolves only the arguments consumed by the template window.
    fn window_parameters(
        &self,
        query: QueryId,
        window: &Window,
        caller: &[Datum],
        labels: &mut LabelDictionary,
        delivered: bool,
    ) -> Result<Params<'_>, Refusal> {
        let cursor = match &window.anchor {
            WindowAnchor::Cursor { value } if !delivered => Some(value),
            _ => None,
        };
        let referenced = |arg: &QueryArgument| match arg {
            QueryArgument::Parameter { id }
            | QueryArgument::GuardedParameter { id, .. }
            | QueryArgument::ComputeWithParameter { id, .. } => Some(*id),
            QueryArgument::Constant { .. }
            | QueryArgument::Compute { .. }
            | QueryArgument::Shared { .. }
            | QueryArgument::Column { .. } => None,
        };
        let ids = [
            referenced(&window.count),
            window.offset.as_ref().and_then(referenced),
            cursor.and_then(referenced),
        ];
        let mut args = caller.iter();
        let mut params = Vec::new();
        for parameter in &self.plan().queries[&query].parameters {
            if ids.contains(&Some(parameter.id)) {
                let value = self.query_parameter(query, parameter, &mut args, labels)?;
                params.push((parameter.id, (parameter, value)));
            } else if parameter.source == ParameterSource::Caller {
                args.next();
            }
        }
        Ok(crate::table(params))
    }

    fn window_read<'a, 'b>(
        &'a self,
        output: &QueryOutput,
        labels: &'b mut LabelDictionary,
        fuel: u64,
        counters: &'b mut EvalCounters,
    ) -> Result<Read<'a, 'b>, Refusal> {
        let mut existence = Observed::default();
        cfc::depend(labels, &mut existence, &output.existence)?;
        Ok(Read::new(self, existence, labels, fuel, counters))
    }

    /// Checks the row bound before exposing an explicit window. The sender
    /// has already applied the offset and cursor.
    pub(crate) fn delivered_window(
        &self,
        query: QueryId,
        window: &Window,
        caller: &[Datum],
        labels: &mut LabelDictionary,
        fuel: u64,
        counters: &mut EvalCounters,
    ) -> Result<Option<&QueryOutput>, Refusal> {
        if self.delivered.is_none() {
            return Ok(None);
        }
        let slot = crate::client::views::window_id(self.plan(), window)?;
        let Some(output) = self.delivered_slot(query, slot, caller)? else {
            return Ok(None);
        };
        let output = counters.delivered(output)?;
        let params = self.window_parameters(query, window, caller, labels, true)?;
        let mut read = self.window_read(output, labels, fuel, counters)?;
        let bounds = read.window_bounds(window, &params, None);
        read.label_failure()?;
        let (_, count) = bounds?;
        if output.rows.len() > count {
            return Err(Refusal::Refused);
        }
        Ok(Some(output))
    }

    /// Returns the checked delivery or derives the window from the query rows.
    #[allow(clippy::too_many_arguments)]
    pub fn template_window(
        &self,
        query: QueryId,
        window: &Window,
        caller: &[Datum],
        output: &QueryOutput,
        labels: &mut LabelDictionary,
        fuel: u64,
        counters: &mut EvalCounters,
    ) -> Result<QueryOutput, Refusal> {
        if let Some(output) =
            self.delivered_window(query, window, caller, labels, fuel, counters)?
        {
            return Ok(output.clone());
        }
        self.window_from_rows(query, window, caller, output, labels, fuel, counters)
    }

    /// Gives the rows from which a request takes some by their place the label of the
    /// whole list, which decides their places. A page has one row in every case.
    pub fn numbered(
        &self,
        query: QueryId,
        rows: &mut [OutputRow],
        list: &TimedLabel,
        labels: &mut LabelDictionary,
    ) -> Result<(), Refusal> {
        let plan = self.plan();
        let query = &plan.queries[&query];
        if let Operator::Apply { function, .. } | Operator::ApplyWithArguments { function, .. } =
            &query.nodes[query.output.node.0 as usize].operator
        {
            let body = &plan.functions[function.0 as usize].body;
            let last = body.instructions.last().map(|last| &last.operation);
            if body.returns_new_array()
                && matches!(last, Some(Operation::ArrayNew { elements }) if elements.len() == 1)
            {
                return Ok(());
            }
        }
        let mut because = Observed::default();
        cfc::depend(labels, &mut because, list)?;
        for row in rows {
            row.because(labels, &because)?;
        }
        Ok(())
    }

    /// Applies the window to unwindowed rows when there is no explicit delivery.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn window_from_rows(
        &self,
        query: QueryId,
        window: &Window,
        caller: &[Datum],
        output: &QueryOutput,
        labels: &mut LabelDictionary,
        fuel: u64,
        counters: &mut EvalCounters,
    ) -> Result<QueryOutput, Refusal> {
        let params = self.window_parameters(query, window, caller, labels, false)?;
        counters.unavailable = None;
        let mut read = self.window_read(output, labels, fuel, counters)?;
        read.shared = read.labels.observed_public();
        let rows = read.window(&output.rows, window, &params, None);
        read.label_failure()?;
        let mut rows = rows?;
        // The plan says whether the window can leave out a row. Whether it did
        // would show how many rows there are.
        let whole = matches!(window.anchor, WindowAnchor::Slice)
            && window.offset.is_none()
            && matches!(&window.count, QueryArgument::Constant { id }
                if matches!(&self.plan().constants[id.0 as usize],
                    Constant::Value { value: Literal::Unit, .. }));
        let decided = if whole {
            &read.shared
        } else {
            &read.observation
        };
        for row in &mut rows {
            row.because(read.labels, decided)?;
            row.record.label = read
                .labels
                .passed_on(&[&row.record.label], LedBy::Data(&read.observation))
                .map_err(|_| Refusal::Refused)?;
        }
        Ok(QueryOutput {
            rows,
            existence: read.computed(),
            cursors: PlanTable::new(),
        })
    }
}

fn numeric_key(
    row: &OutputRow,
    field: FieldId,
    observe: impl FnOnce(&Datum) -> Result<(), Refusal>,
) -> Result<Option<f64>, Refusal> {
    if matches!(*row.record.value, Value::Undefined) {
        return Ok(None);
    }
    let value = row.field(field)?;
    observe(value)?;
    if matches!(*value.value, Value::Undefined) {
        return Ok(None);
    }
    crate::runtime::numeric::as_number(&value.value)
        .map(Some)
        .map_err(|_| Refusal::InvalidInput)
}

fn numeric_order(a: Option<f64>, b: Option<f64>, direction: &Direction) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => {
            let order = a.partial_cmp(&b).unwrap_or(Ordering::Equal);
            if *direction == Direction::Descending {
                order.reverse()
            } else {
                order
            }
        }
        _ => a.is_none().cmp(&b.is_none()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn join_buckets_match_pair_order_and_short_circuit_fuel() {
        use commonfabric_core_oplib::text::Text;
        let label = LabelDictionary::new().public();
        let row = |n: u8, text: Option<&str>, number: f64| {
            let id = Id::from_bytes([n; 32]);
            let a = text.map_or(Value::Undefined, |s| {
                Value::Text(Text::from_utf16(&s.encode_utf16().collect::<Vec<_>>()))
            });
            let b = Value::Number(Number::new(number));
            OutputRow {
                existence: None,
                id,
                order: Rc::new(QueryOrder::Identity(id)),
                record: Datum::new(
                    Value::Record(
                        [
                            (0, Datum::new(a, label.clone())),
                            (1, Datum::new(b, label.clone())),
                        ]
                        .into(),
                    ),
                    label.clone(),
                ),
            }
        };
        let rows = [
            row(8, Some("one"), 0.0),
            row(4, None, f64::NAN),
            row(1, Some("one"), -0.0),
            row(2, Some(""), 0.0),
            row(9, Some("one"), 3.0),
            row(5, None, f64::NAN),
        ];
        let keys = [0, 1].map(|field| JoinKey {
            left: FieldId(field),
            right: FieldId(field),
        });
        let index = JoinIndex::build(&rows, &rows, &keys).unwrap();
        for (i, l) in rows.iter().enumerate() {
            let (group, cost) = index.probes[i];
            let mut fuel = Fuel::new(1000);
            let pairs = rows
                .iter()
                .enumerate()
                .filter_map(|(i, r)| join_equal(l, r, &keys, &mut fuel).unwrap().then_some(i))
                .collect::<Vec<_>>();
            assert_eq!(index.matches[group], pairs);
            assert_eq!(cost, 1000 - fuel.remaining());
            let total = cost + pairs.len() as u64;
            assert_eq!(index.probe(i, total), Some((pairs.as_slice(), cost)));
            assert!(index.probe(i, total - 1).is_none());
        }
    }

    // A browser gives no row an identity of its own.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_row_that_a_list_holds_twice_keeps_its_identity_once() {
        let id = |n: u8| Id::from_bytes([n; 32]);
        let row = |n: u8| {
            let mut row = Datum::new(Value::Int(n.into()), LabelDictionary::new().public());
            row.set_occurrence(id(n), 0);
            row
        };
        let list = |rows: &[u8]| {
            let rows = rows.iter().map(|&n| row(n)).collect();
            let list = Datum::new(Value::Array(rows), LabelDictionary::new().public());
            let space = SpaceIdentity::new(&[1; 32]);
            let output = QueryOutput::array_rows(&space, id(9), InputId(0), &list, true).unwrap();
            output
                .rows
                .into_iter()
                .map(|row| row.id)
                .collect::<Vec<_>>()
        };
        let [first, second] = list(&[1, 2])[..] else {
            panic!("Expected two rows")
        };
        let again = list(&[2, 1, 2]);
        assert_eq!(again[..2], [second, first]);
        assert!(!again[..2].contains(&again[2]));
    }

    #[test]
    fn unmatched_point_reads_sort_last_in_both_directions() {
        let id = format!("cfrow1:{:064x}", 1).parse().unwrap();
        let row = OutputRow {
            existence: None,
            id,
            order: Rc::new(QueryOrder::Identity(id)),
            record: Datum::new(Value::Undefined, LabelDictionary::new().public()),
        };
        let missing = numeric_key(&row, FieldId(1), |_| panic!()).unwrap();
        for direction in [Direction::Ascending, Direction::Descending] {
            assert_eq!(
                numeric_order(missing, Some(1.), &direction),
                Ordering::Greater
            );
            assert_eq!(numeric_order(Some(1.), missing, &direction), Ordering::Less);
            assert_eq!(numeric_order(missing, missing, &direction), Ordering::Equal);
        }
    }
}
