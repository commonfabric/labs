//! Computes equal calls of a function once in each paint.
//!
//! A row of a page often calls a function that other rows have called with the
//! same arguments. The later calls then use the result of the first one, if
//! computing them would leave the machine in the same state: the value and its
//! labels, the control label, the label and the amount of the work, and the
//! allocation. Where that is not certain, the call is computed.
//!
//! This decides nothing about who may read a value. Each label is the one that
//! the computed call gives, and a function that checks a label or a role is
//! computed each time.

use super::*;
use crate::{cfc::Session, runtime::Reference};
use commonfabric_core_kernel::LabelId;
use std::{
    cell::{Cell, OnceCell},
    collections::HashSet,
    hash::{DefaultHasher, Hash, Hasher},
};

/// A call with less work than this is computed. Comparing its arguments could
/// cost as much.
const LEAST_WORK: u64 = 64;

/// The number of values in the arguments that are compared.
const MAX_COMPARED: usize = 256;

/// A longer text is equal only to itself.
const MAX_TEXT: usize = 4096;

/// How many calls are kept that differ only in labels.
const MAX_LABELS: usize = 8;

/// The budget for the kept calls of one paint. The first call that would
/// exceed it ends collection, but the earlier calls can still be reused.
const MAX_KEPT_BYTES: usize = 64 * 1024 * 1024;

/// What an entry costs besides its arguments and the allocations of its call.
const ENTRY_BYTES: usize = 1024;

/// The calls that one paint of one session has computed. An evaluator with this
/// store uses their results again. The compiler makes a copy of a function for
/// each place that calls it, and the calls of two copies are not compared.
#[derive(Default)]
pub struct RepeatedCalls {
    viewer: OnceCell<Viewer>,
    plans: RefCell<HashMap<(PlanHash, LabelId), Rc<Calls>>>,
    totals: Rc<Totals>,
}

/// The session that owns the paint.
struct Viewer {
    principal: Vec<u8>,
    partition: Vec<u8>,
    trust: Vec<u8>,
}

/// How often the functions ran that have calls to use again.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CallCounts {
    /// Calls that were computed and compared with later ones.
    pub computed: u64,
    /// Calls that used an earlier result.
    pub repeated: u64,
    /// The fuel of the repeated calls.
    pub repeated_fuel: u64,
}

#[derive(Default)]
struct Totals {
    bytes: Cell<usize>,
    /// The values in the arguments of the kept calls. They stay allocated as
    /// long as the store, so no other value gets one of these addresses.
    held: RefCell<HashSet<*const Value>>,
    counts: Cell<CallCounts>,
    /// Set while a repeated call is computed only to compare it.
    checking: Cell<bool>,
}

impl Totals {
    /// Reserves space for the entire call. A value shared by several arguments
    /// counts once. When the budget runs out, discard the addresses, including
    /// any from the call that did not fit. No later call will need them.
    fn reserve(&self, args: &[Datum], allocated: usize) -> bool {
        let mut bytes = self
            .bytes
            .get()
            .saturating_add(ENTRY_BYTES)
            .saturating_add(allocated);
        let mut held = self.held.borrow_mut();
        let mut pending: Vec<_> = args.iter().collect();
        while bytes <= MAX_KEPT_BYTES {
            let Some(datum) = pending.pop() else {
                self.bytes.set(bytes);
                return true;
            };
            if held.insert(Rc::as_ptr(&datum.value)) {
                bytes = bytes.saturating_add(datum.value.allocation_bytes());
                if bytes <= MAX_KEPT_BYTES {
                    pending.extend(datum.children());
                }
            }
        }
        self.bytes.set(MAX_KEPT_BYTES);
        *held = HashSet::new();
        false
    }
}

impl RepeatedCalls {
    /// The number of calls so far.
    pub fn counts(&self) -> CallCounts {
        self.totals.counts.get()
    }

    /// A mounted plan can have its own dictionary. Even a call without
    /// arguments returns labels that belong to that dictionary.
    pub(super) fn of(
        &self,
        plan: PlanHash,
        public: LabelId,
        session: &Session,
    ) -> Option<Rc<Calls>> {
        let principal = session.principal_key();
        let (partition, trust) = session.sharing_scope();
        let viewer = self.viewer.get_or_init(|| Viewer {
            principal: principal.to_vec(),
            partition: partition.to_vec(),
            trust: trust.to_vec(),
        });
        if viewer.principal != principal || viewer.partition != partition || viewer.trust != trust {
            return None;
        }
        let mut plans = self.plans.borrow_mut();
        let calls = plans.entry((plan, public)).or_insert_with(|| {
            Rc::new(Calls {
                functions: Default::default(),
                totals: self.totals.clone(),
            })
        });
        Some(calls.clone())
    }
}

