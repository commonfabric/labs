//! Space-local label interning and memoization over immutable entries.

#[cfg(all(target_arch = "wasm32", not(feature = "serde")))]
use crate::index::Index as DictionaryMap;
use std::borrow::{Borrow, Cow};
#[cfg(not(all(target_arch = "wasm32", not(feature = "serde"))))]
use std::collections::HashMap as DictionaryMap;
use std::convert::Infallible;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::clearance::AccessRequirements;
use crate::factored::ExchangeUnits;
use crate::{Clearance, FactoredLabel};

static NEXT_DICTIONARY_ID: AtomicU64 = AtomicU64::new(0);

/// A class identifier scoped to the dictionary that assigned it.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct LabelId {
    dictionary_id: u64,
    index: u32,
}

/// The claim whose subject `principalOf` reads.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PrincipalClaim {
    AuthoredBy,
    AuthoredFor,
    Represents,
}

/// The canonical class shape. Use `resolve` on the dictionary for decisions.
#[derive(Debug, Eq, Hash, PartialEq)]
#[cfg_attr(
    all(target_arch = "wasm32", not(feature = "serde")),
    derive(Ord, PartialOrd)
)]
pub struct LabelClass(pub(crate) FactoredLabel);

/// A class handle with its expiry bindings, if any.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TimedLabel {
    class_id: LabelId,
    // Retain the resolved expression so deadlines stay attached to the exact
    // alternatives and exchange components they govern.
    resolved: Option<Arc<FactoredLabel>>,
}

impl TimedLabel {
    /// Returns the class identifier, independent of absolute deadlines.
    pub fn class_id(&self) -> LabelId {
        self.class_id
    }
}

/// What led to a result: the limits of all inputs, and the certificates that
/// every one of them has. It is not the label of a value. `computed` and
/// `passed_on` in the dictionary give a value its label.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Observed(Option<TimedLabel>);

impl Observed {
    /// Whether nothing has been observed yet, not even something public.
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn is_empty(&self) -> bool {
        self.0.is_none()
    }
}

/// What put an unchanged value in its place.
#[derive(Clone, Copy, Debug)]
pub enum LedBy<'a> {
    /// Data that chose the value.
    Data(&'a Observed),
    /// The label that a plan declares for the place. It depends on no data.
    Declared(&'a TimedLabel),
}

/// Policy and grant revisions at which the current memo entries were computed.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct MemoPosition {
    pub policy: u64,
    pub grants: u64,
}

/// A decision or dictionary operation that could not be completed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KernelFault {
    UnknownLabel(LabelId),
    LabelIdsExhausted,
    InvalidExpiryClause,
    InvalidCaveatClause,
    StaleMemoPosition {
        current: MemoPosition,
        proposed: MemoPosition,
    },
    ClearancePositionMismatch {
        current: MemoPosition,
        clearance: MemoPosition,
    },

    /// A policy in the label could not be evaluated.
    Exchange(crate::ExchangeFailure),
}

impl fmt::Display for KernelFault {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownLabel(id) => write!(formatter, "unknown label ID {id:?}"),
            Self::LabelIdsExhausted => formatter.write_str("label IDs exhausted"),
            Self::InvalidCaveatClause => {
                formatter.write_str("a caveat needs a canonical kind and a clause of its own")
            }
            Self::InvalidExpiryClause => formatter.write_str("expiry must be a singleton clause"),
            Self::StaleMemoPosition { current, proposed } => {
                write!(
                    formatter,
                    "memo position cannot move from {current:?} to {proposed:?}"
                )
            }
            Self::ClearancePositionMismatch { current, clearance } => {
                write!(
                    formatter,
                    "clearance at {clearance:?} requires that position in the dictionary, which is at {current:?}"
                )
            }
            Self::Exchange(failure) => write!(formatter, "policy exchange: {failure:?}"),
        }
    }
}

impl std::error::Error for KernelFault {}

impl From<Infallible> for KernelFault {
    fn from(error: Infallible) -> Self {
        match error {}
    }
}

/// The class that an operation gives for each pair of a dictionary's first
/// classes. It finds a pair by position, where a map would hash or compare both
/// identifiers.
#[derive(Default)]
struct PairTable(Vec<u32>);

impl PairTable {
    /// The classes whose pairs have a place. Unordered pairs take 33 KB together
    /// and ordered ones 64 KB. A space seldom has more classes.
    const CLASSES: u32 = 128;

    /// No class. The table ends long before an index gets this large.
    const EMPTY: u32 = u32::MAX;

    /// The position of an unordered pair. The pairs of the first classes come
    /// first, so a small dictionary has a small table.
    fn place(a: u32, b: u32) -> Option<usize> {
        let (low, high) = (a.min(b) as usize, a.max(b));
        (high < Self::CLASSES).then(|| high as usize * (high as usize + 1) / 2 + low)
    }

    /// The position of an ordered pair, in a table that holds only such pairs.
    fn ordered_place(a: u32, b: u32) -> Option<usize> {
        let high = a.max(b);
        (high < Self::CLASSES).then(|| {
            // The pairs with this highest class follow each other.
            let within = if a < b { a } else { a + b };
            (high * high + within) as usize
        })
    }

    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    fn get(&self, place: usize) -> Option<u32> {
        self.0
            .get(place)
            .copied()
            .filter(|&index| index != Self::EMPTY)
    }

    fn insert(&mut self, place: usize, index: u32) {
        if self.0.len() <= place {
            self.0.resize(place + 1, Self::EMPTY);
        }
        self.0[place] = index;
    }

    fn clear(&mut self) {
        self.0.clear();
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.0.iter().filter(|&&index| index != Self::EMPTY).count()
    }
}

/// In-memory dictionary for one space. Labels retain their meaning as the
/// policy and grant snapshots advance.
pub struct LabelDictionary {
    dictionary_id: u64,
    labels: Vec<Arc<LabelClass>>,
    ids: DictionaryMap<Arc<LabelClass>, LabelId>,
    exchange_units: ExchangeUnits,
    policies: Vec<crate::ModulePolicy>,
    position: MemoPosition,
    // Actual kernel results, including joins that drop integrity. Joins are most
    // of the label work inside a row expression.
    first_joins: PairTable,
    joins: DictionaryMap<(LabelId, LabelId), LabelId>,
    // Results of `observe`, by value and observation.
    observed: PairTable,
    writes: DictionaryMap<(LabelId, LabelId), bool>,
    // The sink alternates viewer and display checks over the same fields.
    recent: [Option<(LabelId, Arc<AccessRequirements>, bool)>; 2],
    access_time: Option<u64>,
    access: DictionaryMap<(LabelId, Arc<AccessRequirements>), bool>,
    /// What [`Self::traced`] records while it runs a computation.
    trace: Option<Trace>,
}

/// The labels that a computation used, in the order of their first use.
pub struct Trace {
    labels: Vec<TimedLabel>,
    /// The same labels, to find one without a search. Each deadline of a class counts.
    known: DictionaryMap<(LabelId, Option<Arc<FactoredLabel>>), ()>,
}

impl Trace {
    fn new() -> Self {
        Self {
            labels: vec![],
            known: DictionaryMap::new(),
        }
    }

    fn note(&mut self, label: &TimedLabel) {
        let key = (label.class_id, label.resolved.clone());
        if self.known.insert(key, ()).is_none() {
            self.labels.push(label.clone());
        }
    }
}

impl Default for LabelDictionary {
    fn default() -> Self {
        Self::new()
    }
}

/// The subjects that the claims seen so far name.
enum Subject {
    None,
    One(String),
    Several,
}

impl PrincipalClaim {
    /// The subject that `atom` names, if it answers this question.
    fn subject(self, atom: &crate::IntegrityAtom) -> Option<&String> {
        use crate::IntegrityAtom;
        match (self, atom) {
            // Direct authorship also answers the weaker question.
            (
                PrincipalClaim::AuthoredBy | PrincipalClaim::AuthoredFor,
                IntegrityAtom::AuthoredBy { sender, .. },
            ) => Some(sender),
            (PrincipalClaim::AuthoredFor, IntegrityAtom::AuthoredFor { principal, .. }) => {
                Some(principal)
            }
            (PrincipalClaim::Represents, IntegrityAtom::RepresentsPrincipal { subject }) => {
                Some(subject)
            }
            _ => None,
        }
    }
}

/// Adds the subjects that the claims of one label name.
fn named_in(label: &FactoredLabel, claim: PrincipalClaim, mut found: Subject) -> Subject {
    for atom in label.integrity() {
        if let Some(name) = claim.subject(atom) {
            found = match found {
                Subject::None => Subject::One(name.clone()),
                Subject::One(previous) if previous == *name => Subject::One(previous),
                _ => Subject::Several,
            };
        }
    }
    found
}

impl LabelDictionary {
    /// Starts a dictionary with the empty label already interned.
    pub fn new() -> Self {
        let dictionary_id = NEXT_DICTIONARY_ID
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .expect("dictionary IDs exhausted");
        Self::with_id(dictionary_id)
    }

    fn with_id(dictionary_id: u64) -> Self {
        let public = Arc::new(LabelClass(FactoredLabel::default()));
        let mut dictionary = Self {
            dictionary_id,
            labels: vec![Arc::clone(&public)],
            ids: DictionaryMap::new(),
            exchange_units: ExchangeUnits::new(),
            policies: Vec::new(),
            position: MemoPosition::default(),
            first_joins: PairTable::default(),
            joins: DictionaryMap::new(),
            observed: PairTable::default(),
            writes: DictionaryMap::new(),
            recent: [None, None],
            access_time: None,
            access: DictionaryMap::new(),
            trace: None,
        };
        let id = LabelId {
            dictionary_id,
            index: 0,
        };
        dictionary.remember_class(public, id);
        dictionary
    }

