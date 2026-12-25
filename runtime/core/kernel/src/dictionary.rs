//! Space-local label interning and memoization over immutable entries.

#[cfg(all(target_arch = "wasm32", not(feature = "serde")))]
use crate::index::Index as DictionaryMap;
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

/// One step of passing a value on. With the classes of the two labels, it
/// decides the result.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
enum Passing {
    /// Two sources of one equal value.
    Together,
    /// A value, and the data that chose it.
    ByData,
    /// A value, and the label that a plan declares for its place.
    Declared,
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

/// In-memory dictionary for one space. Labels retain their meaning as the
/// policy and grant snapshots advance.
pub struct LabelDictionary {
    dictionary_id: u64,
    labels: Vec<Arc<LabelClass>>,
    ids: DictionaryMap<Arc<LabelClass>, LabelId>,
    exchange_units: ExchangeUnits,
    policies: Vec<crate::ModulePolicy>,
    position: MemoPosition,
    // Small dictionaries account for most joins inside a row expression.
    // Cache actual kernel results, including joins that drop integrity.
    small_joins: [Option<u32>; 64],
    joins: DictionaryMap<(LabelId, LabelId), LabelId>,
    passed: DictionaryMap<(LabelId, LabelId, Passing), LabelId>,
    writes: DictionaryMap<(LabelId, LabelId), bool>,
    // The sink alternates viewer and display checks over the same fields.
    recent: [Option<(LabelId, Arc<AccessRequirements>, bool)>; 2],
    access_time: Option<u64>,
    access: DictionaryMap<(LabelId, Arc<AccessRequirements>), bool>,
}

impl Default for LabelDictionary {
    fn default() -> Self {
        Self::new()
    }
}

impl LabelDictionary {
    /// Starts a dictionary with the empty label already interned.
    pub fn new() -> Self {
        let dictionary_id = NEXT_DICTIONARY_ID
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .expect("dictionary IDs exhausted");
        let public = Arc::new(LabelClass(FactoredLabel::default()));
        Self {
            dictionary_id,
            labels: vec![Arc::clone(&public)],
            ids: DictionaryMap::from([(
                public,
                LabelId {
                    dictionary_id,
                    index: 0,
                },
            )]),
            exchange_units: ExchangeUnits::new(),
            policies: Vec::new(),
            position: MemoPosition::default(),
            small_joins: [None; 64],
            joins: DictionaryMap::new(),
            passed: DictionaryMap::new(),
            writes: DictionaryMap::new(),
            recent: [None, None],
            access_time: None,
            access: DictionaryMap::new(),
        }
    }

    /// Returns the empty confidentiality and integrity label for this dictionary.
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
            self.small_joins.fill(None);
            self.joins.clear();
            self.passed.clear();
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
        let label = label.try_into().map_err(Into::into)?;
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
        if let Some(&id) = self.ids.get(&class) {
            return Ok(id);
        }
        let index = u32::try_from(self.labels.len()).map_err(|_| KernelFault::LabelIdsExhausted)?;
        let id = LabelId {
            dictionary_id: self.dictionary_id,
            index,
        };
        class.0.intern_exchange_units(&mut self.exchange_units);
        let class = Arc::new(class);
        self.ids.insert(Arc::clone(&class), id);
        self.labels.push(class);
        Ok(id)
    }

    /// Looks up a local class or faults on an unknown or foreign identifier.
    pub fn get(&self, id: LabelId) -> Result<&LabelClass, KernelFault> {
        if id.dictionary_id != self.dictionary_id {
            return Err(KernelFault::UnknownLabel(id));
        }
        self.labels
            .get(id.index as usize)
            .map(Arc::as_ref)
            .ok_or(KernelFault::UnknownLabel(id))
    }

    /// Resolves the immutable label, including any deadlines bound to this handle.
    pub fn resolve<'a>(&'a self, label: &'a TimedLabel) -> Result<&'a FactoredLabel, KernelFault> {
        let class = self.get(label.class_id)?;
        Ok(label.resolved.as_deref().unwrap_or(&class.0))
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
        use crate::IntegrityAtom;
        let mut subject: Option<String> = None;
        let mut ambiguous = false;
        let mut result = self.public();
        for field in fields {
            result = self.join_ids(&result, field)?;
            if !self.can_access_id(clearance, field)? {
                continue;
            }
            for atom in self.resolve(field)?.integrity() {
                let name = match (claim, atom) {
                    // Direct authorship also answers the weaker question.
                    (
                        PrincipalClaim::AuthoredBy | PrincipalClaim::AuthoredFor,
                        IntegrityAtom::AuthoredBy { sender, .. },
                    ) => sender,
                    (PrincipalClaim::AuthoredFor, IntegrityAtom::AuthoredFor { principal, .. }) => {
                        principal
                    }
                    (
                        PrincipalClaim::Represents,
                        IntegrityAtom::RepresentsPrincipal { subject },
                    ) => subject,
                    _ => continue,
                };
                if let Some(previous) = &subject {
                    ambiguous |= previous != name;
                } else {
                    subject = Some(name.clone());
                }
            }
        }
        let label = self.join_ids(&result, observation)?;
        Ok((subject.filter(|_| !ambiguous), label))
    }

