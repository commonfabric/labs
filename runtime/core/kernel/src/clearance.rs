//! Viewer clearance and integrity floor matching over authenticated evidence.

use std::sync::Arc;

use crate::{
    Atom, FactoredLabel, IntegrityDerivation, IntegrityMatchEnv, IntegrityPattern, MemoPosition,
    Principal, integrity_satisfies_floor, make_principal,
};

/// Whether a person may read a space. A clearance without an entry for a space
/// does not know.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Membership {
    Reader,
    NotReader,
}

/// Clearance for one event or delivery, using the time in its principal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clearance {
    pub(crate) now: u64,
    pub(crate) position: MemoPosition,
    pub(crate) requirements: Arc<AccessRequirements>,
    derivations: Arc<[IntegrityDerivation]>,

    /// The spaces that this person may not read. The others that are known are
    /// among the facts.
    closed: Arc<[[u8; 32]]>,
}

#[derive(Debug, Eq, PartialEq)]
#[cfg_attr(target_arch = "wasm32", derive(Hash))]
#[cfg_attr(
    all(target_arch = "wasm32", not(feature = "serde")),
    derive(Ord, PartialOrd)
)]
pub(crate) struct AccessRequirements {
    pub(crate) facts: Vec<Atom>,
    required_integrity: Vec<IntegrityPattern>,
    #[cfg(not(target_arch = "wasm32"))]
    hash: u64,
}

impl AccessRequirements {
    /// `facts` are sorted and unique.
    fn new(facts: Vec<Atom>, required_integrity: &[IntegrityPattern]) -> Arc<Self> {
        let mut required_integrity = required_integrity.to_vec();
        crate::sort_unique(&mut required_integrity);
        Arc::new(Self {
            #[cfg(not(target_arch = "wasm32"))]
            hash: {
                use std::hash::{DefaultHasher, Hash, Hasher};
                let mut state = DefaultHasher::new();
                (&facts, &required_integrity).hash(&mut state);
                state.finish()
            },
            facts,
            required_integrity,
        })
    }
}

// One clearance can serve thousands of reads. Hash the immutable requirements
// once. The memo still compares every fact and floor on a hash collision.
#[cfg(not(target_arch = "wasm32"))]
impl std::hash::Hash for AccessRequirements {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        state.write_u64(self.hash);
    }
}

impl Clearance {
    /// Captures the authenticated principal and the read's declared floor
    /// from the given policy and grant snapshots.
    pub fn new(
        principal: &Principal<'_>,
        required_integrity: &[IntegrityPattern],
        position: MemoPosition,
    ) -> Self {
        let mut facts = principal.facts.to_vec();
        crate::sort_unique(&mut facts);
        Self {
            now: principal.now,
            derivations: Arc::default(),
            closed: Arc::default(),
            position,
            requirements: AccessRequirements::new(facts, required_integrity),
        }
    }

    /// The same reader at the same time, held to another declared floor.
    pub fn requiring(&self, required_integrity: &[IntegrityPattern]) -> Self {
        let facts = self.requirements.facts.clone();
        Self {
            requirements: AccessRequirements::new(facts, required_integrity),
            ..self.clone()
        }
    }