pub(super) struct Calls {
    functions: RefCell<HashMap<u32, Function>>,
    totals: Rc<Totals>,
}

impl Calls {
    fn count(&self, change: impl FnOnce(&mut CallCounts)) {
        if !self.totals.checking.get() {
            let mut counts = self.totals.counts.get();
            change(&mut counts);
            self.totals.counts.set(counts);
        }
    }

    /// Finds an equal call among those whose arguments have the same hash.
    fn find(&self, id: FunctionId, hash: u64, start: &Start, args: &[Slot]) -> Option<Rc<Kept>> {
        let functions = self.functions.borrow();
        let found = functions.get(&id.0)?.kept.get(&hash)?.iter();
        let mut equal = found.filter(|kept| {
            kept.start == *start
                && kept.args.len() == args.len()
                && kept.args.iter().zip(args).all(|(a, b)| same(a, &b.datum))
        });
        equal.next().cloned()
    }

    fn keep(&self, known: &mut Function, hash: u64, kept: Kept) {
        let entries = known.kept.entry(hash).or_default();
        if entries.len() < MAX_LABELS && self.totals.reserve(&kept.args, kept.outcome.allocated) {
            entries.push(Rc::new(kept));
        }
    }
}

#[derive(Default)]
struct Function {
    /// Whether the last computed call had too little work, or depended on more
    /// than its arguments. The next one is then computed without a search.
    skipped: bool,
    kept: HashMap<u64, Vec<Rc<Kept>>>,
}

/// What a call depends on besides its arguments and the limits.
#[derive(Clone, Eq, PartialEq)]
struct Start {
    branch: Observed,
    /// A depth fault depends on all the work up to the fault.
    work: Observed,
    partial: bool,
    /// The depth of the call, which has a limit.
    calls: usize,
    isolated: bool,
    /// A failure ends within the function that a query or a view calls, and
    /// not within one that it calls in turn.
    outermost: bool,
    /// Whether the run has the positions of the lists that it searches.
    positions: bool,
}

/// What a call leaves behind besides its result.
#[derive(Debug, Eq, PartialEq)]
struct Outcome {
    branch: Observed,
    /// The caller continues with the operands of the last instruction.
    operands: Observed,
    /// The work of the run through the end of this call.
    observed: Observed,
    /// What decided that a view's function gives its values. Each of them takes
    /// this label.
    reached: Option<TimedLabel>,
    fuel: u64,
    allocated: usize,
}

struct Kept {
    start: Start,
    /// Holding the arguments prevents reuse of the addresses that `same`
    /// compares.
    args: Vec<Datum>,
    result: Datum,
    /// Holds the collections that `result` is an alias of.
    _cells: Vec<Collection>,
    outcome: Outcome,
}

type Collection = Rc<RefCell<LocalCollection>>;

/// Whether each repeated call is computed too and compared. Builds with debug
/// assertions always do so, and others if `CF_CHECK_CALLS` is set.
fn checks() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    cfg!(debug_assertions) || *ON.get_or_init(|| std::env::var_os("CF_CHECK_CALLS").is_some())
}

