//! Viewer clearance and integrity floor matching over authenticated evidence.

use std::sync::Arc;

use crate::{
    Atom, FactoredLabel, IntegrityDerivation, IntegrityMatchEnv, IntegrityPattern, MemoPosition,
    Principal, integrity_satisfies_floor, make_principal,
};

/// Clearance for one event or delivery, using the time in its principal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clearance {
    pub(crate) now: u64,
    pub(crate) position: MemoPosition,
    pub(crate) requirements: Arc<AccessRequirements>,
    derivations: Arc<[IntegrityDerivation]>,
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
    /// The caveat kinds the clearance admits (`Principal::admitting`).
    caveats: Vec<String>,
    #[cfg(not(target_arch = "wasm32"))]
    hash: u64,
}

impl AccessRequirements {
    fn new(
        facts: Vec<Atom>,
        required_integrity: Vec<IntegrityPattern>,
        caveats: Vec<String>,
    ) -> Self {
        Self {
            #[cfg(not(target_arch = "wasm32"))]
            hash: {
                use std::hash::{DefaultHasher, Hash, Hasher};
                let mut state = DefaultHasher::new();
                (&facts, &required_integrity, &caveats).hash(&mut state);
                state.finish()
            },
            facts,
            required_integrity,
            caveats,
        }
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
        let mut required_integrity = required_integrity.to_vec();
        crate::sort_unique(&mut required_integrity);
        Self {
            now: principal.now,
            derivations: Arc::default(),
            position,
            requirements: Arc::new(AccessRequirements::new(
                facts,
                required_integrity,
                Vec::new(),
            )),
        }
    }

    /// The same clearance admitting caveats of these kinds
    /// (`Principal::admitting`).
    pub fn admitting(mut self, mut caveats: Vec<String>) -> Self {
        crate::sort_unique(&mut caveats);
        let AccessRequirements {
            facts,
            required_integrity,
            ..
        } = &*self.requirements;
        self.requirements = Arc::new(AccessRequirements::new(
            facts.clone(),
            required_integrity.clone(),
            caveats,
        ));
        self
    }

    /// Compares authenticated facts, floors and derivations only. Any
    /// decision still needs the current clock and dictionary position.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn same_requirements(&self, other: &Self) -> bool {
        self.requirements == other.requirements && self.derivations == other.derivations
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
        let principal = make_principal(self.now, &self.requirements.facts)
            .admitting(&self.requirements.caveats);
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
    fn a_display_admits_only_the_caveat_kinds_it_names_and_only_a_field_write_sets_them_aside() {
        use crate::{CaveatSource, PROMPT_INFLUENCE, PROMPT_INJECTION};
        let mut dictionary = LabelDictionary::new();
        let alice = Atom::User("did:key:alice".into());
        let caveat = |kind: &str| {
            vec![Atom::Caveat {
                kind: kind.into(),
                source: CaveatSource::WebPage("https://a.example".into()),
            }]
        };
        let fetched = dictionary
            .intern(Label {
                confidentiality: vec![
                    vec![alice.clone()],
                    caveat(PROMPT_INJECTION),
                    caveat(PROMPT_INFLUENCE),
                ],
                integrity: vec![],
            })
            .unwrap();
        let display = |who: &Atom, kinds: &[&str]| {
            Clearance::new(
                &make_principal(0, std::slice::from_ref(who)),
                &[],
                MemoPosition::default(),
            )
            .admitting(kinds.iter().map(|k| (*k).into()).collect())
        };
        let both = [PROMPT_INJECTION, PROMPT_INFLUENCE];
        assert!(
            !dictionary
                .can_access_id(&display(&alice, &[]), &fetched)
                .unwrap()
        );
        assert!(
            !dictionary
                .can_access_id(&display(&alice, &[PROMPT_INFLUENCE]), &fetched)
                .unwrap()
        );
        assert!(
            dictionary
                .can_access_id(&display(&alice, &both), &fetched)
                .unwrap()
        );
        assert!(
            !dictionary
                .can_access_id(&display(&Atom::User("did:key:bob".into()), &both), &fetched)
                .unwrap(),
            "admitting the caveats discharges no other clause"
        );
        // Another caveat kind is compared wherever the prompt caveats are not.
        let other = dictionary
            .intern(Label {
                confidentiality: vec![caveat("https://commonfabric.org/cfc/concepts/raw-audio")],
                integrity: vec![],
            })
            .unwrap();
        let code = display(&alice, &crate::WEB_PAGE_CAVEATS);
        assert!(dictionary.can_access_id(&code, &fetched).unwrap());
        assert!(!dictionary.can_access_id(&code, &other).unwrap());
        let field = dictionary
            .intern(Label {
                confidentiality: vec![vec![alice]],
                integrity: vec![],
            })
            .unwrap();
        assert!(
            !dictionary.can_write_ids(&fetched, &field).unwrap(),
            "a caveat fits no declared ceiling"
        );
        assert!(
            dictionary.can_store_ids(&fetched, &field).unwrap(),
            "a field's write sets it aside"
        );
        assert!(
            !dictionary.can_store_ids(&other, &field).unwrap(),
            "but not another kind"
        );
    }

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
}
