//! Canonical dictionary representation of confidentiality and integrity.

use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::Arc;

use crate::{
    Atom, Clause, Confidentiality, IntegrityAtom, Label, Principal, can_access, can_write,
    is_more_restrictive_cnf, join_labels,
};

/// LABEL-62's atomic factor: default ceiling OR (lower ceiling AND release
/// condition). Each component is a resolved confidentiality expression.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ExchangeUnit {
    parts: Arc<ExchangeParts>,
}

#[derive(Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
struct ExchangeParts {
    default_ceiling: Label,
    lower_ceiling: Label,
    release_condition: Label,
}

impl ExchangeUnit {
    /// Keeps the three components in their separate roles within the factor.
    pub fn new(
        default_ceiling: Confidentiality,
        lower_ceiling: Confidentiality,
        release_condition: Confidentiality,
    ) -> Self {
        let component = |confidentiality| Label {
            confidentiality: normalize_confidentiality(confidentiality),
            integrity: Vec::new(),
        };
        Self {
            parts: Arc::new(ExchangeParts {
                default_ceiling: component(default_ceiling),
                lower_ceiling: component(lower_ceiling),
                release_condition: component(release_condition),
            }),
        }
    }

    fn allows(&self, principal: &Principal<'_>) -> bool {
        can_access(principal, &self.parts.default_ceiling)
            || (can_access(principal, &self.parts.lower_ceiling)
                && can_access(principal, &self.parts.release_condition))
    }

    /// Enumerates the factor's logical clauses one at a time for writer-fit.
    fn clauses(&self) -> impl Iterator<Item = Clause> + '_ {
        self.parts
            .default_ceiling
            .confidentiality
            .iter()
            .flat_map(|default| {
                self.parts
                    .lower_ceiling
                    .confidentiality
                    .iter()
                    .chain(&self.parts.release_condition.confidentiality)
                    .map(move |released| default.iter().chain(released).cloned().collect())
            })
    }
}

/// An immutable canonical label with exchange units conjoined as atomic factors.
#[derive(Clone, Debug, Default, Eq, Hash, PartialEq)]
pub struct FactoredLabel {
    plain: Label,
    exchange_units: Vec<ExchangeUnit>,
}

impl FactoredLabel {
    /// Canonicalizes the plain part and keeps exchange units intact.
    pub fn new(mut plain: Label, mut exchange_units: Vec<ExchangeUnit>) -> Self {
        plain.confidentiality = normalize_confidentiality(plain.confidentiality);
        plain.integrity.sort_unstable();
        plain.integrity.dedup();
        exchange_units.sort_unstable();
        exchange_units.dedup();
        Self {
            plain,
            exchange_units,
        }
    }

    /// Returns the clauses outside the exchange units.
    pub fn confidentiality(&self) -> &[Clause] {
        &self.plain.confidentiality
    }

    /// Returns the immutable integrity witnesses of the label.
    pub fn integrity(&self) -> &[IntegrityAtom] {
        &self.plain.integrity
    }

    /// Returns the atomic factors in canonical order.
    pub fn exchange_units(&self) -> &[ExchangeUnit] {
        &self.exchange_units
    }

    /// Shares each whole unit across the labels installed in one dictionary.
    pub(crate) fn intern_exchange_units(&mut self, units: &mut HashSet<ExchangeUnit>) {
        for unit in &mut self.exchange_units {
            if let Some(stored) = units.get(unit) {
                *unit = stored.clone();
            } else {
                units.insert(unit.clone());
            }
        }
    }

    pub(crate) fn static_label(&self) -> Option<&Label> {
        (self.exchange_units.is_empty() && !needs_time(self.confidentiality()))
            .then_some(&self.plain)
    }

    pub(crate) fn join(&self, other: &Self) -> Self {
        Self::new(
            join_labels(&self.plain, &other.plain),
            self.exchange_units
                .iter()
                .chain(&other.exchange_units)
                .cloned()
                .collect(),
        )
    }

    pub(crate) fn allows(&self, principal: &Principal<'_>) -> bool {
        can_access(principal, &self.plain)
            && self
                .exchange_units
                .iter()
                .all(|unit| unit.allows(principal))
    }

    pub(crate) fn fits(&self, destination: &Self) -> bool {
        if self.exchange_units.is_empty() && destination.exchange_units.is_empty() {
            return can_write(&self.plain, &destination.plain);
        }
        // Lift the pinned clause comparison to the logical CNF without
        // storing a distributed copy or changing how empty clauses compare.
        self.clauses().all(|source| {
            destination
                .clauses()
                .any(|target| clause_entails(&target, &source))
        })
    }

    fn clauses(&self) -> impl Iterator<Item = Cow<'_, Clause>> {
        self.plain.confidentiality.iter().map(Cow::Borrowed).chain(
            self.exchange_units
                .iter()
                .flat_map(ExchangeUnit::clauses)
                .map(Cow::Owned),
        )
    }
}

impl From<Label> for FactoredLabel {
    fn from(label: Label) -> Self {
        Self::new(label, Vec::new())
    }
}

pub(crate) fn needs_time(clauses: &[Clause]) -> bool {
    clauses
        .iter()
        .flatten()
        .any(|atom| matches!(atom, Atom::Expires(_) | Atom::Ttl(_)))
}

fn clause_entails(stronger: &Clause, weaker: &Clause) -> bool {
    is_more_restrictive_cnf(std::slice::from_ref(weaker), std::slice::from_ref(stronger))
}

/// Applies §3.1.8's clause-granular deduplication and subset absorption to
/// resolved clauses. Ordered alternatives keep their original atom identities.
fn normalize_confidentiality(mut clauses: Confidentiality) -> Confidentiality {
    for clause in &mut clauses {
        clause.sort_unstable();
        clause.dedup();
    }
    clauses.sort_unstable();
    clauses.dedup();
    let mut index = 0;
    while index < clauses.len() {
        let current = &clauses[index];
        if clauses.iter().any(|clause| {
            clause.len() < current.len()
                && clause
                    .iter()
                    .all(|atom| current.binary_search(atom).is_ok())
        }) {
            clauses.remove(index);
        } else {
            index += 1;
        }
    }
    clauses
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LabelDictionary;

    #[test]
    fn interns_one_exchange_unit_across_different_labels() {
        let unit = || {
            ExchangeUnit::new(
                vec![vec![Atom::User("did:key:alice".into())]],
                vec![vec![Atom::User("did:key:bob".into())]],
                vec![vec![Atom::Expires(100)]],
            )
        };
        let mut dictionary = LabelDictionary::new();
        let unit_only = dictionary
            .intern(FactoredLabel::new(Label::default(), vec![unit()]))
            .unwrap();
        let with_clause = dictionary
            .intern(FactoredLabel::new(
                Label {
                    confidentiality: vec![vec![Atom::User("did:key:carol".into())]],
                    integrity: Vec::new(),
                },
                vec![unit()],
            ))
            .unwrap();
        assert_ne!(unit_only, with_clause);
        let first = dictionary.get(unit_only).unwrap();
        let second = dictionary.get(with_clause).unwrap();
        assert!(Arc::ptr_eq(
            &first.exchange_units()[0].parts,
            &second.exchange_units()[0].parts,
        ));
    }
}