impl Machine<'_, '_, '_> {
    /// Calls a function, or uses the result of an equal call of this paint.
    pub(super) fn evaluate(
        &mut self,
        function: FunctionId,
        args: Vec<Slot>,
        calls: usize,
    ) -> Step<Datum> {
        let Some(store) = self.repeated.clone().filter(|_| {
            self.handed.is_none()
                && self.projection.is_none()
                && self.environment.plan.repeats(function)
        }) else {
            return self.compute(function, args, calls);
        };
        let fuel = self.fuel.remaining();
        let mut functions = store.functions.borrow_mut();
        let skipped = functions.entry(function.0).or_default().skipped;
        drop(functions);
        let Some(hash) = (!skipped).then(|| hash(&args)).flatten() else {
            let earlier = self.varies.replace(false);
            let result = self.compute(function, args, calls);
            let varies = self.varies.replace(earlier | self.varies.get());
            if let Some(function) = store.functions.borrow_mut().get_mut(&function.0) {
                function.skipped = varies || fuel - self.fuel.remaining() < LEAST_WORK;
            }
            return result;
        };
        let start = Start {
            work: self.fuel_label.clone(),
            partial: self.environment.partial,
            branch: self.branch.clone(),
            calls,
            isolated: self.isolated,
            outermost: calls == self.environment.depth,
            positions: self.positions.is_some(),
        };
        if let Some(kept) = store.find(function, hash, &start, &args)
            && fuel >= kept.outcome.fuel
            && self.allocated + kept.outcome.allocated <= MAX_VALUE_BYTES
            && let Some((result, cells)) = Copies::of(&kept.result, usize::MAX)
        {
            if checks() {
                self.check(&store, function, args, calls, &kept)?;
            }
            store.count(|counts| {
                counts.repeated += 1;
                counts.repeated_fuel += kept.outcome.fuel;
            });
            self.repeat(&kept.outcome, cells)?;
            return Ok(result);
        }
        let given: Vec<_> = args.iter().map(|slot| slot.datum.clone()).collect();
        let earlier = self.varies.replace(false);
        let computed = self.outcome(function, args, calls);
        let varies = self.varies.replace(earlier | self.varies.get());
        let (result, outcome) = computed?;
        store.count(|counts| counts.computed += 1);
        let mut functions = store.functions.borrow_mut();
        let known = functions.entry(function.0).or_default();
        known.skipped = varies || outcome.fuel < LEAST_WORK;
        if !known.skipped
            && store.totals.bytes.get() < MAX_KEPT_BYTES
            // Copying the result is only worth it if it costs less than the call.
            && let limit = (outcome.fuel / 4) as usize
            && let ty = self.plan.functions[function.0 as usize].body.result
            && (!ty.is_some_and(|ty| holds_references(self.plan, ty))
                || lists_are_given(&result, &given, limit))
            && let Some((copy, cells)) = Copies::of(&result, limit)
        {
            let kept = Kept {
                start,
                args: given,
                result: copy,
                _cells: cells,
                outcome,
            };
            store.keep(known, hash, kept);
        }
        Ok(result)
    }

    /// Marks the calls that run now as ones that depend on more than their
    /// arguments.
    pub(super) fn varies(&self) {
        self.varies.set(true);
    }

    /// Records the state a successful call leaves in the machine.
    fn outcome(
        &mut self,
        function: FunctionId,
        args: Vec<Slot>,
        calls: usize,
    ) -> Step<(Datum, Outcome)> {
        let (fuel, allocated) = (self.fuel.remaining(), self.allocated);
        let result = self.compute(function, args, calls)?;
        let observed = self.fuel_label.clone();
        let outcome = Outcome {
            branch: self.branch.clone(),
            operands: self.operands.clone(),
            observed,
            reached: self.reached.clone(),
            fuel: fuel - self.fuel.remaining(),
            allocated: self.allocated - allocated,
        };
        Ok((result, outcome))
    }

    /// Leaves the machine as the call left it.
    fn repeat(&mut self, outcome: &Outcome, cells: Vec<Collection>) -> Step<()> {
        self.charge(outcome.fuel)?;
        self.allocated += outcome.allocated;
        self.fuel_label.clone_from(&outcome.observed);
        self.branch.clone_from(&outcome.branch);
        self.operands.clone_from(&outcome.operands);
        self.reached.clone_from(&outcome.reached);
        self.collections.extend(cells);
        Ok(())
    }

    /// Computes a repeated call and panics if it differs from the kept one.
    /// The machine is then as before.
    fn check(
        &mut self,
        store: &Calls,
        function: FunctionId,
        args: Vec<Slot>,
        calls: usize,
        kept: &Kept,
    ) -> Step<()> {
        let id = function.0;
        let (fuel, allocated) = (self.fuel.remaining(), self.allocated);
        let (branch, operands) = (self.branch.clone(), self.operands.clone());
        let (work, shared) = (self.fuel_label.clone(), self.shared.clone());
        let reached = self.reached.clone();
        let collections = self.collections.len();
        let varies = self.varies.replace(false);
        let checking = store.totals.checking.replace(true);
        let computed = self.outcome(function, args, calls);
        store.totals.checking.set(checking);
        let Ok((result, computed)) = computed else {
            panic!("a repeated call of function {id} failed");
        };
        assert!(
            kept.outcome == computed,
            "different machine state after repeating function {id}"
        );
        assert!(self.shared == shared, "shared result of function {id}");
        assert!(
            !self.varies.get(),
            "function {id} read more than its arguments"
        );
        assert!(
            kept.result == result && Aligned::default().values(&kept.result, &result),
            "different result after repeating function {id}"
        );
        self.collections.truncate(collections);
        self.fuel = Fuel::new(fuel);
        self.allocated = allocated;
        self.varies.set(varies);
        (self.branch, self.operands, self.fuel_label) = (branch, operands, work);
        self.reached = reached;
        Ok(())
    }
}

