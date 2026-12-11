//! Space-local label interning and memoization over immutable entries.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use crate::clearance::AccessRequirements;
use crate::{Clearance, ExchangeUnit, FactoredLabel};

/// A compact handle meaningful within the dictionary that assigned it.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[repr(transparent)]
pub struct LabelId(pub u32);

/// The empty confidentiality and integrity label in every dictionary.
pub const PUBLIC: LabelId = LabelId(0);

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
    StaleMemoPosition {
        current: MemoPosition,
        proposed: MemoPosition,
    },
    ClearancePositionMismatch {
        current: MemoPosition,
        clearance: MemoPosition,
    },
}

impl fmt::Display for KernelFault {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownLabel(id) => write!(formatter, "unknown label ID {}", id.0),
            Self::LabelIdsExhausted => formatter.write_str("label IDs exhausted"),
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
        }
    }
}

impl std::error::Error for KernelFault {}

/// In-memory dictionary for one space. Labels retain their meaning as the
/// policy and grant snapshots advance.
pub struct LabelDictionary {
    labels: Vec<Arc<FactoredLabel>>,
    ids: HashMap<Arc<FactoredLabel>, LabelId>,
    exchange_units: HashSet<ExchangeUnit>,
    position: MemoPosition,
    joins: HashMap<(LabelId, LabelId), LabelId>,
    writes: HashMap<(LabelId, LabelId), bool>,
    access_time: Option<u64>,
    access: HashMap<(LabelId, Arc<AccessRequirements>), bool>,
}

impl Default for LabelDictionary {
    fn default() -> Self {
        Self::new()
    }
}

impl LabelDictionary {
    /// Starts an empty dictionary with PUBLIC already interned.
    pub fn new() -> Self {
        let public = Arc::new(FactoredLabel::default());
        Self {
            labels: vec![Arc::clone(&public)],
            ids: HashMap::from([(public, PUBLIC)]),
            exchange_units: HashSet::new(),
            position: MemoPosition::default(),
            joins: HashMap::new(),
            writes: HashMap::new(),
            access_time: None,
            access: HashMap::new(),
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
            self.joins.clear();
            self.writes.clear();
            self.access.clear();
            self.access_time = None;
        }
        Ok(())
    }

    /// Returns the handle of a canonical label, assigning it once.
    pub fn intern(&mut self, label: impl Into<FactoredLabel>) -> Result<LabelId, KernelFault> {
        let mut label = label.into();
        if let Some(&id) = self.ids.get(&label) {
            return Ok(id);
        }
        let raw = u32::try_from(self.labels.len()).map_err(|_| KernelFault::LabelIdsExhausted)?;
        let id = LabelId(raw);
        label.intern_exchange_units(&mut self.exchange_units);
        let label = Arc::new(label);
        self.ids.insert(Arc::clone(&label), id);
        self.labels.push(label);
        Ok(id)
    }

    /// Reads an immutable entry or faults on an unknown handle.
    pub fn get(&self, id: LabelId) -> Result<&FactoredLabel, KernelFault> {
        self.labels
            .get(id.0 as usize)
            .map(Arc::as_ref)
            .ok_or(KernelFault::UnknownLabel(id))
    }

    /// Joins the labels and interns the result. For equal IDs, the pinned
    /// integrity join still runs because it can drop value-bound evidence.
    pub fn join_ids(&mut self, left: LabelId, right: LabelId) -> Result<LabelId, KernelFault> {
        let key = (left.min(right), left.max(right));
        if let Some(&joined) = self.joins.get(&key) {
            return Ok(joined);
        }
        let joined = self.get(left)?.join(self.get(right)?);
        let joined = self.intern(joined)?;
        self.joins.insert(key, joined);
        Ok(joined)
    }

    /// Computes the pinned confidentiality writer-fit decision.
    pub fn can_write_ids(
        &mut self,
        source: LabelId,
        destination: LabelId,
    ) -> Result<bool, KernelFault> {
        let key = (source, destination);
        if let Some(&fits) = self.writes.get(&key) {
            return Ok(fits);
        }
        let fits = self.get(source)?.fits(self.get(destination)?);
        self.writes.insert(key, fits);
        Ok(fits)
    }

    /// Tests equivalence in the pinned writer-fit relation and compares integrity.
    pub fn equivalent_ids(&mut self, left: LabelId, right: LabelId) -> Result<bool, KernelFault> {
        let same_integrity = self.get(left)?.integrity() == self.get(right)?.integrity();
        Ok(
            same_integrity
                && self.can_write_ids(left, right)?
                && self.can_write_ids(right, left)?,
        )
    }

