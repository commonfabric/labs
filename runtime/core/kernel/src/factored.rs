//! Canonical dictionary representation of confidentiality and integrity.

use std::borrow::Cow;
use std::sync::Arc;

use crate::{
    Atom, Clause, Confidentiality, IntegrityAtom, KernelFault, Label, Principal, can_write,
    is_more_restrictive_cnf, join_labels,
};

#[cfg(not(all(target_arch = "wasm32", not(feature = "serde"))))]
pub(crate) type ExchangeUnits = std::collections::HashSet<ExchangeUnit>;
#[cfg(all(target_arch = "wasm32", not(feature = "serde")))]
pub(crate) type ExchangeUnits = crate::index::Index<ExchangeUnit, ()>;

/// Copies two slices in order with a single allocation for the joined list.
fn concatenate<T: Clone>(left: &[T], right: &[T]) -> Vec<T> {
    let mut joined = Vec::with_capacity(left.len() + right.len());
    joined.extend_from_slice(left);
    joined.extend_from_slice(right);
    joined
}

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
    /// Validates each component before keeping it in its own role in the factor.
    pub fn new(
        default_ceiling: Confidentiality,
        lower_ceiling: Confidentiality,
        release_condition: Confidentiality,
    ) -> Result<Self, KernelFault> {
        validate_clauses(&default_ceiling)?;
        validate_clauses(&lower_ceiling)?;
        validate_clauses(&release_condition)?;
        Ok(Self::canonicalize(
            default_ceiling,
            lower_ceiling,
            release_condition,
        ))
    }

    /// Returns the confidentiality expressions in default, lower, and release order.
    pub fn components(&self) -> [&[Clause]; 3] {
        [
            &self.parts.default_ceiling.confidentiality,
            &self.parts.lower_ceiling.confidentiality,
            &self.parts.release_condition.confidentiality,
        ]
    }

    fn canonicalize(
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

    fn allows(&self, principal: &Principal<'_>, labeled_delivery: bool) -> bool {
        let parts = &self.parts;
        parts.default_ceiling.admits(principal, labeled_delivery)
            || (parts.lower_ceiling.admits(principal, labeled_delivery)
                && parts.release_condition.admits(principal, labeled_delivery))
    }

    fn class_shape(&self) -> Self {
        let parts = &self.parts;
        Self::canonicalize(
            mask_deadlines(&parts.default_ceiling.confidentiality),
            mask_deadlines(&parts.lower_ceiling.confidentiality),
            mask_deadlines(&parts.release_condition.confidentiality),
        )
    }

    fn has_deadlines(&self) -> bool {
        let parts = &self.parts;
        has_deadlines(&parts.default_ceiling.confidentiality)
            || has_deadlines(&parts.lower_ceiling.confidentiality)
            || has_deadlines(&parts.release_condition.confidentiality)
    }

    /// Whether `destination` restricts readers at least as much as this factor.
    /// The factor's logical clauses are each clause of the default ceiling with
    /// each clause of the lower ceiling or the release condition.
    fn fits(&self, destination: &FactoredLabel) -> bool {
        let parts = &self.parts;
        parts.default_ceiling.confidentiality.iter().all(|default| {
            let entailed = |other: &Clause| destination.entails(&concatenate(default, other));
            parts.lower_ceiling.confidentiality.iter().all(entailed)
                && parts.release_condition.confidentiality.iter().all(entailed)
        })
    }

    /// Whether one of the factor's logical clauses entails `weaker`.
    fn entails(&self, weaker: &Clause) -> bool {
        let parts = &self.parts;
        parts.default_ceiling.confidentiality.iter().any(|default| {
            let entails = |other: &Clause| clause_entails(&concatenate(default, other), weaker);
            parts.lower_ceiling.confidentiality.iter().any(entails)
                || parts.release_condition.confidentiality.iter().any(entails)
        })
    }
}

/// An immutable canonical label with exchange units conjoined as atomic factors.
#[derive(Clone, Debug, Default, Eq, Hash, PartialEq)]
#[cfg_attr(
    all(target_arch = "wasm32", not(feature = "serde")),
    derive(Ord, PartialOrd)
)]
pub struct FactoredLabel {
    plain: Label,
    exchange_units: Vec<ExchangeUnit>,
}

impl FactoredLabel {
    /// Validates and canonicalizes the plain part and keeps exchange units intact.
    pub fn new(plain: Label, exchange_units: Vec<ExchangeUnit>) -> Result<Self, KernelFault> {
        validate_clauses(&plain.confidentiality)?;
        Ok(Self::canonicalize(plain, exchange_units))
    }