/// Hashes the arguments of a call, or returns nothing if one of them is a
/// collection that the function could change, or if they are too large. Equal
/// arguments as `same` defines them have the same hash.
fn hash(args: &[Slot]) -> Option<u64> {
    let mut hasher = DefaultHasher::new();
    let mut left = MAX_COMPARED;
    for slot in args {
        if slot.mutable.is_some() || slot.scan_item || slot.datum.has_aliases() {
            return None;
        }
        hash_value(&slot.datum, &mut hasher, &mut left)?;
    }
    Some(hasher.finish())
}

fn hash_value(datum: &Datum, hasher: &mut DefaultHasher, left: &mut usize) -> Option<()> {
    *left = left.checked_sub(1)?;
    std::mem::discriminant(&*datum.value).hash(hasher);
    match &*datum.value {
        Value::Undefined | Value::Null => {}
        Value::Bool(value) => value.hash(hasher),
        Value::Int(value) | Value::Time(value) | Value::Date(value) => value.hash(hasher),
        Value::Number(value) => value.bits().hash(hasher),
        Value::Decimal { coefficient, scale } => (coefficient, scale).hash(hasher),
        Value::Enum(tag) => tag.hash(hasher),
        Value::Text(text) | Value::Principal(text) => {
            let bytes = text.index_key();
            bytes.len().hash(hasher);
            bytes[..bytes.len().min(64)].hash(hasher);
        }
        Value::Reference(Reference::Row(row) | Reference::Field { row, .. }) => row.id.hash(hasher),
        Value::Reference(Reference::Handle(id)) => id.hash(hasher),
        Value::Some(value) => hash_value(value, hasher, left)?,
        Value::Union { tag, payload } => {
            tag.hash(hasher);
            hash_value(payload, hasher, left)?;
        }
        Value::Record(fields) => {
            for (key, value) in fields {
                key.hash(hasher);
                hash_value(value, hasher, left)?;
            }
        }
        _ => Rc::as_ptr(&datum.value).hash(hasher),
    }
    Some(())
}

/// Whether two arguments are the same for a function. Lists and other large
/// values are so only if they are the same allocation, since comparing them
/// could cost more than the call. A list search also depends on that.
fn same(a: &Datum, b: &Datum) -> bool {
    if a.label != b.label || !a.same_shape(b) {
        return false;
    }
    if Rc::ptr_eq(&a.value, &b.value) {
        return true;
    }
    match (&*a.value, &*b.value) {
        (Value::Text(a), Value::Text(b)) | (Value::Principal(a), Value::Principal(b)) => {
            a.index_key().len() <= MAX_TEXT && a == b
        }
        (Value::Some(a), Value::Some(b)) => same(a, b),
        (
            Value::Union { tag, payload },
            Value::Union {
                tag: other,
                payload: value,
            },
        ) => tag == other && same(payload, value),
        (Value::Record(a), Value::Record(b)) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b.iter())
                    .all(|((a, value), (b, other))| a == b && same(value, other))
        }
        (
            a @ (Value::Undefined
            | Value::Null
            | Value::Bool(_)
            | Value::Int(_)
            | Value::Number(_)
            | Value::Decimal { .. }
            | Value::Time(_)
            | Value::Date(_)
            | Value::Enum(_)
            | Value::Reference(
                Reference::Row(_) | Reference::Field { .. } | Reference::Handle(_),
            )),
            b,
        ) => a == b,
        _ => false,
    }
}