    /// Evaluates clearance at the event or delivery time. Sharing entries only
    /// within the same instant also keeps historical times out of the table.
    pub fn can_access_id(
        &mut self,
        clearance: &Clearance,
        label: LabelId,
    ) -> Result<bool, KernelFault> {
        if clearance.position != self.position {
            return Err(KernelFault::ClearancePositionMismatch {
                current: self.position,
                clearance: clearance.position,
            });
        }
        let key = (label, Arc::clone(&clearance.requirements));
        if self.access_time != Some(clearance.now) {
            self.access.clear();
            self.access_time = Some(clearance.now);
        }
        if let Some(&allowed) = self.access.get(&key) {
            return Ok(allowed);
        }
        let allowed = clearance.allows(self.get(label)?);
        self.access.insert(key, allowed);
        Ok(allowed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Atom, Label, make_principal};

    #[test]
    fn refuses_unknown_handles_in_every_operand_position() {
        let mut dictionary = LabelDictionary::new();
        let absent = LabelId(u32::MAX);
        let fault = KernelFault::UnknownLabel(absent);
        let clearance = Clearance::new(&make_principal(0, &[]), &[], MemoPosition::default());

        assert_eq!(dictionary.intern(Label::default()), Ok(PUBLIC));
        assert_eq!(dictionary.get(absent), Err(fault));
        assert_eq!(dictionary.join_ids(absent, PUBLIC), Err(fault));
        assert_eq!(dictionary.join_ids(PUBLIC, absent), Err(fault));
        assert_eq!(dictionary.can_write_ids(absent, PUBLIC), Err(fault));
        assert_eq!(dictionary.can_write_ids(PUBLIC, absent), Err(fault));
        assert_eq!(dictionary.equivalent_ids(absent, absent), Err(fault));
        assert_eq!(dictionary.can_access_id(&clearance, absent), Err(fault));
        assert!(dictionary.joins.is_empty());
        assert!(dictionary.writes.is_empty());
        assert!(dictionary.access.is_empty());
    }

    #[test]
    fn label_assignment_order_changes_no_decision() {
        let reader = Atom::User("did:key:alice".into());
        let label = Label {
            confidentiality: vec![vec![reader.clone()]],
            integrity: Vec::new(),
        };
        let unrelated = Label {
            confidentiality: vec![vec![Atom::User("did:key:bob".into())]],
            integrity: Vec::new(),
        };
        let mut first = LabelDictionary::new();
        let mut second = LabelDictionary::new();
        let first_id = first.intern(label.clone()).unwrap();
        second.intern(unrelated).unwrap();
        let second_id = second.intern(label).unwrap();
        assert_ne!(first_id, second_id);

        let clearance = Clearance::new(&make_principal(0, &[reader]), &[], MemoPosition::default());
        for (dictionary, id) in [(&mut first, first_id), (&mut second, second_id)] {
            assert_eq!(dictionary.join_ids(PUBLIC, id), Ok(id));
            assert_eq!(dictionary.can_write_ids(PUBLIC, id), Ok(true));
            assert_eq!(dictionary.can_write_ids(id, PUBLIC), Ok(false));
            assert_eq!(dictionary.can_access_id(&clearance, id), Ok(true));
        }
    }

    #[test]
    fn scopes_memos_to_revisions_and_checks_expiry_at_event_time() {
        let facts = [Atom::User("did:key:alice".into())];
        let mut dictionary = LabelDictionary::new();
        let label = dictionary
            .intern(Label {
                confidentiality: vec![facts.to_vec(), vec![Atom::Expires(30)]],
                integrity: Vec::new(),
            })
            .unwrap();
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
            let expired = Clearance::new(&make_principal(31, &facts), &[], previous);
            let before = dictionary.access.len();
            assert_eq!(dictionary.can_access_id(&live, label), Ok(true));
            assert_eq!(dictionary.can_access_id(&live, label), Ok(true));
            assert_eq!(dictionary.access.len(), before + 1);
            assert_eq!(dictionary.can_access_id(&revoked, label), Ok(false));
            assert_eq!(dictionary.access.len(), 2);
            assert_eq!(dictionary.can_access_id(&expired, label), Ok(false));
            assert_eq!(dictionary.access.len(), 1);
            assert_eq!(dictionary.can_access_id(&live, label), Ok(true));

            assert_eq!(dictionary.can_write_ids(PUBLIC, label), Ok(true));
            assert_eq!(dictionary.can_write_ids(label, PUBLIC), Ok(false));
            assert_eq!(dictionary.writes.len(), 2);
            assert_eq!(dictionary.join_ids(PUBLIC, label), Ok(label));
            assert_eq!(dictionary.join_ids(label, PUBLIC), Ok(label));
            assert_eq!(dictionary.joins.len(), 1);

            assert_eq!(dictionary.advance_positions(position), Ok(()));
            assert!(dictionary.access.is_empty());
            assert!(dictionary.writes.is_empty());
            assert!(dictionary.joins.is_empty());
            assert_eq!(
                dictionary.can_access_id(&live, label),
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
                dictionary.can_access_id(&after_revocation, label),
                Ok(false)
            );
            previous = position;
        }
    }
}