    fn canonicalize(mut plain: Label, mut exchange_units: Vec<ExchangeUnit>) -> Self {
        plain.confidentiality = normalize_confidentiality(plain.confidentiality);
        crate::sort_unique(&mut plain.integrity);
        crate::sort_unique(&mut exchange_units);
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

    /// Whether the label restricts no reader. Its integrity does not matter.
    pub fn is_public(&self) -> bool {
        self.confidentiality().is_empty() && self.exchange_units().is_empty()
    }

    /// Whether `test` holds for each clause and each exchange unit of the label,
    /// as a label of its own with the same integrity. Whoever may read all of
    /// them may read the label.
    pub(crate) fn each_part(&self, test: impl Fn(&Self) -> bool) -> bool {
        self.plain
            .confidentiality
            .iter()
            .all(|clause| test(&self.part(vec![clause.clone()], Vec::new())))
            && self
                .exchange_units
                .iter()
                .all(|unit| test(&self.part(Vec::new(), vec![unit.clone()])))
    }

    fn part(&self, confidentiality: Confidentiality, exchange_units: Vec<ExchangeUnit>) -> Self {
        Self {
            plain: Label {
                confidentiality,
                integrity: self.plain.integrity.clone(),
            },
            exchange_units,
        }
    }

    /// Returns the label without the marks that a person entered the text, or
    /// `None` if it has none.
    pub fn without_direct_event(&self) -> Option<Self> {
        let mut label = self.clone();
        let integrity = &mut label.plain.integrity;
        integrity.retain(|atom| !crate::links::is_direct_event(atom));
        (label != *self).then_some(label)
    }

    /// Returns the label with the same readers and no integrity witnesses.
    pub(crate) fn without_integrity(&self) -> Self {
        Self {
            plain: Label {
                confidentiality: self.plain.confidentiality.clone(),
                integrity: Vec::new(),
            },
            exchange_units: self.exchange_units.clone(),
        }
    }

    /// Returns the atomic factors in canonical order.
    pub fn exchange_units(&self) -> &[ExchangeUnit] {
        &self.exchange_units
    }

    pub(crate) fn has_deadlines(&self) -> bool {
        has_deadlines(self.confidentiality())
            || self.exchange_units.iter().any(|unit| unit.has_deadlines())
    }

    /// Returns the canonical class with each absolute deadline replaced by a slot.
    pub fn class_shape(&self) -> Self {
        Self::canonicalize(
            Label {
                confidentiality: mask_deadlines(self.confidentiality()),
                integrity: self.integrity().to_vec(),
            },
            self.exchange_units
                .iter()
                .map(|unit| unit.class_shape())
                .collect(),
        )
    }

    /// Shares each whole unit across the labels installed in one dictionary.
    pub(crate) fn intern_exchange_units(&mut self, units: &mut ExchangeUnits) {
        for unit in &mut self.exchange_units {
            #[cfg(all(target_arch = "wasm32", not(feature = "serde")))]
            units.intern(unit);
            #[cfg(not(all(target_arch = "wasm32", not(feature = "serde"))))]
            if let Some(stored) = units.get(unit) {
                *unit = stored.clone();
            } else {
                units.insert(unit.clone());
            }
        }
    }

    /// Whether access depends only on the reader, and on no time and no policy
    /// that is evaluated for each read.
    pub fn is_static(&self) -> bool {
        self.static_label().is_some_and(|label| {
            let mut atoms = label.confidentiality.iter().flatten();
            !atoms.any(|a| matches!(a, Atom::ModulePolicy(_) | Atom::SpaceReader { .. }))
        })
    }

    pub(crate) fn static_label(&self) -> Option<&Label> {
        (self.exchange_units.is_empty() && !needs_time(self.confidentiality()))
            .then_some(&self.plain)
    }

    /// Joins the plain labels and retains the exchange units of both inputs.
    pub fn join(&self, other: &Self) -> Self {
        Self::canonicalize(
            join_labels(&self.plain, &other.plain),
            concatenate(&self.exchange_units, &other.exchange_units),
        )
    }

    pub(crate) fn allows(&self, principal: &Principal<'_>, labeled_delivery: bool) -> bool {
        self.plain.admits(principal, labeled_delivery)
            && self
                .exchange_units
                .iter()
                .all(|unit| unit.allows(principal, labeled_delivery))
    }

    pub(crate) fn has_module_policy(&self) -> bool {
        self.confidentiality().iter().any(|clause| {
            clause
                .iter()
                .any(|atom| matches!(atom, Atom::ModulePolicy(_)))
        })
    }

    pub(crate) fn exchange(
        &self,
        records: &[crate::ModulePolicy],
        facts: &[Atom],
    ) -> Result<Cow<'_, Self>, crate::ExchangeFailure> {
        if !self.has_module_policy() {
            return Ok(Cow::Borrowed(self));
        }
        let label = crate::decisions::exchange::evaluate_exchange_rules(
            &self.plain,
            facts,
            records,
            crate::DEFAULT_EXCHANGE_FUEL,
        )?;
        Ok(Cow::Owned(Self::canonicalize(
            label,
            self.exchange_units.clone(),
        )))
    }