/// Copies the collections that a value is an alias of. A later instruction can
/// change them, so each use of a kept result gets its own. Everything else is
/// immutable and stays shared.
struct Copies {
    /// How many values can still be copied.
    left: usize,
    cells: Vec<(Collection, Collection)>,
    /// The copy of each value that holds an alias or is the content of a
    /// collection, and how many places hold it. The copy is absent while it is
    /// made.
    values: HashMap<*const Value, (Option<Rc<Value>>, usize)>,
}

impl Copies {
    /// Returns nothing if the value is larger than `limit`, or if something
    /// outside of it holds one of its collections. A change of a collection
    /// costs more while something else holds its content, so the copy needs as
    /// many holders as the original has.
    fn of(value: &Datum, limit: usize) -> Option<(Datum, Vec<Collection>)> {
        if !value.has_aliases() {
            return Some((value.clone(), Vec::new()));
        }
        let mut copies = Self {
            left: limit,
            cells: Vec::new(),
            values: HashMap::new(),
        };
        let copy = copies.datum(value)?;
        let held_inside = copies.cells.iter().all(|(cell, _)| {
            let content = &cell.borrow().datum.value;
            let known = copies.values.get(&Rc::as_ptr(content));
            known.is_some_and(|(_, holders)| Rc::strong_count(content) == *holders)
        });
        if !held_inside {
            return None;
        }
        let cells = copies.cells.into_iter().map(|(_, copy)| copy).collect();
        Some((copy, cells))
    }

    fn datum(&mut self, source: &Datum) -> Option<Datum> {
        self.left = self.left.checked_sub(1)?;
        if !source.has_aliases() {
            return Some(source.clone());
        }
        // The collection comes first, so that its content is known when the
        // value refers to it.
        let alias = match &source.alias {
            Some(alias) => Some(Rc::downgrade(&self.cell(&alias.upgrade()?)?)),
            None => None,
        };
        let value = self.value(&source.value, false)?;
        let mut copy = source.clone();
        (copy.value, copy.alias) = (value, alias);
        Some(copy)
    }

    fn cell(&mut self, source: &Collection) -> Option<Collection> {
        if let Some((_, copy)) = self.cells.iter().find(|(cell, _)| Rc::ptr_eq(cell, source)) {
            return Some(copy.clone());
        }
        let local = source.borrow();
        if local.rows.is_some() {
            return None;
        }
        let copy = Rc::new(RefCell::new(LocalCollection {
            // Replaced below. A collection can hold an alias of itself.
            datum: Datum::new(Value::Undefined, local.datum.label.clone()),
            index: local.index.clone(),
            capacity: local.capacity,
            deepest: None,
            depth: OnceCell::new(),
            rows: None,
        }));
        self.cells.push((source.clone(), copy.clone()));
        let content = self.value(&local.datum.value, true)?;
        let mut datum = local.datum.clone();
        datum.value = content;
        // What explains the depth can hold the content of a nested collection.
        let deepest = match &local.deepest {
            Some(child) => Some(self.datum(child)?),
            None => None,
        };
        let depth = match local.depth.get() {
            Some(value) => OnceCell::from(self.value(value, false)?),
            None => OnceCell::new(),
        };
        let mut new = copy.borrow_mut();
        (new.datum, new.deepest, new.depth) = (datum, deepest, depth);
        drop(new);
        Some(copy)
    }

    /// Copies a value if it is the content of a collection or holds an alias.
    fn value(&mut self, source: &Rc<Value>, content: bool) -> Option<Rc<Value>> {
        let at = Rc::as_ptr(source);
        if let Some((copy, holders)) = self.values.get_mut(&at) {
            *holders += 1;
            return copy.clone();
        }
        if !content && !source.children().any(Datum::has_aliases) {
            return Some(source.clone());
        }
        self.values.insert(at, (None, 1));
        let mut data = (**source).clone();
        data.visit_children_mut(|child| {
            *child = self.datum(child).ok_or_else(Failure::invalid_value)?;
            Ok(())
        })
        .ok()?;
        let copy = Rc::new(data);
        self.values.get_mut(&at)?.0 = Some(copy.clone());
        Some(copy)
    }
}