    /// Removes the claims about one value, such as its author, from the shape
    /// of a value that is assembled again.
    pub fn without_authorship(&mut self, label: &TimedLabel) -> Result<TimedLabel, KernelFault> {
        let original = self.resolve(label)?;
        if !original
            .integrity()
            .iter()
            .any(crate::IntegrityAtom::is_of_one_value)
        {
            return Ok(label.clone());
        }
        self.intern(FactoredLabel::new(
            crate::Label {
                confidentiality: original.confidentiality().to_vec(),
                integrity: original
                    .integrity()
                    .iter()
                    .filter(|atom| !atom.is_of_one_value())
                    .cloned()
                    .collect(),
            },
            original.exchange_units().to_vec(),
        )?)
    }

    /// Adds an input to what a result depends on.
    pub fn depend(&mut self, on: &mut Observed, input: &TimedLabel) -> Result<(), KernelFault> {
        on.0 = Some(match &on.0 {
            Some(before) => self.join_ids(before, input)?,
            None if self.resolve(input)?.integrity().is_empty() => input.clone(),
            // The join of a single input with itself takes away the claims about
            // that input alone, such as who wrote it.
            None => self.join_ids(input, input)?,
        });
        Ok(())
    }

    /// What a result depends on that has this one input.
    pub fn observed(&mut self, input: &TimedLabel) -> Result<Observed, KernelFault> {
        let mut observed = Observed::default();
        self.depend(&mut observed, input)?;
        Ok(observed)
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
    pub fn computed(&self, from: &Observed) -> TimedLabel {
        from.0.clone().unwrap_or_else(|| self.public())
    }

    /// The label of an unchanged value. It keeps the evidence about the value,
    /// and what led to it adds only limits (§8.9.2). With several sources of one
    /// equal value, it keeps the evidence that all of them have.
    pub fn passed_on(
        &mut self,
        sources: &[&TimedLabel],
        by: LedBy<'_>,
    ) -> Result<TimedLabel, KernelFault> {
        let mut sources = sources.iter();
        let Some(first) = sources.next() else {
            return Ok(match by {
                LedBy::Data(observed) => self.computed(observed),
                LedBy::Declared(declared) => self.join_ids(declared, declared)?,
            });
        };
        self.resolve(first)?;
        let mut label = (*first).clone();
        for source in sources {
            label = self.pass(&label, source, Passing::Together)?;
        }
        match by {
            LedBy::Data(Observed(None)) => Ok(label),
            LedBy::Data(Observed(Some(observed))) => self.pass(&label, observed, Passing::ByData),
            LedBy::Declared(declared) => self.pass(&label, declared, Passing::Declared),
        }
    }

    /// Adds the limits of `other` to a value and keeps its evidence as `step`
    /// says. A label with a deadline is not remembered, as in `join_ids`. Without
    /// evidence of its own, the value gets the plain join, which has a memo.
    fn pass(
        &mut self,
        value: &TimedLabel,
        other: &TimedLabel,
        step: Passing,
    ) -> Result<TimedLabel, KernelFault> {
        if step != Passing::Together && self.resolve(value)?.integrity().is_empty() {
            return self.join_ids(value, other);
        }
        let key = (value.class_id, other.class_id, step);
        let timed = value.resolved.is_some() || other.resolved.is_some();
        if !timed && let Some(&class_id) = self.passed.get(&key) {
            return Ok(TimedLabel {
                class_id,
                resolved: None,
            });
        }
        let label = match step {
            Passing::Together => {
                let theirs = self.resolve(other)?;
                let label = self.resolve(value)?;
                let mut integrity = label.integrity().to_vec();
                integrity.retain(|atom| theirs.integrity().contains(atom));
                let joined = label.join(theirs);
                self.intern(FactoredLabel::new(
                    crate::Label {
                        confidentiality: joined.confidentiality().to_vec(),
                        integrity,
                    },
                    joined.exchange_units().to_vec(),
                )?)?
            }
            Passing::ByData => self.restrict(value, other, true)?,
            Passing::Declared => self.restrict(value, other, false)?,
        };
        if !timed {
            self.passed.insert(key, label.class_id);
        }
        Ok(label)
    }

    /// Whether a label restricts no reader. Its integrity does not matter.
    pub fn is_public(&self, label: &TimedLabel) -> bool {
        self.resolve(label).is_ok_and(FactoredLabel::is_public)
    }

    /// Adds the confidentiality of an observation to an unchanged value. Evidence
    /// of a transformation releases what the operation read. It cannot release
    /// an observation, so a value loses it under one that has a module policy.
    pub fn observe(
        &mut self,
        value: &TimedLabel,
        observation: &TimedLabel,
    ) -> Result<TimedLabel, KernelFault> {
        self.restrict(value, observation, true)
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
        self.intern(FactoredLabel::new(
            crate::Label {
                confidentiality: original.confidentiality().to_vec(),
                integrity,
            },
            original.exchange_units().to_vec(),
        )?)
    }

    /// Adds the label that a plan declares for the place of an unchanged value.
    /// It depends on no data, so the value keeps all its integrity.
    pub fn declare(
        &mut self,
        value: &TimedLabel,
        declared: &TimedLabel,
    ) -> Result<TimedLabel, KernelFault> {
        self.restrict(value, declared, false)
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
        let joined = original.join(observation);
        let mut integrity = original.integrity().to_vec();
        if observed && observation.has_module_policy() {
            integrity.retain(|atom| !matches!(atom, crate::IntegrityAtom::TransformedBy(_)));
        }
        self.intern(FactoredLabel::new(
            crate::Label {
                confidentiality: joined.confidentiality().to_vec(),
                integrity,
            },
            joined.exchange_units().to_vec(),
        )?)
    }

    /// Joins confidentiality and integrity, including for two equal handles.
    pub fn join_ids(
        &mut self,
        left: &TimedLabel,
        right: &TimedLabel,
    ) -> Result<TimedLabel, KernelFault> {
        if left.resolved.is_some() || right.resolved.is_some() {
            return self.intern(self.resolve(left)?.join(self.resolve(right)?));
        }
        let (a, b) = (left.class_id, right.class_id);
        if a.index < 8
            && b.index < 8
            && a.dictionary_id == self.dictionary_id
            && b.dictionary_id == self.dictionary_id
        {
            let slot = (a.index.min(b.index) * 8 + a.index.max(b.index)) as usize;
            if let Some(index) = self.small_joins[slot] {
                return Ok(TimedLabel {
                    class_id: LabelId {
                        dictionary_id: self.dictionary_id,
                        index,
                    },
                    resolved: None,
                });
            }
            let joined = self.intern(self.resolve(left)?.join(self.resolve(right)?))?;
            self.small_joins[slot] = Some(joined.class_id.index);
            return Ok(joined);
        }
        let key = (a.min(b), a.max(b));
        if let Some(&joined) = self.joins.get(&key) {
            return Ok(TimedLabel {
                class_id: joined,
                resolved: None,
            });
        }
        let joined = self.resolve(left)?.join(self.resolve(right)?);
        let joined = self.intern(joined)?;
        self.joins.insert(key, joined.class_id);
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
        let inputs = inputs
            .iter()
            .map(|input| self.resolve(input))
            .collect::<Result<Vec<_>, _>>()?;
        self.intern(value.transformed(&inputs, operation))
    }

    /// Resolves intrinsic releases on the exact result before any further derivation.
    pub fn transformed(
        &mut self,
        value: &TimedLabel,
        inputs: &[TimedLabel],
        operation: &crate::Operation,
    ) -> Result<TimedLabel, KernelFault> {
        let stamped = self.stamp(value, inputs, operation)?;
        match self.resolve(&stamped)?.exchange(&self.policies, &[]) {
            Ok(std::borrow::Cow::Owned(label)) => self.intern(label),
            _ => Ok(stamped),
        }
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
        if let Some(&fits) = self.writes.get(&key) {
            return Ok(fits);
        }
        let fits = self.writer_fit(source, destination)?;
        self.writes.insert(key, fits);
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
        clearance: &Clearance,
        label: &TimedLabel,
        value_digest: Option<&str>,
    ) -> Result<bool, KernelFault> {
        let class = self.get(label.class_id)?;
        self.check_clearance_position(clearance)?;
        let resolved = label.resolved.as_deref().unwrap_or(&class.0);
        if label.class_id.index == 0 && label.resolved.is_none() {
            // The empty class has no confidentiality clauses. A destination
            // can still require integrity, including a value-bound proof.
            return Ok(clearance.satisfies_integrity(resolved, value_digest));
        }
        if resolved.has_module_policy() {
            return Ok(resolved
                .exchange(&self.policies, &clearance.requirements.facts)
                .is_ok_and(|v| clearance.allows_with_value_digest(&v, value_digest)));
        }
        // The same label ID can describe values with different digests.
        if label.resolved.is_some() || clearance.uses_trust_closure() || value_digest.is_some() {
            return Ok(clearance.allows_with_value_digest(
                label.resolved.as_deref().unwrap_or(&class.0),
                value_digest,
            ));
        }
        if self.access_time != Some(clearance.now) {
            self.recent = [None, None];
            self.access.clear();
            self.access_time = Some(clearance.now);
        }
        for (id, requirements, allowed) in self.recent.iter().flatten() {
            if *id == label.class_id && Arc::ptr_eq(requirements, &clearance.requirements) {
                return Ok(*allowed);
            }
        }
        let key = (label.class_id, Arc::clone(&clearance.requirements));
        let allowed = if let Some(&allowed) = self.access.get(&key) {
            allowed
        } else {
            let allowed = clearance.allows(self.resolve(label)?);
            self.access.insert(key, allowed);
            allowed
        };
        self.recent[1] = self.recent[0].take();
        self.recent[0] = Some((label.class_id, Arc::clone(&clearance.requirements), allowed));
        Ok(allowed)
    }

    /// Binds a clearance's requirements to the policy and grant snapshots.
    fn check_clearance_position(&self, clearance: &Clearance) -> Result<(), KernelFault> {
        if clearance.position != self.position {
            return Err(KernelFault::ClearancePositionMismatch {
                current: self.position,
                clearance: clearance.position,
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
        let clearance = Clearance::new(&make_principal(0, &[]), &[], MemoPosition::default());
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
                    labels.depend(&mut both, other).unwrap();
                    let joined = labels.join_ids(value, other).unwrap();
                    assert_eq!(labels.computed(&both), joined);

                    let mut container = labels.observed(value).unwrap();
                    labels.certify_together(&mut container, &observed).unwrap();
                    let normal = labels.join_ids(value, value).unwrap();
                    let kept = labels.shared_integrity(&normal, other);
                    assert_eq!(Ok(labels.computed(&container)), kept);

                    // The memo gives the same result again.
                    let both = [value, other];
                    let together = labels.passed_on(&both, LedBy::Data(&nothing));
                    let again = labels.passed_on(&both, LedBy::Data(&nothing));
                    assert_eq!(together, again);
                }
            }
        }
        assert!(!labels.passed.is_empty());
        let memo = MemoPosition {
            policy: 1,
            grants: 0,
        };
        labels.advance_positions(memo).unwrap();
        assert!(labels.passed.is_empty());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn nothing_observed_leaves_a_value_as_it_is() {
        let mut labels = LabelDictionary::new();
        let nothing = Observed::default();
        assert!(nothing.is_empty());
        assert_eq!(labels.computed(&nothing), labels.public());
        for value in every_label(&mut labels) {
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
        let clearance = Clearance::new(&make_principal(0, &[alice]), &[], MemoPosition::default());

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
            assert_eq!(dictionary.resolve(&unknown), Err(fault));
            assert_eq!(dictionary.join_ids(&unknown, &public), Err(fault));
            assert_eq!(dictionary.join_ids(&public, &unknown), Err(fault));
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
            let clearance = Clearance::new(&make_principal(now, &[]), &[], MemoPosition::default());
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
        let after_early = Clearance::new(&make_principal(21, &[]), &[], MemoPosition::default());
        assert_eq!(dictionary.can_access_id(&after_early, &joined), Ok(false));
        assert_eq!(dictionary.join_ids(&early, &late), Ok(joined));

        let public = dictionary.public();
        assert_eq!(dictionary.join_ids(&public, &late), Ok(late));
        assert_eq!(dictionary.join_ids(&public, &early), Ok(early));
        assert!(dictionary.joins.is_empty());
        assert!(dictionary.writes.is_empty());
        assert!(dictionary.access.is_empty());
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

        let clearance = Clearance::new(&make_principal(0, &[reader]), &[], MemoPosition::default());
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
            let live = Clearance::new(&make_principal(30, &facts), &[], previous);
            let revoked = Clearance::new(&make_principal(30, &[]), &[], previous);
            let later = Clearance::new(&make_principal(31, &facts), &[], previous);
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
            assert_eq!(dictionary.small_joins.iter().flatten().count(), 1);

            assert_eq!(dictionary.advance_positions(position), Ok(()));
            assert!(dictionary.access.is_empty());
            assert!(dictionary.writes.is_empty());
            assert!(dictionary.joins.is_empty());
            assert!(dictionary.small_joins.iter().all(Option::is_none));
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
            let after_revocation = Clearance::new(&make_principal(30, &[]), &[], position);
            assert_eq!(
                dictionary.can_access_id(&after_revocation, &label),
                Ok(false)
            );
            previous = position;
        }
    }
}