    /// The label of what `operation` made of `inputs` and stored in this place.
    pub(crate) fn transformed(&self, inputs: Vec<Self>, operation: &crate::Operation) -> Self {
        let mut labels = Vec::with_capacity(inputs.len());
        let mut confidentiality = self.plain.confidentiality.clone();
        let mut units = self.exchange_units.clone();
        for input in inputs {
            confidentiality.extend_from_slice(&input.plain.confidentiality);
            units.extend_from_slice(&input.exchange_units);
            labels.push(input.into_operand());
        }
        let derived = crate::decisions::exchange::derive_transformed_label(&labels, operation);
        let plain = Label {
            confidentiality,
            integrity: derived.integrity,
        };
        Self::canonicalize(plain, units)
    }

    /// The plain label as the input of a transformation.
    fn into_operand(self) -> Label {
        let mut label = self.plain;
        if !self.exchange_units.is_empty() && label.confidentiality.is_empty() {
            // A factored restriction still counts as a confidential input.
            label.confidentiality.push(Vec::new());
        }
        label
    }

    /// Tests whether the two confidentiality expressions flow in both directions.
    pub fn confidentiality_equivalent(&self, other: &Self) -> bool {
        self == other || (self.fits(other) && other.fits(self))
    }

    pub(crate) fn fits(&self, destination: &Self) -> bool {
        if self.exchange_units.is_empty() && destination.exchange_units.is_empty() {
            return can_write(&self.plain, &destination.plain);
        }
        // Lift the pinned clause comparison to the logical CNF without
        // storing a distributed copy or changing how empty clauses compare.
        self.plain
            .confidentiality
            .iter()
            .all(|source| destination.entails(source))
            && self
                .exchange_units
                .iter()
                .all(|unit| unit.fits(destination))
    }

    /// Whether one of the label's logical clauses entails `weaker`.
    fn entails(&self, weaker: &Clause) -> bool {
        self.plain
            .confidentiality
            .iter()
            .any(|clause| clause_entails(clause, weaker))
            || self.exchange_units.iter().any(|unit| unit.entails(weaker))
    }
}

impl TryFrom<Label> for FactoredLabel {
    type Error = KernelFault;

    fn try_from(label: Label) -> Result<Self, Self::Error> {
        Self::new(label, Vec::new())
    }
}

/// Expiry and caveats are separate conjuncts (§3.1.8).
pub fn validate_clauses(clauses: &[Clause]) -> Result<(), KernelFault> {
    if !clauses.iter().all(|clause| {
        clause.iter().all(|atom| match atom {
            Atom::Caveat { kind, .. } => clause.len() == 1 && crate::caveat::canonical(kind),
            _ => true,
        })
    }) {
        return Err(KernelFault::InvalidCaveatClause);
    }
    if clauses.iter().any(|clause| {
        clause.len() > 1 && clause.iter().any(|atom| matches!(atom, Atom::Expires(_)))
    }) {
        return Err(KernelFault::InvalidExpiryClause);
    }
    Ok(())
}

pub(crate) fn needs_time(clauses: &[Clause]) -> bool {
    clauses.iter().any(|clause| {
        let mut atoms = clause.iter();
        atoms.any(|atom| matches!(atom, Atom::Expires(_) | Atom::Ttl(_)))
    })
}

fn has_deadlines(clauses: &[Clause]) -> bool {
    clauses
        .iter()
        .any(|clause| clause.iter().any(|atom| matches!(atom, Atom::Expires(_))))
}

// This shape is used only for identity. Every expiry has the same marker.
fn mask_deadlines(clauses: &[Clause]) -> Confidentiality {
    clauses
        .iter()
        .map(|clause| {
            let masked = clause.iter().map(|atom| match atom {
                Atom::Expires(_) => Atom::Expires(0),
                other => other.clone(),
            });
            masked.collect()
        })
        .collect()
}

fn clause_entails(stronger: &Clause, weaker: &Clause) -> bool {
    is_more_restrictive_cnf(std::slice::from_ref(weaker), std::slice::from_ref(stronger))
}