/// Whether a value of this type can hold a list of references. `Positions`
/// finds such a list by its address, so a kept one would cost less to search
/// than the new one of a computed call.
fn holds_references(plan: &ExecutablePlan, ty: TypeId) -> bool {
    let mut visited = HashSet::new();
    let mut pending = vec![(ty, false)];
    while let Some((ty, listed)) = pending.pop() {
        if !visited.insert((ty.0, listed)) {
            continue;
        }
        match plan.types.get(ty.0 as usize) {
            Some(TypeDef::Reference { kind }) => {
                if listed || matches!(kind, RefKind::PatternRef { .. }) {
                    return true;
                }
            }
            Some(TypeDef::Array { element } | TypeDef::Set { element }) => {
                pending.push((*element, true));
            }
            Some(TypeDef::Optional { value } | TypeDef::Available { value }) => {
                pending.push((*value, listed));
            }
            Some(TypeDef::Union { cases }) => {
                pending.extend(cases.values().map(|ty| (*ty, listed)));
            }
            Some(TypeDef::Record { fields }) => {
                pending.extend(fields.values().map(|field| (field.ty, false)));
            }
            Some(TypeDef::Row { fields }) => {
                pending.extend(fields.values().map(|field| (field.ty, false)));
            }
            Some(TypeDef::Map { key, value }) => pending.extend([(*key, false), (*value, false)]),
            Some(_) => {}
            None => return true,
        }
    }
    false
}

/// Whether each list of references in a result is one that the arguments hold,
/// and which a computed call gives back too. A list that can still change has
/// no positions, and `Copies` copies it.
fn lists_are_given(result: &Datum, args: &[Datum], limit: usize) -> bool {
    let mut given = HashSet::new();
    let mut pending: Vec<_> = args.iter().collect();
    while let Some(value) = pending.pop() {
        if matches!(*value.value, Value::Array(_)) {
            given.insert(Rc::as_ptr(&value.value));
        } else {
            pending.extend(value.children());
        }
    }
    let mut left = limit;
    let mut cells = HashSet::new();
    let mut pending = vec![result.clone()];
    while let Some(value) = pending.pop() {
        if let Some(cell) = value.alias.as_ref().and_then(std::rc::Weak::upgrade)
            && cells.insert(Rc::as_ptr(&cell))
        {
            pending.extend(cell.borrow().datum.children().cloned());
        }
        let Some(rest) = left.checked_sub(1) else {
            return false;
        };
        left = rest;
        if given.contains(&Rc::as_ptr(&value.value)) {
            continue;
        }
        if !value.has_aliases()
            && let Value::Array(items) = &*value.value
            && items
                .iter()
                .any(|item| matches!(*item.value, Value::Reference(_)))
        {
            return false;
        }
        pending.extend(value.children().cloned());
    }
    true
}

/// Compares what a later instruction can observe of two equal values besides
/// their data: the depths, the cursors and the collections.
#[derive(Default)]
struct Aligned(Vec<(Collection, Collection)>);

impl Aligned {
    fn values(&mut self, a: &Datum, b: &Datum) -> bool {
        let cells = |value: &Datum| value.alias.as_ref().and_then(std::rc::Weak::upgrade);
        a.same_shape(b)
            && match (cells(a), cells(b)) {
                (None, None) => true,
                (Some(a), Some(b)) => self.cells(a, b),
                _ => false,
            }
            && (Rc::ptr_eq(&a.value, &b.value) && !a.has_aliases()
                || a.children()
                    .zip(b.children())
                    .all(|(a, b)| self.values(a, b)))
    }

    fn cells(&mut self, a: Collection, b: Collection) -> bool {
        if let Some((x, y)) = self
            .0
            .iter()
            .find(|(x, y)| Rc::ptr_eq(x, &a) || Rc::ptr_eq(y, &b))
        {
            return Rc::ptr_eq(x, &a) && Rc::ptr_eq(y, &b);
        }
        self.0.push((a.clone(), b.clone()));
        let (a, b) = (a.borrow(), b.borrow());
        a.capacity == b.capacity
            && a.index == b.index
            && a.datum == b.datum
            && Rc::strong_count(&a.datum.value) == Rc::strong_count(&b.datum.value)
            && self.values(&a.datum, &b.datum)
            // A refusal for the depth takes the labels in this element.
            && match (&a.deepest, &b.deepest) {
                (None, None) => true,
                (Some(a), Some(b)) => a == b && self.values(a, b),
                _ => false,
            }
    }
}

#[cfg(test)]
mod tests;