    /// Compares authenticated facts, floors and derivations only. Any
    /// decision still needs the current clock and dictionary position.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn same_requirements(&self, other: &Self) -> bool {
        self.requirements == other.requirements
            && self.derivations == other.derivations
            && self.closed == other.closed
    }

    /// Compares the inputs to a clearance except the clock. This comparison
    /// cannot justify reusing a decision that depends on time.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn same_except_time(&self, other: &Self) -> bool {
        self.position == other.position && self.same_requirements(other)
    }

    /// Attaches the verified derivations for this read and its acting principal.
    pub fn with_trust_closure(mut self, derivations: Arc<[IntegrityDerivation]>) -> Self {
        self.derivations = derivations;
        self
    }

    /// States which spaces the person may read, in place of what was known.
    pub fn with_spaces(mut self, spaces: impl IntoIterator<Item = ([u8; 32], Membership)>) -> Self {
        let mut facts = self.requirements.facts.clone();
        facts.retain(|fact| !matches!(fact, Atom::Space(_)));
        let mut closed = Vec::new();
        for (space, membership) in spaces {
            match membership {
                Membership::Reader => facts.push(Atom::Space(space)),
                Membership::NotReader => closed.push(space),
            }
        }
        crate::sort_unique(&mut facts);
        self.requirements = AccessRequirements::new(facts, &self.requirements.required_integrity);
        self.closed = closed.into();
        self
    }

    /// What is known about this person and the space.
    pub fn membership(&self, space: &[u8; 32]) -> Option<Membership> {
        if self.facts().contains(&Atom::Space(*space)) {
            Some(Membership::Reader)
        } else {
            self.closed.contains(space).then_some(Membership::NotReader)
        }
    }

    /// The same person if they could also read these spaces.
    pub(crate) fn supposing(&self, spaces: &[[u8; 32]]) -> Self {
        let mut facts = self.requirements.facts.clone();
        facts.extend(spaces.iter().copied().map(Atom::Space));
        crate::sort_unique(&mut facts);
        Self {
            requirements: AccessRequirements::new(facts, &self.requirements.required_integrity),
            ..self.clone()
        }
    }

    pub(crate) fn facts(&self) -> &[Atom] {
        &self.requirements.facts
    }

    pub(crate) fn requires_evidence(&self) -> bool {
        !self.requirements.required_integrity.is_empty()
    }

    pub(crate) fn uses_trust_closure(&self) -> bool {
        !self.derivations.is_empty()
    }

    /// Requires both confidentiality clearance and the declared integrity floor.
    pub fn allows(&self, label: &FactoredLabel) -> bool {
        self.allows_with_value_digest(label, None)
    }

    /// Checks clearance with the verified digest of the value being read.
    pub fn allows_with_value_digest(
        &self,
        label: &FactoredLabel,
        value_digest: Option<&str>,
    ) -> bool {
        let principal = make_principal(self.now, &self.requirements.facts);
        // RULING-PENDING(LABEL-92)
        label.allows(&principal) && self.satisfies_integrity(label, value_digest)
    }

    /// Matches the label's integrity against the floor and its trust closure.
    pub(crate) fn satisfies_integrity(
        &self,
        label: &FactoredLabel,
        value_digest: Option<&str>,
    ) -> bool {
        integrity_satisfies_floor(
            label.integrity(),
            &self.requirements.required_integrity,
            &IntegrityMatchEnv {
                derivations: &self.derivations,
                value_digest,
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DerivedIntegrity, ExternalIngest, IntegrityAtom, Label, LabelDictionary};

    #[test]
    fn receipt_backed_clearance_requires_the_current_value_digest() {
        let mut dictionary = LabelDictionary::new();
        let digest = "sha256:ingested";
        let receipt = IntegrityAtom::ExternalIngest(ExternalIngest::Channel {
            channel: "inbox".into(),
            audience: "did:key:alice".into(),
            received_at: "2026-12-10T12:00:00Z".into(),
            value_digest: digest.into(),
        });
        let certification = IntegrityAtom::PolicyCertified {
            policy_id: "source-policy".into(),
            enforcer: None,
        };
        let ingested = dictionary
            .intern(Label {
                integrity: vec![receipt.clone()],
                ..Label::default()
            })
            .unwrap();
        let certified = dictionary
            .intern(Label {
                integrity: vec![certification.clone()],
                ..Label::default()
            })
            .unwrap();
        let receipt_floor = [IntegrityPattern::ExternalIngest {
            channel: Some("inbox".into()),
            audience: None,
            kind: None,
            pinned_source: None,
            received_at: None,
            value_digest: None,
        }];
        let concept = "https://example.test/concepts/source";
        let concept_floor = [IntegrityPattern::Concept {
            uri: concept.into(),
        }];
        let principal = make_principal(30, &[]);
        let position = MemoPosition::default();
        let direct = Clearance::new(&principal, &receipt_floor, position);
        let from_receipt =
            Clearance::new(&principal, &concept_floor, position).with_trust_closure(Arc::new([
                IntegrityDerivation {
                    witness: receipt.clone(),
                    conclusion: DerivedIntegrity::Concept(concept.into()),
                },
            ]));
        let to_receipt =
            Clearance::new(&principal, &receipt_floor, position).with_trust_closure(Arc::new([
                IntegrityDerivation {
                    witness: certification,
                    conclusion: DerivedIntegrity::Atom(receipt),
                },
            ]));

        for (clearance, label) in [
            (&direct, &ingested),
            (&from_receipt, &ingested),
            (&to_receipt, &certified),
        ] {
            assert_eq!(dictionary.can_access_id(clearance, label), Ok(false));
            assert_eq!(
                dictionary.can_access_id_with_value_digest(clearance, label, Some(digest)),
                Ok(true)
            );
            assert_eq!(
                dictionary.can_access_id_with_value_digest(
                    clearance,
                    label,
                    Some("sha256:other-value")
                ),
                Ok(false)
            );
            assert_eq!(dictionary.can_access_id(clearance, label), Ok(false));
        }
    }

    #[test]
    fn another_floor_replaces_the_declared_one_and_keeps_the_reader() {
        let atom = |id: &str| IntegrityAtom::PolicyCertified {
            policy_id: id.into(),
            enforcer: None,
        };
        let floor = |uri: &str| [IntegrityPattern::Concept { uri: uri.into() }];
        let concept = "https://example.test/concepts/part";
        let derivations: Arc<[_]> = Arc::new([IntegrityDerivation {
            witness: atom("part"),
            conclusion: DerivedIntegrity::Concept(concept.into()),
        }]);
        let alice = [Atom::User("did:key:alice".into())];
        let page = Clearance::new(
            &make_principal(30, &alice),
            &floor("https://example.test/concepts/page"),
            MemoPosition::default(),
        )
        .with_trust_closure(derivations);
        let part = page.requiring(&floor(concept));

        let mut dictionary = LabelDictionary::new();
        let mut label = |reader: &str, id: &str| {
            let label = Label {
                confidentiality: vec![vec![Atom::User(reader.into())]],
                integrity: vec![atom(id)],
            };
            dictionary.intern(label).unwrap()
        };
        let certified = label("did:key:alice", "part");
        let uncertified = label("did:key:alice", "other");
        let private = label("did:key:bob", "part");
        assert_eq!(dictionary.can_access_id(&page, &certified), Ok(false));
        assert_eq!(dictionary.can_access_id(&part, &certified), Ok(true));
        assert_eq!(dictionary.can_access_id(&part, &uncertified), Ok(false));
        assert_eq!(dictionary.can_access_id(&part, &private), Ok(false));
        assert_eq!(page.requiring(&floor(concept)), part);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn readers_differ_by_what_is_known_about_a_space_and_not_by_the_time() {
        let alice = [Atom::User("did:key:alice".into())];
        let at = |now| Clearance::new(&make_principal(now, &alice), &[], MemoPosition::default());
        let space = [1; 32];
        let reader = |now| at(now).with_spaces([(space, Membership::Reader)]);
        let closed = |now| at(now).with_spaces([(space, Membership::NotReader)]);
        assert!(reader(30).same_except_time(&reader(31)));
        assert!(closed(30).same_except_time(&closed(31)));
        for other in [at(30), reader(30)] {
            assert!(!closed(30).same_requirements(&other));
        }
        assert!(!at(30).same_requirements(&reader(30)));
    }
}