    /// Runs `compute` and records the labels that it uses. A browser records none: it
    /// leaves the decisions that need them to the server.
    pub fn traced<T>(&mut self, compute: impl FnOnce(&mut Self) -> T) -> (T, Trace) {
        let outer = self.start_trace();
        let result = compute(self);
        (result, self.end_trace(outer))
    }

    /// Starts an empty record and returns the one that it replaces.
    fn start_trace(&mut self) -> Option<Trace> {
        self.trace.replace(Trace::new())
    }

    /// Ends the record and goes on with `outer`, which also gets its labels.
    fn end_trace(&mut self, outer: Option<Trace>) -> Trace {
        let used = std::mem::replace(&mut self.trace, outer).unwrap_or_else(Trace::new);
        if let Some(outer) = &mut self.trace {
            for label in &used.labels {
                outer.note(label);
            }
        }
        used
    }

    /// Joins the labels of `trace` that `clearance` meets. This is the label of what a
    /// reader is told in place of a value that they may not read: it depends on
    /// everything that they read on the way. The joined label of the value does not tell
    /// this, since a clause for one person absorbs a clause for that person and another
    /// one. The result has no integrity. A label that was joined before the trace began
    /// counts only as the whole.
    pub fn met(&mut self, trace: &Trace, clearance: &Clearance) -> Result<TimedLabel, KernelFault> {
        let mut met = FactoredLabel::default();
        for label in &trace.labels {
            met = self.met_too(met, label, clearance)?;
        }
        self.intern_label(met)
    }

    /// Joins `label` to `met` if `clearance` meets it.
    fn met_too(
        &mut self,
        met: FactoredLabel,
        label: &TimedLabel,
        clearance: &Clearance,
    ) -> Result<FactoredLabel, KernelFault> {
        let trace = self.trace.take();
        let allowed = self.can_access_id(clearance, label);
        self.trace = trace;
        if !allowed? {
            return Ok(met);
        }
        // The evidence of a label can release a clause, and is not kept.
        match self.resolve(label)?.exchange(&self.policies, &[]) {
            Ok(released) => Ok(met.join(&released)),
            Err(failure) => Err(KernelFault::Exchange(failure)),
        }
    }

    /// Runs `prepare` without a record of the labels that it uses. A computation does
    /// not depend on them until it uses the values that have them.
    /// The functions below do this without the closure, which the tool that translates
    /// them for the proofs does not support.
    pub fn untraced<T>(&mut self, prepare: impl FnOnce(&mut Self) -> T) -> T {
        let trace = self.trace.take();
        let result = prepare(self);
        self.trace = trace;
        result
    }