/// Applies §3.1.8's clause-granular deduplication and subset absorption to
/// resolved clauses. Ordered alternatives keep their original atom identities.
fn normalize_confidentiality(mut clauses: Confidentiality) -> Confidentiality {
    for clause in &mut clauses {
        crate::sort_unique(clause);
    }
    crate::sort_unique(&mut clauses);
    let mut index = 0;
    while index < clauses.len() {
        let current = &clauses[index];
        if clauses.iter().any(|clause| {
            // Removing a module alternative can expose the larger clause's residual constraint.
            clause.len() < current.len()
                && !clause
                    .iter()
                    .any(|atom| matches!(atom, Atom::ModulePolicy(_)))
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
    fn rejects_disjunctive_expiry_in_each_exchange_component() {
        let mixed = vec![vec![Atom::User("did:key:alice".into()), Atom::Expires(30)]];
        for unit in [
            ExchangeUnit::new(mixed.clone(), vec![], vec![]),
            ExchangeUnit::new(vec![], mixed.clone(), vec![]),
            ExchangeUnit::new(vec![], vec![], mixed),
        ] {
            assert_eq!(unit, Err(KernelFault::InvalidExpiryClause));
        }
    }

    #[test]
    fn a_label_is_static_without_a_time_or_a_policy() {
        let person = Atom::User("alice".into());
        let reader = Atom::SpaceReader {
            space: [3; 32],
            principal: "alice".into(),
        };
        let policy = Atom::ModulePolicy(Box::new(crate::PolicyRef {
            module: [1; 32],
            symbol: "rules".into(),
            digest: [2; 32],
            space: [3; 32],
        }));
        for (atom, expected) in [
            (person, true),
            (Atom::Expires(5), false),
            (reader, false),
            (policy, false),
        ] {
            let label = Label {
                confidentiality: vec![vec![atom]],
                ..Default::default()
            };
            let label = FactoredLabel::try_from(label).unwrap();
            assert_eq!(label.is_static(), expected, "{label:?}");
        }
    }

    #[test]
    fn labels_with_other_authors_or_deadlines_have_the_same_readers() {
        let mut dictionary = LabelDictionary::new();
        let mut readers = |reader: &str, author: &str, deadline, units| {
            let label = Label {
                confidentiality: vec![
                    vec![Atom::User(reader.into())],
                    vec![Atom::Expires(deadline)],
                ],
                integrity: vec![IntegrityAtom::AuthoredBy {
                    sender: author.into(),
                    message_id: None,
                }],
            };
            let label = FactoredLabel::new(label, units).unwrap();
            let label = dictionary.intern(label).unwrap();
            dictionary.readers(label.class_id()).unwrap()
        };
        let first = readers("alice", "bob", 10, vec![]);
        assert!(first.integrity().is_empty());
        assert_eq!(first, readers("alice", "carol", 20, vec![]));
        assert_ne!(first, readers("carol", "bob", 10, vec![]));
        let bob = vec![vec![Atom::User("bob".into())]];
        let unit = ExchangeUnit::new(bob, vec![], vec![]).unwrap();
        assert_ne!(first, readers("alice", "bob", 10, vec![unit]));
    }

    #[test]
    fn a_label_without_the_mark_of_a_person_keeps_its_readers_and_author() {
        let author = IntegrityAtom::AuthoredBy {
            sender: "did:alice".into(),
            message_id: None,
        };
        let label = |integrity| {
            let confidentiality = vec![vec![Atom::User("did:alice".into())]];
            FactoredLabel::try_from(Label {
                confidentiality,
                integrity,
            })
            .unwrap()
        };
        let mark = crate::links::direct_event("did:alice".into());
        let plain = label(vec![author.clone()]);
        assert_eq!(
            label(vec![author, mark]).without_direct_event(),
            Some(plain.clone())
        );
        assert_eq!(plain.without_direct_event(), None);
    }

    #[test]
    fn interns_one_exchange_unit_across_different_labels() {
        let unit = || {
            ExchangeUnit::new(
                vec![vec![Atom::User("did:key:alice".into())]],
                vec![vec![Atom::User("did:key:bob".into())]],
                vec![vec![Atom::Expires(100)]],
            )
            .unwrap()
        };
        let mut dictionary = LabelDictionary::new();
        let unit_only = dictionary
            .intern(FactoredLabel::new(Label::default(), vec![unit()]).unwrap())
            .unwrap();
        let with_clause = dictionary
            .intern(
                FactoredLabel::new(
                    Label {
                        confidentiality: vec![vec![Atom::User("did:key:carol".into())]],
                        integrity: Vec::new(),
                    },
                    vec![unit()],
                )
                .unwrap(),
            )
            .unwrap();
        assert_ne!(unit_only.class_id(), with_clause.class_id());
        let first = dictionary.get(unit_only.class_id()).unwrap();
        let second = dictionary.get(with_clause.class_id()).unwrap();
        assert!(Arc::ptr_eq(
            &first.0.exchange_units()[0].parts,
            &second.0.exchange_units()[0].parts,
        ));
    }
}