    /// Records a label that a computation uses without joining it to another one.
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn note(&mut self, _label: &TimedLabel) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(trace) = &mut self.trace {
            trace.note(_label);
        }
    }

    /// Returns the empty confidentiality and integrity label for this dictionary.
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn public(&self) -> TimedLabel {
        TimedLabel {
            class_id: LabelId {
                dictionary_id: self.dictionary_id,
                index: 0,
            },
            resolved: None,
        }
    }

    /// Invalidates memo entries when either revision advances. The caller
    /// must supply clearance from the policy and grant snapshots in use.
    pub fn advance_positions(&mut self, proposed: MemoPosition) -> Result<(), KernelFault> {
        let current = self.position;
        if proposed.policy < current.policy || proposed.grants < current.grants {
            return Err(KernelFault::StaleMemoPosition { current, proposed });
        }
        if proposed != current {
            self.position = proposed;
            self.first_joins.clear();
            self.joins.clear();
            self.observed.clear();
            self.writes.clear();
            self.recent = [None, None];
            self.access.clear();
            self.access_time = None;
        }
        Ok(())
    }

    /// Interns a validated class and retains the resolved deadlines on the returned label.
    pub fn intern(
        &mut self,
        label: impl TryInto<FactoredLabel, Error: Into<KernelFault>>,
    ) -> Result<TimedLabel, KernelFault> {
        match label.try_into() {
            Ok(label) => self.intern_label(label),
            Err(fault) => Err(fault.into()),
        }
    }

    fn intern_label(&mut self, label: FactoredLabel) -> Result<TimedLabel, KernelFault> {
        if label == FactoredLabel::default() {
            return Ok(self.public());
        }
        let (shape, resolved) = if label.has_deadlines() {
            (label.class_shape(), Some(Arc::new(label)))
        } else {
            (label, None)
        };
        let class_id = self.intern_class(LabelClass(shape))?;
        Ok(TimedLabel { class_id, resolved })
    }

    fn intern_class(&mut self, mut class: LabelClass) -> Result<LabelId, KernelFault> {
        if let Some(id) = self.known_class(&class) {
            return Ok(id);
        }
        let Ok(index) = u32::try_from(self.labels.len()) else {
            return Err(KernelFault::LabelIdsExhausted);
        };
        let id = LabelId {
            dictionary_id: self.dictionary_id,
            index,
        };
        class.0.intern_exchange_units(&mut self.exchange_units);
        let class = Arc::new(class);
        self.remember_class(Arc::clone(&class), id);
        self.labels.push(class);
        Ok(id)
    }

    // Each function from here to `remember_access` makes one call to a map. The
    // proofs about this dictionary assume of a map only that it returns what was
    // last put under an equal key.

    fn known_class(&self, class: &LabelClass) -> Option<LabelId> {
        self.ids.get(class).copied()
    }

    fn remember_class(&mut self, class: Arc<LabelClass>, id: LabelId) {
        self.ids.insert(class, id);
    }

    fn known_join(&self, key: (LabelId, LabelId)) -> Option<LabelId> {
        self.joins.get(&key).copied()
    }

    fn remember_join(&mut self, key: (LabelId, LabelId), joined: LabelId) {
        self.joins.insert(key, joined);
    }

    fn known_write(&self, key: (LabelId, LabelId)) -> Option<bool> {
        self.writes.get(&key).copied()
    }

    fn remember_write(&mut self, key: (LabelId, LabelId), fits: bool) {
        self.writes.insert(key, fits);
    }

    fn known_access(&self, key: &(LabelId, Arc<AccessRequirements>)) -> Option<bool> {
        self.access.get(key).copied()
    }

    fn remember_access(&mut self, key: (LabelId, Arc<AccessRequirements>), allowed: bool) {
        self.access.insert(key, allowed);
    }

    /// Looks up a local class or faults on an unknown or foreign identifier.
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn get(&self, id: LabelId) -> Result<&LabelClass, KernelFault> {
        if id.dictionary_id != self.dictionary_id {
            return Err(KernelFault::UnknownLabel(id));
        }
        match self.labels.get(id.index as usize) {
            Some(class) => Ok(class),
            None => Err(KernelFault::UnknownLabel(id)),
        }
    }

    /// Resolves the immutable label, including any deadlines bound to this handle.
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn resolve<'a>(&'a self, label: &'a TimedLabel) -> Result<&'a FactoredLabel, KernelFault> {
        let class = self.get(label.class_id)?;
        Ok(match &label.resolved {
            Some(resolved) => resolved,
            None => &class.0,
        })
    }

    /// Returns who may read a class: its label without the integrity.
    pub fn readers(&self, id: LabelId) -> Result<FactoredLabel, KernelFault> {
        Ok(self.get(id)?.0.without_integrity())
    }

    /// RULING-PENDING(LABEL-104) Reads one distinct visible subject across
    /// the projected fields. The observation includes link and control labels.
    pub fn principal_of<'a>(
        &mut self,
        clearance: &Clearance,
        fields: impl IntoIterator<Item = &'a TimedLabel>,
        observation: &TimedLabel,
        claim: PrincipalClaim,
    ) -> Result<(Option<String>, TimedLabel), KernelFault> {
        let mut found = Subject::None;
        let mut result = self.public();
        for field in fields {
            result = self.join_ids(&result, field)?;
            if self.can_access_id(clearance, field)? {
                found = named_in(self.resolve(field)?, claim, found);
            }
        }
        let label = self.join_ids(&result, observation)?;
        match found {
            Subject::One(name) => Ok((Some(name), label)),
            Subject::None | Subject::Several => Ok((None, label)),
        }
    }

    /// Adds an input to what a result depends on.
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn depend(&mut self, on: &mut Observed, input: &TimedLabel) -> Result<(), KernelFault> {
        let Some(before) = &mut on.0 else {
            *on = self.observed(input)?;
            return Ok(());
        };
        let (place, cached) = self.lookup_join(before, input);
        if let Some(index) = cached {
            // Both handles are local and have no deadlines. Only the class changes.
            before.class_id.index = index;
        } else {
            *before = self.join_other(before, input, place)?;
        }
        Ok(())
    }

    /// What a result depends on that has this one input.
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn observed(&mut self, input: &TimedLabel) -> Result<Observed, KernelFault> {
        // A self-join removes the claims about this value alone, such as its
        // author. An input without evidence already has that form.
        let label = if self.resolve(input)?.integrity().is_empty() {
            self.note(input);
            input.clone()
        } else {
            self.join_ids(input, input)?
        };
        Ok(Observed(Some(label)))
    }

    /// Adds the dependencies of the operands to those of the branch. Each
    /// side already excludes claims about a single value.
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn combined(
        &mut self,
        branch: &Observed,
        operands: &Observed,
    ) -> Result<Observed, KernelFault> {
        let Some(added) = &operands.0 else {
            if let Some(before) = &branch.0 {
                self.resolve(before)?;
                self.note(before);
            }
            return Ok(branch.clone());
        };
        if let Some(before) = &branch.0 {
            return Ok(Observed(Some(self.join_ids(before, added)?)));
        }
        self.resolve(added)?;
        self.note(added);
        Ok(operands.clone())
    }

    /// What a result depends on that has one public input without a certificate.
    pub fn observed_public(&self) -> Observed {
        Observed(Some(self.public()))
    }

    /// Takes away the certificates that `other` lacks. It adds no limits.
    pub fn certify_together(
        &mut self,
        on: &mut Observed,
        other: &Observed,
    ) -> Result<(), KernelFault> {
        if let (Some(label), Some(other)) = (&mut on.0, &other.0) {
            *label = self.shared_integrity(label, other)?;
        }
        Ok(())
    }

    /// The label of a new value.
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn computed(&self, from: &Observed) -> TimedLabel {
        from.0.clone().unwrap_or_else(|| self.public())
    }

    /// The label of an unchanged value. It keeps the evidence about the value,
    /// and what led to it adds only limits (§8.9.2). With several sources of one
    /// equal value, it keeps the evidence that all of them have.
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn passed_on(
        &mut self,
        sources: &[&TimedLabel],
        by: LedBy<'_>,
    ) -> Result<TimedLabel, KernelFault> {
        let Some((&first, others)) = sources.split_first() else {
            return Ok(match by {
                LedBy::Data(observed) => self.computed(observed),
                LedBy::Declared(declared) => {
                    let trace = self.trace.take();
                    let label = self.join_ids(declared, declared);
                    self.trace = trace;
                    label?
                }
            });
        };
        self.resolve(first)?;
        let label = if others.is_empty() {
            Cow::Borrowed(first)
        } else {
            Cow::Owned(self.common_source(first, others)?)
        };
        match by {
            LedBy::Data(Observed(None)) => Ok(label.into_owned()),
            LedBy::Data(Observed(Some(observed))) => self.observe(&label, observed),
            LedBy::Declared(declared) => self.declare(&label, declared),
        }
    }

    /// The label of a value that a handle or a container with the label `through`
    /// leads to.
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn passed_through(
        &mut self,
        value: &TimedLabel,
        through: &TimedLabel,
    ) -> Result<TimedLabel, KernelFault> {
        let through = self.observed(through)?;
        self.passed_on(&[value], LedBy::Data(&through))
    }

    /// The label of a result with the label `value` after `led_by` led to it. The
    /// result keeps only the certificates that everything that led to it has.
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn joined_by(
        &mut self,
        value: &TimedLabel,
        led_by: &Observed,
    ) -> Result<TimedLabel, KernelFault> {
        if led_by.is_empty() {
            self.resolve(value)?;
            return Ok(value.clone());
        }
        let mut all = led_by.clone();
        self.depend(&mut all, value)?;
        Ok(self.computed(&all))
    }

    /// Keeps only the evidence shared by all sources of the same value.
    #[inline(never)]
    fn common_source<T: Borrow<TimedLabel>>(
        &mut self,
        first: &TimedLabel,
        others: &[T],
    ) -> Result<TimedLabel, KernelFault> {
        let mut label = first.clone();
        for source in others {
            label = self.common_pair(&label, source.borrow())?;
        }
        Ok(label)
    }

    fn common_pair(
        &mut self,
        first: &TimedLabel,
        second: &TimedLabel,
    ) -> Result<TimedLabel, KernelFault> {
        self.note(first);
        self.note(second);
        let theirs = self.resolve(second)?;
        let ours = self.resolve(first)?;
        let mut integrity = ours.integrity().to_vec();
        integrity.retain(|atom| theirs.integrity().contains(atom));
        let joined = ours.join(theirs);
        self.intern_label(FactoredLabel::new(
            crate::Label {
                confidentiality: joined.confidentiality().to_vec(),
                integrity,
            },
            joined.exchange_units().to_vec(),
        )?)
    }

    /// Gives a computed text the claims about who wrote and entered `source`. The
    /// operation must be one that leaves the text as its writer wrote it (§8.7.2).
    pub fn with_writer(
        &mut self,
        computed: &TimedLabel,
        source: &TimedLabel,
    ) -> Result<TimedLabel, KernelFault> {
        let mut integrity = self.resolve(source)?.integrity().to_vec();
        integrity.retain(|atom| atom.names_writer());
        let result = self.resolve(computed)?;
        if integrity.is_empty() {
            return Ok(computed.clone());
        }
        integrity.extend_from_slice(result.integrity());
        let label = FactoredLabel::new(
            crate::Label {
                confidentiality: result.confidentiality().to_vec(),
                integrity,
            },
            result.exchange_units().to_vec(),
        )?;
        self.intern_label(label)
    }

    /// Whether a label restricts no reader. Its integrity does not matter.
    pub fn is_public(&self, label: &TimedLabel) -> bool {
        self.resolve(label).is_ok_and(FactoredLabel::is_public)
    }

    /// Adds the confidentiality of an observation to an unchanged value. Evidence
    /// of a transformation releases what the operation read. It cannot release
    /// an observation, so a value loses it under one that has a module policy.
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn observe(
        &mut self,
        value: &TimedLabel,
        observation: &TimedLabel,
    ) -> Result<TimedLabel, KernelFault> {
        self.note(value);
        self.note(observation);
        let place = self
            .first_pair(value, observation)
            .and_then(|(a, b)| PairTable::ordered_place(a, b));
        if let Some(index) = place.and_then(|place| self.observed.get(place)) {
            return Ok(self.first_class(index));
        }
        self.observe_anew(value, observation, place)
    }

    /// Computes an observation, and remembers it if it has a place.
    #[cold]
    #[inline(never)]
    fn observe_anew(
        &mut self,
        value: &TimedLabel,
        observation: &TimedLabel,
        place: Option<usize>,
    ) -> Result<TimedLabel, KernelFault> {
        let observed = self.restrict(value, observation, true)?;
        if let Some(place) = place {
            self.observed.insert(place, observed.class_id.index);
        }
        Ok(observed)
    }

    /// Takes away the integrity that `other` lacks, as a join does, but adds none
    /// of its confidentiality.
    pub fn shared_integrity(
        &mut self,
        label: &TimedLabel,
        other: &TimedLabel,
    ) -> Result<TimedLabel, KernelFault> {
        self.resolve(other)?;
        if self.resolve(label)?.integrity().is_empty() {
            return Ok(label.clone());
        }
        let joined = self.join_ids(label, other)?;
        let integrity = self.resolve(&joined)?.integrity().to_vec();
        let original = self.resolve(label)?;
        let label = FactoredLabel::new(
            crate::Label {
                confidentiality: original.confidentiality().to_vec(),
                integrity,
            },
            original.exchange_units().to_vec(),
        )?;
        self.intern_label(label)
    }

    /// Adds the label that a plan declares for the place of an unchanged value.
    /// It depends on no data, so the value keeps all its integrity. A computation uses
    /// the result when it uses the value.
    pub fn declare(
        &mut self,
        value: &TimedLabel,
        declared: &TimedLabel,
    ) -> Result<TimedLabel, KernelFault> {
        let trace = self.trace.take();
        let label = self.restrict(value, declared, false);
        self.trace = trace;
        label
    }

    fn restrict(
        &mut self,
        value: &TimedLabel,
        observation: &TimedLabel,
        observed: bool,
    ) -> Result<TimedLabel, KernelFault> {
        let original = self.resolve(value)?;
        if original.integrity().is_empty() {
            return self.join_ids(value, observation);
        }
        let observation = self.resolve(observation)?;
        if observation.is_public() {
            return Ok(value.clone());
        }
        let joined = original.join(observation);
        let mut integrity = original.integrity().to_vec();
        if observed && observation.has_module_policy() {
            integrity.retain(|atom| !matches!(atom, crate::IntegrityAtom::TransformedBy(_)));
        }
        self.intern_label(FactoredLabel::new(
            crate::Label {
                confidentiality: joined.confidentiality().to_vec(),
                integrity,
            },
            joined.exchange_units().to_vec(),
        )?)
    }

    /// The positions of two classes of this dictionary, if neither handle has
    /// deadlines of its own.
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    fn first_pair(&self, left: &TimedLabel, right: &TimedLabel) -> Option<(u32, u32)> {
        let own = |label: &TimedLabel| {
            label.resolved.is_none() && label.class_id.dictionary_id == self.dictionary_id
        };
        (own(left) && own(right)).then_some((left.class_id.index, right.class_id.index))
    }

    /// The handle of a class whose position this dictionary has remembered.
    fn first_class(&self, index: u32) -> TimedLabel {
        TimedLabel {
            class_id: LabelId {
                dictionary_id: self.dictionary_id,
                index,
            },
            resolved: None,
        }
    }

    /// Whether `join_ids` has computed that `left` joined with `right` is `left`
    /// again. Without a remembered result the answer is `false`. No property of
    /// the two labels can stand in for the result: a join with the same label,
    /// or with the public one, drops the claims about a single value. While
    /// [`Self::traced`] records, the answer is `false` too, so that the join records
    /// both labels.
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn absorbs(&self, left: &TimedLabel, right: &TimedLabel) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if self.trace.is_some() {
            return false;
        }
        self.first_pair(left, right).is_some_and(|(a, b)| {
            PairTable::place(a, b).and_then(|place| self.first_joins.get(place)) == Some(a)
        })
    }

    /// Joins confidentiality and integrity, including for two equal handles.
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn join_ids(
        &mut self,
        left: &TimedLabel,
        right: &TimedLabel,
    ) -> Result<TimedLabel, KernelFault> {
        let (place, cached) = self.lookup_join(left, right);
        if let Some(index) = cached {
            return Ok(self.first_class(index));
        }
        self.join_other(left, right, place)
    }

    /// Records both inputs and returns the table position and any known result.
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    fn lookup_join(
        &mut self,
        left: &TimedLabel,
        right: &TimedLabel,
    ) -> (Option<usize>, Option<u32>) {
        self.note(left);
        self.note(right);
        let place = self
            .first_pair(left, right)
            .and_then(|(a, b)| PairTable::place(a, b));
        (place, place.and_then(|place| self.first_joins.get(place)))
    }

    /// Joins two labels whose result has no place, or none yet.
    #[inline(never)]
    fn join_other(
        &mut self,
        left: &TimedLabel,
        right: &TimedLabel,
        place: Option<usize>,
    ) -> Result<TimedLabel, KernelFault> {
        if left.resolved.is_some() || right.resolved.is_some() {
            return self.intern_label(self.resolve(left)?.join(self.resolve(right)?));
        }
        if let Some(place) = place {
            let joined = self.intern_label(self.resolve(left)?.join(self.resolve(right)?))?;
            self.first_joins.insert(place, joined.class_id.index);
            return Ok(joined);
        }
        let (a, b) = (left.class_id, right.class_id);
        let key = (a.min(b), a.max(b));
        if let Some(joined) = self.known_join(key) {
            return Ok(TimedLabel {
                class_id: joined,
                resolved: None,
            });
        }
        let joined = self.resolve(left)?.join(self.resolve(right)?);
        let joined = self.intern_label(joined)?;
        self.remember_join(key, joined.class_id);
        Ok(joined)
    }

    /// Replaces the authenticated policy snapshot and invalidates its dependent decisions.
    pub fn install_exchange(&mut self, records: Vec<crate::ModulePolicy>) {
        if self.policies != records {
            self.policies = records;
            self.writes.clear();
            self.recent = [None, None];
            self.access.clear();
        }
    }

    /// Adds a value-bound record to a stored result without persisting any exchange.
    pub fn stamp(
        &mut self,
        value: &TimedLabel,
        inputs: &[TimedLabel],
        operation: &crate::Operation,
    ) -> Result<TimedLabel, KernelFault> {
        let value = self.resolve(value)?;
        let stamped = value.transformed(self.resolve_all(inputs)?, operation);
        self.intern_label(stamped)
    }

    fn resolve_all(&self, labels: &[TimedLabel]) -> Result<Vec<FactoredLabel>, KernelFault> {
        let mut resolved = Vec::with_capacity(labels.len());
        for label in labels {
            resolved.push(self.resolve_owned(label)?);
        }
        Ok(resolved)
    }

    fn resolve_owned(&self, label: &TimedLabel) -> Result<FactoredLabel, KernelFault> {
        Ok(self.resolve(label)?.clone())
    }

    /// Resolves intrinsic releases on the exact result before any further derivation.
    pub fn transformed(
        &mut self,
        value: &TimedLabel,
        inputs: &[TimedLabel],
        operation: &crate::Operation,
    ) -> Result<TimedLabel, KernelFault> {
        let stamped = self.stamp(value, inputs, operation)?;
        let released = match self.resolve(&stamped)?.exchange(&self.policies, &[]) {
            Ok(Cow::Owned(label)) => label,
            _ => return Ok(stamped),
        };
        self.intern_label(released)
    }

    fn writer_fit(
        &self,
        source: &TimedLabel,
        destination: &TimedLabel,
    ) -> Result<bool, KernelFault> {
        let target = self.resolve(destination)?;
        Ok(self
            .resolve(source)?
            .exchange(&self.policies, &[])
            .is_ok_and(|s| s.fits(target)))
    }

    /// The decisions below answer `false` for a label whose policy cannot be
    /// evaluated. This tells that case from a refusal.
    pub(crate) fn check_exchange(
        &self,
        label: &TimedLabel,
        facts: &[crate::Atom],
    ) -> Result<(), KernelFault> {
        let exchanged = self.resolve(label)?.exchange(&self.policies, facts);
        exchanged.map(drop).map_err(KernelFault::Exchange)
    }

    /// Computes the pinned confidentiality writer-fit decision.
    pub fn can_write_ids(
        &mut self,
        source: &TimedLabel,
        destination: &TimedLabel,
    ) -> Result<bool, KernelFault> {
        if source.resolved.is_some() || destination.resolved.is_some() {
            return self.writer_fit(source, destination);
        }
        let key = (source.class_id, destination.class_id);
        if let Some(fits) = self.known_write(key) {
            return Ok(fits);
        }
        let fits = self.writer_fit(source, destination)?;
        self.remember_write(key, fits);
        Ok(fits)
    }

    /// Tests equivalence in the pinned writer-fit relation and compares integrity.
    pub fn equivalent_ids(
        &mut self,
        left: &TimedLabel,
        right: &TimedLabel,
    ) -> Result<bool, KernelFault> {
        let left = self.resolve(left)?;
        let right = self.resolve(right)?;
        Ok(left.integrity() == right.integrity() && left.confidentiality_equivalent(right))
    }

    /// Checks a write's integrity floor at the current policy and grant position.
    pub fn satisfies_integrity_id(
        &self,
        floor: &Clearance,
        label: &TimedLabel,
    ) -> Result<bool, KernelFault> {
        let label = self.resolve(label)?;
        self.check_clearance_position(floor)?;
        Ok(floor.satisfies_integrity(label, None))
    }

    /// Evaluates clearance at the event or delivery time. Sharing entries only
    /// within the same instant also keeps historical times out of the table.
    pub fn can_access_id(
        &mut self,
        clearance: &Clearance,
        label: &TimedLabel,
    ) -> Result<bool, KernelFault> {
        self.can_access_id_with_value_digest(clearance, label, None)
    }

    /// Checks access with the verified digest of the value being read.
    pub fn can_access_id_with_value_digest(
        &mut self,
        reader: &Clearance,
        label: &TimedLabel,
        value_digest: Option<&str>,
    ) -> Result<bool, KernelFault> {
        self.note(label);
        let resolved = self.resolve(label)?;
        self.check_clearance_position(reader)?;
        if label.class_id.index == 0 && label.resolved.is_none() {
            // The empty class has no confidentiality clauses. A destination
            // can still require integrity, including a value-bound proof.
            return Ok(reader.satisfies_integrity(resolved, value_digest));
        }
        if resolved.has_module_policy() {
            return Ok(reader.allows_with_policies(resolved, &self.policies, value_digest));
        }
        // The same label ID can describe values with different digests.
        if label.resolved.is_some() || reader.uses_trust_closure() || value_digest.is_some() {
            return Ok(reader.allows_with_value_digest(resolved, value_digest));
        }
        self.remembered_access(reader, label)
    }

    /// Answers for a label without deadlines or policies, by a reader without
    /// derivations. Only the clock and the requirements still matter.
    // The only caller runs for each value that is read. A call would add a quarter to
    // the instructions of the most common read.
    #[inline(always)]
    fn remembered_access(
        &mut self,
        reader: &Clearance,
        label: &TimedLabel,
    ) -> Result<bool, KernelFault> {
        if self.access_time != Some(reader.now) {
            self.recent = [None, None];
            self.access.clear();
            self.access_time = Some(reader.now);
        }
        let recent = |entry: &Option<(LabelId, Arc<AccessRequirements>, bool)>| match entry {
            Some((id, requirements, allowed))
                if *id == label.class_id && Arc::ptr_eq(requirements, &reader.requirements) =>
            {
                Some(*allowed)
            }
            _ => None,
        };
        if let Some(allowed) = recent(&self.recent[0]) {
            return Ok(allowed);
        }
        if let Some(allowed) = recent(&self.recent[1]) {
            return Ok(allowed);
        }
        let key = (label.class_id, Arc::clone(&reader.requirements));
        let allowed = if let Some(allowed) = self.known_access(&key) {
            allowed
        } else {
            let allowed = reader.allows(self.resolve(label)?);
            self.remember_access(key, allowed);
            allowed
        };
        self.recent[1] = self.recent[0].take();
        self.recent[0] = Some((label.class_id, Arc::clone(&reader.requirements), allowed));
        Ok(allowed)
    }

    /// Binds a clearance's requirements to the policy and grant snapshots.
    fn check_clearance_position(&self, reader: &Clearance) -> Result<(), KernelFault> {
        if reader.position != self.position {
            return Err(KernelFault::ClearancePositionMismatch {
                current: self.position,
                clearance: reader.position,
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Atom, Label, make_principal};

    #[test]
    fn t_label_39_hidden_missing_and_ambiguous_subjects_and_link_labels() {
        use crate::IntegrityAtom::RepresentsPrincipal;
        let mut labels = LabelDictionary::new();
        let clearance = Clearance::new(&make_principal(0, &[]), &[], MemoPosition::default(), None);
        let mut field = |name: &str, private| {
            labels
                .intern(Label {
                    confidentiality: if private {
                        vec![vec![Atom::User("secret".into())]]
                    } else {
                        vec![]
                    },
                    integrity: if name.is_empty() {
                        vec![]
                    } else {
                        vec![RepresentsPrincipal {
                            subject: name.into(),
                        }]
                    },
                })
                .unwrap()
        };
        let alice = field("alice", false);
        let bob = field("bob", false);
        let private = field("alice", true);
        let other = field("bob", true);
        let missing = field("", true);
        let public = labels.public();
        let mut get = |fields: Vec<&TimedLabel>, link| {
            labels
                .principal_of(&clearance, fields, link, PrincipalClaim::Represents)
                .unwrap()
        };
        let redacted = get(vec![&private], &public);
        assert_eq!(redacted, get(vec![&other], &public));
        assert_eq!(redacted, get(vec![&missing], &public));
        assert_eq!(redacted.0, None);
        assert_eq!(get(vec![&alice, &bob], &public).0, None);
        let (name, label) = get(vec![&alice, &alice], &other);
        assert_eq!(name.as_deref(), Some("alice"));
        assert!(labels.resolve(&label).unwrap().integrity().is_empty());
        assert_eq!(labels.can_write_ids(&label, &public), Ok(false));
        assert_eq!(labels.can_access_id(&clearance, &label), Ok(false));
    }

    /// LABEL-120. The readers come from the computed label alone.
    #[test]
    fn a_text_that_stays_as_written_keeps_who_wrote_and_entered_it() {
        use crate::{IntegrityAtom, links::direct_event};
        let mut labels = LabelDictionary::new();
        let writers = [
            IntegrityAtom::AuthoredBy {
                sender: "did:alice".into(),
                message_id: None,
            },
            IntegrityAtom::AuthoredFor {
                principal: "did:alice".into(),
                delegate: "did:agent".into(),
            },
            direct_event("did:alice".into()),
        ];
        let certified = |name: &str| IntegrityAtom::PolicyCertified {
            policy_id: name.into(),
            enforcer: None,
        };
        let mut text = Label::default();
        text.integrity.extend(writers.clone());
        text.integrity.push(certified("text"));
        let text = labels.intern(text).unwrap();
        let computed = Label {
            integrity: vec![certified("operation")],
            ..readers(&[Atom::User("did:alice".into())])
        };
        let mut expected = computed.clone();
        expected.integrity.extend(writers);
        let computed = labels.intern(computed).unwrap();
        let result = labels.with_writer(&computed, &text).unwrap();
        assert_eq!(result, labels.intern(expected).unwrap());
        // A text without a writer gives the computed label itself.
        assert_eq!(labels.with_writer(&text, &computed).unwrap(), text);
    }

    #[test]
    fn evidence_of_a_transformation_does_not_cover_what_led_to_the_value() {
        use crate::{IntegrityAtom, Operation, PolicyRef, TransformedBy};
        let mut labels = LabelDictionary::new();
        let evidence = IntegrityAtom::TransformedBy(TransformedBy {
            chain: vec![Operation::CustodySeal],
        });
        let author = IntegrityAtom::AuthoredBy {
            sender: "did:alice".into(),
            message_id: None,
        };
        let value = Label {
            integrity: vec![author.clone(), evidence.clone()],
            ..Default::default()
        };
        let value = labels.intern(value).unwrap();
        let policy = Atom::ModulePolicy(Box::new(PolicyRef {
            module: [1; 32],
            symbol: "rules".into(),
            digest: [2; 32],
            space: [3; 32],
        }));
        let person = Atom::User("did:alice".into());
        for (atom, kept) in [(person, true), (policy, false)] {
            let observation = labels.intern(readers(&[atom])).unwrap();
            let observed = labels.observe(&value, &observation).unwrap();
            assert!(!labels.is_public(&observed));
            let observed = labels.resolve(&observed).unwrap();
            assert!(observed.integrity().contains(&author));
            assert_eq!(observed.integrity().contains(&evidence), kept);
            // A plan declares the same label for everybody, whatever the data is.
            let declared = labels.declare(&value, &observation).unwrap();
            assert!(!labels.is_public(&declared));
            let declared = labels.resolve(&declared).unwrap();
            assert!(declared.integrity().contains(&author));
            assert!(declared.integrity().contains(&evidence));
        }
        assert!(labels.is_public(&value));
    }

    /// A certificate of each kind. The match has no case for the rest, so a new
    /// kind of certificate does not compile without an example here.
    #[cfg(not(target_arch = "wasm32"))]
    fn every_certificate() -> Vec<crate::IntegrityAtom> {
        use crate::{ExternalIngest, IntegrityAtom, Operation, TransformedBy};
        fn next(after: Option<&IntegrityAtom>) -> Option<IntegrityAtom> {
            let name = || "did:alice".to_owned();
            Some(match after {
                None => IntegrityAtom::TransformedBy(TransformedBy {
                    chain: vec![Operation::CustodySeal],
                }),
                Some(IntegrityAtom::TransformedBy(_)) => IntegrityAtom::PolicyCertified {
                    policy_id: "checked".into(),
                    enforcer: None,
                },
                Some(IntegrityAtom::PolicyCertified { .. }) => IntegrityAtom::AuthoredBy {
                    sender: name(),
                    message_id: None,
                },
                Some(IntegrityAtom::AuthoredBy { .. }) => {
                    IntegrityAtom::ExternalIngest(ExternalIngest::UrlFetch {
                        url: "https://example.com/".into(),
                        final_url: "https://example.com/".into(),
                        received_at: "2026-01-01T00:00:00Z".into(),
                        value_digest: "sha256:00".into(),
                    })
                }
                Some(IntegrityAtom::ExternalIngest(_)) => IntegrityAtom::RuntimeImage {
                    image_hash: "image".into(),
                },
                Some(IntegrityAtom::RuntimeImage { .. }) => {
                    IntegrityAtom::RepresentsPrincipal { subject: name() }
                }
                Some(IntegrityAtom::RepresentsPrincipal { .. }) => IntegrityAtom::AuthoredFor {
                    principal: name(),
                    delegate: "did:agent".into(),
                },
                Some(IntegrityAtom::AuthoredFor { .. }) => {
                    IntegrityAtom::PromptSlotInfluence(Box::new(crate::PromptSlotInfluence {
                        role: crate::PromptSlotRole::Quote,
                        kernel_name: "kernel".into(),
                        surface: "surface".into(),
                        subject: name(),
                        event_id: None,
                        slot_digest: [1; 32],
                        value_digest: [2; 32],
                        snapshot_digest: None,
                        target_path: None,
                    }))
                }
                Some(IntegrityAtom::PromptSlotInfluence(_)) => {
                    IntegrityAtom::PromptSlotBound(Box::new(crate::CommandCapture {
                        kernel_name: "kernel".into(),
                        subject: name(),
                        surface: "surface".into(),
                        event_id: "event".into(),
                        value_digest: [3; 32],
                    }))
                }
                Some(IntegrityAtom::PromptSlotBound(_)) => return None,
            })
        }
        std::iter::successors(next(None), |atom| next(Some(atom))).collect()
    }

    /// Labels with each certificate alone, with each pair and with none, for
    /// everybody, for one person, under a module's policy and with a deadline.
    #[cfg(not(target_arch = "wasm32"))]
    fn every_label(labels: &mut LabelDictionary) -> Vec<TimedLabel> {
        let certificates = every_certificate();
        let mut integrity = vec![vec![]];
        for (index, first) in certificates.iter().enumerate() {
            integrity.push(vec![first.clone()]);
            for second in &certificates[index + 1..] {
                integrity.push(vec![first.clone(), second.clone()]);
            }
        }
        let policy = Atom::ModulePolicy(Box::new(crate::PolicyRef {
            module: [1; 32],
            symbol: "rules".into(),
            digest: [2; 32],
            space: [3; 32],
        }));
        let limits = [
            Label::default(),
            readers(&[Atom::User("did:alice".into())]),
            readers(&[policy]),
            expires_at(30),
        ];
        let mut all = vec![];
        for limit in limits {
            for integrity in &integrity {
                let label = Label {
                    integrity: integrity.clone(),
                    ..limit.clone()
                };
                all.push(labels.intern(label).unwrap());
            }
        }
        all
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn passing_on_and_computing_give_the_labels_of_the_joins_that_they_replace() {
        let mut labels = LabelDictionary::new();
        let all = every_label(&mut labels);
        let nothing = Observed::default();
        // The second round takes the results that the first one kept.
        for _ in 0..2 {
            for value in &all {
                for other in &all {
                    let observed = labels.observed(other).unwrap();
                    let normal = labels.join_ids(other, other).unwrap();
                    assert_eq!(labels.computed(&observed), normal);

                    let passed = labels.passed_on(&[value], LedBy::Data(&observed));
                    assert_eq!(passed, labels.observe(value, other));
                    let passed = labels.passed_on(&[value], LedBy::Declared(other));
                    assert_eq!(passed, labels.declare(value, other));

                    let mut both = labels.observed(value).unwrap();
                    let combined = labels.combined(&both, &observed).unwrap();
                    labels.depend(&mut both, other).unwrap();
                    assert_eq!(combined, both);
                    let joined = labels.join_ids(value, other).unwrap();
                    assert_eq!(labels.computed(&both), joined);

                    let mut container = labels.observed(value).unwrap();
                    labels.certify_together(&mut container, &observed).unwrap();
                    let normal = labels.join_ids(value, value).unwrap();
                    let kept = labels.shared_integrity(&normal, other);
                    assert_eq!(Ok(labels.computed(&container)), kept);

                    let together = labels.passed_on(&[value, other], LedBy::Data(&nothing));
                    let reversed = labels.passed_on(&[other, value], LedBy::Data(&nothing));
                    assert_eq!(together, reversed);
                }
            }
        }
        assert!(labels.observed.len() > 0);
        let memo = MemoPosition {
            policy: 1,
            grants: 0,
        };
        labels.advance_positions(memo).unwrap();
        assert_eq!(labels.observed.len(), 0);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn nothing_observed_leaves_a_value_as_it_is() {
        let mut labels = LabelDictionary::new();
        let nothing = Observed::default();
        assert!(nothing.is_empty());
        assert_eq!(labels.computed(&nothing), labels.public());
        for value in every_label(&mut labels) {
            let input = labels.observed(&value).unwrap();
            assert_eq!(labels.combined(&input, &nothing).unwrap(), input);
            assert_eq!(labels.combined(&nothing, &input).unwrap(), input);
            let passed = labels.passed_on(&[&value], LedBy::Data(&nothing));
            assert_eq!(passed, Ok(value));
        }
        // Something public is an input too. It has no certificate.
        let public = labels.public();
        assert!(!labels.observed(&public).unwrap().is_empty());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn one_value_from_several_sources_keeps_the_evidence_that_all_have() {
        let mut labels = LabelDictionary::new();
        let certificates = every_certificate();
        let alice = Atom::User("did:alice".into());
        let bob = Atom::User("did:bob".into());
        let label = |labels: &mut LabelDictionary, reader: &Atom, integrity: &[_]| {
            let label = Label {
                integrity: integrity.to_vec(),
                ..readers(std::slice::from_ref(reader))
            };
            labels.intern(label).unwrap()
        };
        let everything = label(&mut labels, &alice, &certificates);
        let nothing = Observed::default();
        for certificate in &certificates {
            let shared = std::slice::from_ref(certificate);
            let other = label(&mut labels, &bob, shared);
            for sources in [[&everything, &other], [&other, &everything]] {
                let passed = labels.passed_on(&sources, LedBy::Data(&nothing)).unwrap();
                let passed = labels.resolve(&passed).unwrap();
                assert_eq!(passed.integrity(), shared);
                assert_eq!(passed.confidentiality().len(), 2);
            }
        }
        // A new value has no source. Only what led to it counts.
        let observed = labels.observed(&everything).unwrap();
        let computed = labels.computed(&observed);
        assert_eq!(
            labels.passed_on(&[], LedBy::Data(&observed)),
            Ok(computed.clone())
        );
        assert_eq!(
            labels.passed_on(&[], LedBy::Declared(&everything)),
            Ok(computed)
        );
    }

    #[test]
    fn only_the_unchanged_value_answers_who_wrote_it() {
        use crate::IntegrityAtom::{AuthoredBy, AuthoredFor, PolicyCertified};
        let mut labels = LabelDictionary::new();
        let alice = Atom::User("did:alice".into());
        let clearance = Clearance::new(
            &make_principal(0, std::slice::from_ref(&alice)),
            &[],
            MemoPosition::default(),
            None,
        );
        let public = labels.public();
        let shape = Label {
            integrity: vec![PolicyCertified {
                policy_id: "checked".into(),
                enforcer: None,
            }],
            ..readers(&[alice])
        };
        let expected = labels.intern(shape.clone()).unwrap();
        for (writer, direct) in [
            (
                AuthoredBy {
                    sender: "did:alice".into(),
                    message_id: None,
                },
                true,
            ),
            (
                AuthoredFor {
                    principal: "did:alice".into(),
                    delegate: "did:agent".into(),
                },
                false,
            ),
        ] {
            let mut value = shape.clone();
            value.integrity.push(writer);
            let value = labels.intern(value).unwrap();
            let mut inputs = Observed::default();
            labels.depend(&mut inputs, &value).unwrap();
            let passed = labels.passed_on(&[&value], LedBy::Data(&inputs)).unwrap();
            let computed = labels.computed(&inputs);
            assert_eq!(computed, expected);
            for source in [&passed, &computed] {
                let inputs = labels.observed(source).unwrap();
                assert_eq!(labels.computed(&inputs), expected);
            }

            let mut subject = |value: &TimedLabel, claim| {
                labels
                    .principal_of(&clearance, [value], &public, claim)
                    .unwrap()
                    .0
            };
            assert_eq!(
                subject(&passed, PrincipalClaim::AuthoredFor).as_deref(),
                Some("did:alice")
            );
            assert_eq!(
                subject(&passed, PrincipalClaim::AuthoredBy).as_deref(),
                direct.then_some("did:alice")
            );
            assert_eq!(subject(&computed, PrincipalClaim::AuthoredFor), None);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn both_a_copy_and_a_new_value_require_the_reader_and_the_live_deadline() {
        let mut labels = LabelDictionary::new();
        let alice = Atom::User("did:alice".into());
        let restricted = labels
            .intern(readers(std::slice::from_ref(&alice)))
            .unwrap();
        let deadline = labels.intern(expires_at(20)).unwrap();
        let mut inputs = Observed::default();
        labels.depend(&mut inputs, &restricted).unwrap();
        labels.depend(&mut inputs, &deadline).unwrap();
        let public = labels.public();
        let passed = labels.passed_on(&[&public], LedBy::Data(&inputs)).unwrap();
        let computed = labels.computed(&inputs);
        let reader = |now| {
            Clearance::new(
                &make_principal(now, std::slice::from_ref(&alice)),
                &[],
                MemoPosition::default(),
                None,
            )
        };
        let live = reader(20);
        let later = reader(21);
        let unknown = live.knowing(vec![]);
        assert!(live.same_except_time(&later));
        assert!(!live.same_requirements(&unknown));
        for label in [passed, computed] {
            assert_eq!(labels.can_access_id(&live, &label), Ok(true));
            assert_eq!(labels.can_access_id(&unknown, &label), Ok(false));
            assert_eq!(labels.can_access_id(&later, &label), Ok(false));
        }
    }

    #[test]
    fn a_public_input_drops_a_certificate_only_when_computing_a_new_value() {
        let mut labels = LabelDictionary::new();
        let certified = labels
            .intern(Label {
                integrity: vec![crate::IntegrityAtom::PolicyCertified {
                    policy_id: "checked".into(),
                    enforcer: None,
                }],
                ..Default::default()
            })
            .unwrap();
        let public = labels.observed_public();
        assert!(!public.is_empty());
        assert_eq!(labels.computed(&public), labels.public());
        let mut observed = labels.observed(&certified).unwrap();
        labels
            .certify_together(&mut observed, &Observed::default())
            .unwrap();
        assert_eq!(labels.computed(&observed), certified);
        labels.certify_together(&mut observed, &public).unwrap();
        assert_eq!(labels.computed(&observed), labels.public());
        assert_eq!(
            labels.passed_on(&[&certified], LedBy::Data(&public)),
            Ok(certified)
        );
    }

    #[test]
    fn a_container_keeps_the_evidence_of_what_is_added_and_none_of_its_readers() {
        use crate::IntegrityAtom::PolicyCertified;
        let mut labels = LabelDictionary::new();
        let certified = |policy: &str| PolicyCertified {
            policy_id: policy.into(),
            enforcer: None,
        };
        let both = certified("both");
        let list = Label {
            integrity: vec![both.clone(), certified("list")],
            ..readers(&[Atom::User("did:alice".into())])
        };
        let list = labels.intern(list).unwrap();
        let added = Label {
            integrity: vec![both.clone(), certified("added")],
            ..readers(&[Atom::User("did:bob".into())])
        };
        let added = labels.intern(added).unwrap();

        let kept = labels.shared_integrity(&list, &added).unwrap();
        let readers = labels.resolve(&list).unwrap().confidentiality().to_vec();
        let kept = labels.resolve(&kept).unwrap();
        assert_eq!(kept.confidentiality(), readers);
        assert_eq!(kept.integrity(), [both]);

        let public = labels.public();
        assert_eq!(labels.shared_integrity(&public, &added), Ok(public));
    }

    fn readers(facts: &[Atom]) -> Label {
        Label {
            confidentiality: vec![facts.to_vec()],
            integrity: Vec::new(),
        }
    }

    fn expires_at(deadline: u64) -> Label {
        readers(&[Atom::Expires(deadline)])
    }

    #[test]
    fn rejects_disjunctive_expiry_before_normalizing_a_label() {
        let mut dictionary = LabelDictionary::new();
        let alice = Atom::User("did:key:alice".into());
        let mixed = vec![alice.clone(), Atom::Expires(30)];
        for confidentiality in [
            vec![mixed.clone()],
            vec![vec![alice], mixed],
            vec![vec![Atom::Expires(30), Atom::Expires(60)]],
        ] {
            assert_eq!(
                dictionary.intern(Label {
                    confidentiality,
                    ..Label::default()
                }),
                Err(KernelFault::InvalidExpiryClause)
            );
        }
    }

    #[test]
    fn refuses_unknown_and_foreign_handles_in_every_operand_position() {
        let mut dictionary = LabelDictionary::new();
        let mut other = LabelDictionary::new();
        let alice = Atom::User("did:key:alice".into());
        let local = dictionary
            .intern(readers(std::slice::from_ref(&alice)))
            .unwrap();
        let foreign = other
            .intern(readers(&[Atom::User("did:key:bob".into())]))
            .unwrap();
        assert_eq!(local.class_id.index, foreign.class_id.index);
        assert_ne!(dictionary.resolve(&local), other.resolve(&foreign));
        let public = dictionary.public();
        let clearance = Clearance::new(
            &make_principal(0, &[alice]),
            &[],
            MemoPosition::default(),
            None,
        );

        // Populate memos for the local handle that shares the foreign index.
        assert_eq!(dictionary.join_ids(&local, &public), Ok(local.clone()));
        assert_eq!(dictionary.can_write_ids(&local, &public), Ok(false));
        assert_eq!(dictionary.can_write_ids(&public, &local), Ok(true));
        assert_eq!(dictionary.can_access_id(&clearance, &local), Ok(true));

        let absent = TimedLabel {
            class_id: LabelId {
                dictionary_id: dictionary.dictionary_id,
                index: u32::MAX,
            },
            resolved: None,
        };
        for unknown in [absent, foreign, other.public()] {
            let id = unknown.class_id();
            let fault = KernelFault::UnknownLabel(id);
            assert_eq!(dictionary.get(id), Err(fault));
            let mut observed = dictionary.observed_public();
            let before = observed.clone();
            let invalid = Observed(Some(unknown.clone()));
            for inputs in [Observed::default(), before.clone()] {
                assert_eq!(dictionary.combined(&invalid, &inputs), Err(fault));
                assert_eq!(dictionary.combined(&inputs, &invalid), Err(fault));
            }
            assert_eq!(dictionary.observed(&unknown), Err(fault));
            assert_eq!(dictionary.depend(&mut observed, &unknown), Err(fault));
            assert_eq!(observed, before);
            assert_eq!(
                dictionary.passed_on(&[&unknown], LedBy::Data(&observed)),
                Err(fault)
            );
            assert_eq!(
                dictionary.passed_on(&[&local, &unknown], LedBy::Data(&observed)),
                Err(fault)
            );
            assert_eq!(dictionary.resolve(&unknown), Err(fault));
            assert_eq!(dictionary.join_ids(&unknown, &public), Err(fault));
            assert_eq!(dictionary.join_ids(&public, &unknown), Err(fault));
            assert_eq!(dictionary.with_writer(&unknown, &public), Err(fault));
            assert_eq!(dictionary.with_writer(&public, &unknown), Err(fault));
            assert_eq!(dictionary.shared_integrity(&unknown, &public), Err(fault));
            assert_eq!(dictionary.shared_integrity(&public, &unknown), Err(fault));
            assert_eq!(dictionary.can_write_ids(&unknown, &public), Err(fault));
            assert_eq!(dictionary.can_write_ids(&public, &unknown), Err(fault));
            assert_eq!(dictionary.equivalent_ids(&unknown, &unknown), Err(fault));
            assert_eq!(dictionary.can_access_id(&clearance, &unknown), Err(fault));
        }
    }

    #[test]
    fn sliding_a_deadline_reuses_the_class_and_preserves_each_decision() {
        let mut dictionary = LabelDictionary::new();
        let early = dictionary.intern(expires_at(20)).unwrap();
        let late = dictionary.intern(expires_at(30)).unwrap();
        assert_eq!(early.class_id(), late.class_id());

        for (now, early_allowed, late_allowed) in
            [(20, true, true), (30, false, true), (31, false, false)]
        {
            let clearance = Clearance::new(
                &make_principal(now, &[]),
                &[],
                MemoPosition::default(),
                None,
            );
            assert_eq!(
                dictionary.can_access_id(&clearance, &early),
                Ok(early_allowed)
            );
            assert_eq!(
                dictionary.can_access_id(&clearance, &late),
                Ok(late_allowed)
            );
        }
        assert_eq!(dictionary.can_write_ids(&late, &early), Ok(true));
        assert_eq!(dictionary.can_write_ids(&early, &late), Ok(false));
        assert_eq!(dictionary.equivalent_ids(&early, &late), Ok(false));

        let joined = dictionary.join_ids(&late, &early).unwrap();
        assert_eq!(joined.class_id(), early.class_id());
        assert_eq!(dictionary.equivalent_ids(&joined, &early), Ok(true));
        let after_early =
            Clearance::new(&make_principal(21, &[]), &[], MemoPosition::default(), None);
        assert_eq!(dictionary.can_access_id(&after_early, &joined), Ok(false));
        assert_eq!(dictionary.join_ids(&early, &late), Ok(joined));

        let public = dictionary.public();
        assert_eq!(dictionary.join_ids(&public, &late), Ok(late));
        assert_eq!(dictionary.join_ids(&public, &early), Ok(early));
        assert!(dictionary.joins.is_empty());
        assert!(dictionary.writes.is_empty());
        assert!(dictionary.access.is_empty());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_trace_keeps_the_branch_when_an_operation_has_no_operands() {
        let mut labels = LabelDictionary::new();
        let facts = [Atom::User("did:alice".into())];
        let reader = Clearance::new(
            &make_principal(0, &facts),
            &[],
            MemoPosition::default(),
            None,
        );
        let private = labels.intern(readers(&facts)).unwrap();
        let branch = labels.observed(&private).unwrap();
        let (result, trace) =
            labels.traced(|labels| labels.combined(&branch, &Observed::default()).unwrap());
        assert_eq!(result, branch);
        assert_eq!(labels.met(&trace, &reader).unwrap(), private);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_trace_keeps_a_clause_that_a_stricter_one_absorbs() {
        let person = |name: &str| Atom::User(name.into());
        let mut labels = LabelDictionary::default();
        let both = labels.intern(readers(&[person("a"), person("b")])).unwrap();
        let first = labels.intern(readers(&[person("a")])).unwrap();
        let own = labels.intern(readers(&[person("b")])).unwrap();
        let facts = [person("b")];
        let second = Clearance::new(
            &make_principal(0, &facts),
            &[],
            MemoPosition::default(),
            None,
        );

        // The second time, the join comes from the memo.
        for _ in 0..2 {
            let (joined, trace) = labels.traced(|labels| labels.join_ids(&both, &first).unwrap());
            assert_eq!(joined, first);
            assert_eq!(labels.met(&trace, &second).unwrap(), both);
        }
        // The same holds for an observation, and for a join that is not needed.
        for _ in 0..2 {
            let (_, trace) = labels.traced(|labels| labels.observe(&first, &both).unwrap());
            assert_eq!(labels.met(&trace, &second).unwrap(), both);
            let observed = labels.observed(&both).unwrap();
            let (_, trace) = labels
                .traced(|labels| labels.passed_on(&[&first], LedBy::Data(&observed)).unwrap());
            assert_eq!(labels.met(&trace, &second).unwrap(), both);
            let branch = labels.observed(&first).unwrap();
            let mut accumulated = branch.clone();
            let (_, trace) =
                labels.traced(|labels| labels.depend(&mut accumulated, &both).unwrap());
            assert_eq!(accumulated, branch);
            assert_eq!(labels.met(&trace, &second).unwrap(), both);
            for base in [Observed::default(), branch] {
                let (_, trace) = labels.traced(|labels| labels.combined(&base, &observed).unwrap());
                assert_eq!(labels.met(&trace, &second).unwrap(), both);
            }
            assert!(labels.absorbs(&first, &both));
            let (_, trace) = labels.traced(|labels| {
                assert!(!labels.absorbs(&first, &both));
                labels.join_ids(&first, &both).unwrap();
            });
            assert_eq!(labels.met(&trace, &second).unwrap(), both);
        }
        // An outer computation used what the inner one did.
        let (_, trace) =
            labels.traced(|labels| labels.traced(|labels| labels.join_ids(&both, &first)));
        assert_eq!(labels.met(&trace, &second).unwrap(), both);
        // What only prepares a value is not a use of it, and neither is its place.
        let (_, trace) = labels.traced(|labels| {
            labels.untraced(|labels| labels.join_ids(&own, &both).unwrap());
            labels.declare(&both, &own).unwrap();
            labels.passed_on(&[], LedBy::Declared(&both)).unwrap();
            labels.can_access_id(&second, &first).unwrap()
        });
        assert_eq!(labels.met(&trace, &second).unwrap(), labels.public());
    }

    /// A label for both persons together has a clause that each of them meets. Neither
    /// may read the value, so its label is not the label of something that they read.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_trace_counts_a_label_that_its_reader_meets_as_a_whole() {
        let person = |name: &str| Atom::User(name.into());
        let evidence = vec![crate::IntegrityAtom::RepresentsPrincipal {
            subject: "b".into(),
        }];
        let unit = |name: &str| {
            crate::ExchangeUnit::new(vec![vec![person(name)]], vec![vec![]], vec![]).unwrap()
        };
        let mut labels = LabelDictionary::new();
        let facts = [person("b")];
        let second = Clearance::new(
            &make_principal(0, &facts),
            &[],
            MemoPosition::default(),
            None,
        );
        let mut met = |clauses: &[&str], units: &[&str]| {
            let plain = Label {
                confidentiality: clauses.iter().map(|name| vec![person(name)]).collect(),
                integrity: evidence.clone(),
            };
            let units = units.iter().map(|name| unit(name)).collect();
            let label = labels.intern(FactoredLabel::new(plain, units).unwrap());
            let label = label.unwrap();
            let (_, trace) = labels.traced(|labels| labels.can_access_id(&second, &label));
            let met = labels.met(&trace, &second).unwrap();
            let met = labels.resolve(&met).unwrap();
            assert!(met.integrity().is_empty());
            (
                met.confidentiality().to_vec(),
                met.exchange_units().to_vec(),
            )
        };
        assert_eq!(met(&["a", "b"], &[]), (vec![], vec![]));
        assert_eq!(met(&["b"], &["a"]), (vec![], vec![]));
        assert_eq!(met(&["b"], &[]), (vec![vec![person("b")]], vec![]));
        assert_eq!(met(&[], &["b"]), (vec![], vec![unit("b")]));
    }

    /// Membership lets the person read now. It does not make the person
    /// a permanent reader of the reason for a refusal (CFC §5.3).
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_trace_keeps_the_readers_policy_when_a_member_reads_through_it() {
        let reference = crate::PolicyRef {
            module: [1; 32],
            symbol: "readers".into(),
            digest: [2; 32],
            space: [3; 32],
        };
        let mut labels = LabelDictionary::new();
        let policy = Atom::ModulePolicy(Box::new(reference.clone()));
        let label = labels.intern(readers(&[policy])).unwrap();
        labels.install_exchange(vec![crate::ModulePolicy {
            reference,
            rules: vec![crate::ExchangeRule::Reader],
        }]);
        let person = Atom::User("ada".into());
        let member = Atom::SpaceReader {
            space: [3; 32],
            principal: "ada".into(),
        };
        let clearance = |facts: &[Atom]| {
            Clearance::new(
                &make_principal(0, facts),
                &[],
                MemoPosition::default(),
                None,
            )
        };
        let before = clearance(&[person.clone(), member]);
        let after = clearance(&[person]);
        let (read, trace) = labels.traced(|labels| labels.can_access_id(&before, &label));
        assert_eq!(read, Ok(true));
        let reason = labels.met(&trace, &before).unwrap();
        assert!(labels.resolve(&reason).unwrap().integrity().is_empty());
        assert_eq!(labels.can_access_id(&before, &reason), Ok(true));
        assert_eq!(labels.can_access_id(&after, &reason), Ok(false));
    }

    /// Two labels that differ only in their deadline have one class. Each counts for a
    /// reader who comes before its own deadline.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_trace_keeps_each_deadline_of_a_class() {
        let mut labels = LabelDictionary::new();
        let early = labels.intern(expires_at(20)).unwrap();
        let late = labels.intern(expires_at(30)).unwrap();
        let (_, trace) = labels.traced(|labels| {
            labels.join_ids(&late, &late).unwrap();
            labels.join_ids(&late, &early).unwrap();
        });
        let both = labels.join_ids(&early, &late).unwrap();
        let public = labels.public();
        for (now, expected) in [(20, both), (21, late), (31, public)] {
            let reader = Clearance::new(
                &make_principal(now, &[]),
                &[],
                MemoPosition::default(),
                None,
            );
            assert_eq!(labels.met(&trace, &reader).unwrap(), expected, "at {now}");
        }
    }

    #[test]
    fn remembered_joins_equal_the_computed_ones_on_both_sides_of_the_table() {
        let mut dictionary = LabelDictionary::new();
        let mut labels = vec![dictionary.public()];
        for n in 0..PairTable::CLASSES + 8 {
            let reader = Atom::User(format!("did:key:{n}"));
            labels.push(dictionary.intern(readers(&[reader])).unwrap());
        }
        let edge = PairTable::CLASSES as usize;
        let tried = [0, 1, 2, edge - 1, edge, edge + 5];
        // The second pass reads what the first one stored.
        for _ in 0..2 {
            for (a, b) in tried.iter().flat_map(|&a| tried.map(|b| (a, b))) {
                let (left, right) = (&labels[a], &labels[b]);
                let expected = dictionary
                    .resolve(left)
                    .unwrap()
                    .join(dictionary.resolve(right).unwrap());
                let joined = dictionary.join_ids(left, right).unwrap();
                assert_eq!(dictionary.resolve(&joined), Ok(&expected));
            }
        }
        let pairs: std::collections::BTreeSet<_> = (0..PairTable::CLASSES)
            .flat_map(|high| (0..=high).map(move |low| PairTable::place(low, high).unwrap()))
            .collect();
        assert_eq!(
            pairs.len() as u32,
            PairTable::CLASSES * (PairTable::CLASSES + 1) / 2
        );
        assert_eq!(pairs.last(), Some(&(pairs.len() - 1)));
    }

    /// Labels with each kind of part that a join treats in its own way.
    fn varied_labels(dictionary: &mut LabelDictionary) -> Vec<TimedLabel> {
        use crate::{IntegrityAtom, Operation, PolicyRef, TransformedBy};
        let user = |name: &str| Atom::User(name.into());
        let policy = Atom::ModulePolicy(Box::new(PolicyRef {
            module: [1; 32],
            symbol: "rules".into(),
            digest: [2; 32],
            space: [3; 32],
        }));
        let certified = |id: &str| IntegrityAtom::PolicyCertified {
            policy_id: id.into(),
            enforcer: None,
        };
        let author = IntegrityAtom::AuthoredBy {
            sender: "did:alice".into(),
            message_id: None,
        };
        let evidence = IntegrityAtom::TransformedBy(TransformedBy {
            chain: vec![Operation::CustodySeal],
        });
        let readers = [
            vec![],
            vec![vec![user("did:alice")]],
            vec![vec![user("did:alice"), user("did:bob")]],
            vec![vec![user("did:bob")], vec![Atom::Expires(20)]],
            vec![vec![Atom::Expires(30)]],
            vec![vec![policy]],
        ];
        let claims = [
            vec![],
            vec![author.clone()],
            vec![certified("a"), certified("b"), author],
            vec![certified("a"), evidence],
            vec![certified("a")],
        ];
        let mut labels = Vec::new();
        for confidentiality in &readers {
            for integrity in &claims {
                let label = Label {
                    confidentiality: confidentiality.clone(),
                    integrity: integrity.clone(),
                };
                labels.push(dictionary.intern(label).unwrap());
            }
        }
        labels
    }

    #[test]
    fn joins_commute_and_associate_with_their_integrity() {
        let mut dictionary = LabelDictionary::new();
        let labels = varied_labels(&mut dictionary);
        // The second pass reads what the first one stored.
        for _ in 0..2 {
            for (a, b) in labels
                .iter()
                .flat_map(|a| labels.iter().map(move |b| (a, b)))
            {
                let ab = dictionary.join_ids(a, b).unwrap();
                assert_eq!(dictionary.join_ids(b, a), Ok(ab.clone()), "{a:?} {b:?}");
                for c in &labels {
                    let bc = dictionary.join_ids(b, c).unwrap();
                    assert_eq!(
                        dictionary.join_ids(&ab, c),
                        dictionary.join_ids(a, &bc),
                        "{a:?} {b:?} {c:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_label_absorbs_another_only_if_their_join_is_that_label() {
        let mut dictionary = LabelDictionary::new();
        let labels = varied_labels(&mut dictionary);
        for (a, b) in labels
            .iter()
            .flat_map(|a| labels.iter().map(move |b| (a, b)))
        {
            let joined = dictionary.join_ids(a, b).unwrap();
            let timed = a.resolved.is_some() || b.resolved.is_some();
            assert_eq!(dictionary.absorbs(a, b), !timed && joined == *a);
        }
    }

    #[test]
    fn a_label_with_an_author_does_not_absorb_itself_or_the_public_label() {
        let mut dictionary = LabelDictionary::new();
        let public = dictionary.public();
        let written = dictionary
            .intern(Label {
                confidentiality: vec![vec![Atom::User("did:alice".into())]],
                integrity: vec![crate::IntegrityAtom::AuthoredBy {
                    sender: "did:alice".into(),
                    message_id: None,
                }],
            })
            .unwrap();
        for other in [&written, &public] {
            assert!(!dictionary.absorbs(&written, other));
            let joined = dictionary.join_ids(&written, other).unwrap();
            assert!(!dictionary.absorbs(&written, other));
            assert!(dictionary.resolve(&joined).unwrap().integrity().is_empty());
            assert!(!dictionary.is_public(&joined));
        }
    }

    #[test]
    fn remembered_observations_equal_the_computed_ones() {
        let mut dictionary = LabelDictionary::new();
        let labels = varied_labels(&mut dictionary);
        for _ in 0..2 {
            for (value, by) in labels
                .iter()
                .flat_map(|a| labels.iter().map(move |b| (a, b)))
            {
                let expected = dictionary.restrict(value, by, true).unwrap();
                assert_eq!(dictionary.observe(value, by), Ok(expected));
            }
        }
        assert_ne!(dictionary.observed.len(), 0);
        let pairs = (0..PairTable::CLASSES)
            .flat_map(|a| (0..PairTable::CLASSES).map(move |b| PairTable::ordered_place(a, b)))
            .collect::<Option<std::collections::BTreeSet<_>>>()
            .unwrap();
        assert_eq!(pairs.len() as u32, PairTable::CLASSES * PairTable::CLASSES);
        assert_eq!(pairs.last(), Some(&(pairs.len() - 1)));
        let position = MemoPosition {
            policy: 1,
            grants: 0,
        };
        dictionary.advance_positions(position).unwrap();
        assert_eq!(dictionary.observed.len(), 0);
    }

    #[test]
    fn label_assignment_order_changes_no_decision() {
        let reader = Atom::User("did:key:alice".into());
        let label = readers(std::slice::from_ref(&reader));
        let mut first = LabelDictionary::new();
        let mut second = LabelDictionary::new();
        let first_id = first.intern(label.clone()).unwrap();
        second
            .intern(readers(&[Atom::User("did:key:bob".into())]))
            .unwrap();
        let second_id = second.intern(label).unwrap();
        assert_ne!(first_id.class_id.index, second_id.class_id.index);

        let clearance = Clearance::new(
            &make_principal(0, &[reader]),
            &[],
            MemoPosition::default(),
            None,
        );
        for (dictionary, id) in [(&mut first, first_id), (&mut second, second_id)] {
            let public = dictionary.public();
            assert_eq!(dictionary.join_ids(&public, &id), Ok(id.clone()));
            assert_eq!(dictionary.can_write_ids(&public, &id), Ok(true));
            assert_eq!(dictionary.can_write_ids(&id, &public), Ok(false));
            assert_eq!(dictionary.can_access_id(&clearance, &id), Ok(true));
        }
    }

    #[test]
    fn scopes_memos_to_revisions_and_event_time() {
        let facts = [Atom::User("did:key:alice".into())];
        let mut dictionary = LabelDictionary::new();
        let public = dictionary.public();
        assert_eq!(dictionary.intern(Label::default()), Ok(public.clone()));
        let label = dictionary.intern(readers(&facts)).unwrap();
        let mut previous = MemoPosition::default();
        for position in [
            MemoPosition {
                policy: 1,
                grants: 0,
            },
            MemoPosition {
                policy: 1,
                grants: 1,
            },
        ] {
            let live = Clearance::new(&make_principal(30, &facts), &[], previous, None);
            let revoked = Clearance::new(&make_principal(30, &[]), &[], previous, None);
            let later = Clearance::new(&make_principal(31, &facts), &[], previous, None);
            let before = dictionary.access.len();
            assert_eq!(dictionary.can_access_id(&live, &label), Ok(true));
            assert_eq!(dictionary.can_access_id(&live, &label), Ok(true));
            assert_eq!(dictionary.access.len(), before + 1);
            assert_eq!(dictionary.can_access_id(&revoked, &label), Ok(false));
            assert_eq!(dictionary.access.len(), 2);
            assert_eq!(dictionary.can_access_id(&later, &label), Ok(true));
            assert_eq!(dictionary.access.len(), 1);

            assert_eq!(dictionary.can_write_ids(&public, &label), Ok(true));
            assert_eq!(dictionary.can_write_ids(&label, &public), Ok(false));
            assert_eq!(dictionary.writes.len(), 2);
            assert_eq!(dictionary.join_ids(&public, &label), Ok(label.clone()));
            assert_eq!(dictionary.join_ids(&label, &public), Ok(label.clone()));
            assert_eq!(dictionary.first_joins.len(), 1);

            assert_eq!(dictionary.advance_positions(position), Ok(()));
            assert!(dictionary.access.is_empty());
            assert!(dictionary.writes.is_empty());
            assert!(dictionary.joins.is_empty());
            assert_eq!(dictionary.first_joins.len(), 0);
            assert_eq!(
                dictionary.can_access_id(&live, &label),
                Err(KernelFault::ClearancePositionMismatch {
                    current: position,
                    clearance: previous
                })
            );
            assert_eq!(
                dictionary.advance_positions(previous),
                Err(KernelFault::StaleMemoPosition {
                    current: position,
                    proposed: previous
                })
            );
            let after_revocation = Clearance::new(&make_principal(30, &[]), &[], position, None);
            assert_eq!(
                dictionary.can_access_id(&after_revocation, &label),
                Ok(false)
            );
            previous = position;
        }
    }
}
