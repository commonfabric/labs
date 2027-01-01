//! Viewer clearance and integrity floor matching over authenticated evidence.

use std::sync::Arc;

use crate::{
    Atom, FactoredLabel, IntegrityDerivation, IntegrityMatchEnv, IntegrityPattern, MemoPosition,
    Principal, integrity_satisfies_floor, make_principal,
};

/// Whether a person may read a space. Without this answer, a clearance does not
/// know.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Membership {
    Reader,
    NotReader,
}

/// The facts of each person whom a session names as a limit of what it reads
/// (IDENT-17). The limit admits a label if each of its clauses admits one of these
/// persons. A limit without persons admits public data only.
pub type ReadLimit = Vec<Vec<Atom>>;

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
    /// The persons as whom the session reads. A clause that one of them may read
    /// is met. There is at least one.
    readers: Vec<Reader>,
    required_integrity: Vec<IntegrityPattern>,
    labeled_delivery: bool,
    #[cfg(not(target_arch = "wasm32"))]
    hash: u64,
}

/// What is known about one person.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
struct Person {
    /// Sorted and unique. A space is here if the person may read it.
    facts: Vec<Atom>,
    /// The spaces that the person may not read, sorted and unique.
    closed: Vec<[u8; 32]>,
}

impl Person {
    fn new(mut facts: Vec<Atom>, mut closed: Vec<[u8; 32]>) -> Self {
        crate::sort_unique(&mut facts);
        crate::sort_unique(&mut closed);
        Self { facts, closed }
    }

    fn membership(&self, space: &[u8; 32]) -> Option<Membership> {
        if self.facts.contains(&Atom::Space(*space)) {
            Some(Membership::Reader)
        } else {
            self.closed.contains(space).then_some(Membership::NotReader)
        }
    }
}

/// A person as whom a session reads, and the limit that the session has on it.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
#[cfg_attr(
    all(target_arch = "wasm32", not(feature = "serde")),
    derive(Ord, PartialOrd)
)]
struct Reader {
    person: Person,
    /// Each person whom the limit names.
    limit: Option<Vec<Person>>,
}

impl Reader {
    fn new(facts: &[Atom], limit: Option<&ReadLimit>) -> Self {
        let person = |facts: &[Atom]| Person::new(facts.to_vec(), Vec::new());
        let named = limit.map(|limit| limit.iter().map(|facts| person(facts)).collect());
        Self::of(person(facts), named)
    }

    fn of(person: Person, mut limit: Option<Vec<Person>>) -> Self {
        if let Some(limit) = &mut limit {
            crate::sort_unique(limit);
        }
        Self { person, limit }
    }

    /// Whether the person may read the label, and one person whom the limit names
    /// may read it too. A limit that names nobody admits public data.
    fn may_read(&self, may_read: &impl Fn(&[Atom]) -> bool, public: bool) -> bool {
        may_read(&self.person.facts)
            && self
                .limit
                .as_ref()
                .is_none_or(|limit| public || limit.iter().any(|person| may_read(&person.facts)))
    }
}

impl AccessRequirements {
    fn new(
        readers: Vec<Reader>,
        required_integrity: &[IntegrityPattern],
        labeled_delivery: bool,
    ) -> Arc<Self> {
        let mut required_integrity = required_integrity.to_vec();
        crate::sort_unique(&mut required_integrity);
        Arc::new(Self {
            #[cfg(not(target_arch = "wasm32"))]
            hash: {
                use std::hash::{DefaultHasher, Hash, Hasher};
                let mut state = DefaultHasher::new();
                (&readers, &required_integrity, labeled_delivery).hash(&mut state);
                state.finish()
            },
            readers,
            required_integrity,
            labeled_delivery,
        })
    }
}

// One clearance can serve thousands of reads. Hash the immutable requirements
// once. The memo still compares every fact, limit and floor on a hash collision.
#[cfg(not(target_arch = "wasm32"))]
impl std::hash::Hash for AccessRequirements {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        state.write_u64(self.hash);
    }
}

impl Clearance {
    /// Captures the authenticated principal, the read's declared floor and the
    /// limit of the session from the given policy and grant snapshots.
    pub fn new(
        principal: &Principal<'_>,
        required_integrity: &[IntegrityPattern],
        position: MemoPosition,
        limit: Option<&ReadLimit>,
    ) -> Self {
        let readers = vec![Reader::new(principal.facts, limit)];
        Self {
            now: principal.now,
            derivations: Arc::default(),
            position,
            requirements: AccessRequirements::new(readers, required_integrity, false),
        }
    }

    /// The same session, which another person lets read as that person too,
    /// within the limit of that grant.
    pub fn or_as(&self, facts: &[Atom], limit: Option<&ReadLimit>) -> Self {
        let mut readers = self.requirements.readers.clone();
        readers.push(Reader::new(facts, limit));
        Self {
            requirements: AccessRequirements::new(
                readers,
                &self.requirements.required_integrity,
                self.requirements.labeled_delivery,
            ),
            ..self.clone()
        }
    }

    /// Selects a boundary that passes on a field with its label. The memo distinguishes
    /// this boundary from a read by the same principal without a display.
    pub fn for_labeled_delivery(mut self) -> Self {
        self.requirements = AccessRequirements::new(
            self.requirements.readers.clone(),
            &self.requirements.required_integrity,
            true,
        );
        self
    }

    pub(crate) fn for_service(&self, recipient: crate::Recipient) -> std::borrow::Cow<'_, Self> {
        let labeled = recipient == crate::Recipient::LabeledService;
        if self.requirements.labeled_delivery == labeled {
            return std::borrow::Cow::Borrowed(self);
        }
        std::borrow::Cow::Owned(Self {
            requirements: AccessRequirements::new(
                self.requirements.readers.clone(),
                &self.requirements.required_integrity,
                labeled,
            ),
            ..self.clone()
        })
    }

    /// The same reader at the same time, held to another declared floor.
    pub fn requiring(&self, required_integrity: &[IntegrityPattern]) -> Self {
        let readers = self.requirements.readers.clone();
        Self {
            requirements: AccessRequirements::new(
                readers,
                required_integrity,
                self.requirements.labeled_delivery,
            ),
            ..self.clone()
        }
    }

    /// A reader at the same time of whom only these facts are known.
    pub fn knowing(&self, facts: Vec<Atom>) -> Self {
        let reader = Reader::new(&facts, None);
        Self {
            requirements: AccessRequirements::new(vec![reader], &[], false),
            derivations: Arc::default(),
            ..self.clone()
        }
    }

    /// Compares authenticated facts, limits, floors and derivations only. Any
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

    /// States which spaces each person may read as whom the session reads, or whom
    /// one of its limits names. This replaces what was known. `spaces` gets the
    /// other facts of one person and answers for that person.
    pub fn with_spaces<I>(&self, spaces: impl Fn(&[Atom]) -> I) -> Self
    where
        I: IntoIterator<Item = ([u8; 32], Membership)>,
    {
        self.map_persons(|person| {
            let mut facts = person.facts.clone();
            facts.retain(|fact| !matches!(fact, Atom::Space(_)));
            let answers = spaces(&facts);
            let mut closed = Vec::new();
            for (space, membership) in answers {
                match membership {
                    Membership::Reader => facts.push(Atom::Space(space)),
                    Membership::NotReader => closed.push(space),
                }
            }
            Person::new(facts, closed)
        })
    }

    /// Whether an answer about the space is missing for one of the persons.
    pub(crate) fn must_ask(&self, space: &[u8; 32]) -> bool {
        self.persons()
            .any(|person| person.membership(space).is_none())
    }

    /// The same session if each person without an answer about one of these spaces
    /// could read it.
    pub(crate) fn supposing(&self, spaces: &[[u8; 32]]) -> Self {
        self.map_persons(|person| {
            let mut facts = person.facts.clone();
            let open = spaces.iter().filter(|s| person.membership(s).is_none());
            facts.extend(open.copied().map(Atom::Space));
            Person::new(facts, person.closed.clone())
        })
    }

    fn map_persons(&self, change: impl Fn(&Person) -> Person) -> Self {
        let readers = self.requirements.readers.iter().map(|reader| {
            let limit = reader.limit.as_ref();
            Reader::of(
                change(&reader.person),
                limit.map(|named| named.iter().map(&change).collect()),
            )
        });
        Self {
            requirements: AccessRequirements::new(
                readers.collect(),
                &self.requirements.required_integrity,
                self.requirements.labeled_delivery,
            ),
            ..self.clone()
        }
    }

    /// Everybody whose facts can affect this decision, including the people named
    /// by a read limit.
    fn persons(&self) -> impl Iterator<Item = &Person> {
        self.requirements.readers.iter().flat_map(|reader| {
            let named = reader.limit.iter().flatten();
            std::iter::once(&reader.person).chain(named)
        })
    }

    /// Every set of facts whose policy exchange can affect this decision,
    /// including those of the people named by a read limit.
    pub(crate) fn facts(&self) -> impl Iterator<Item = &[Atom]> {
        self.persons().map(|person| person.facts.as_slice())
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
        self.may_read(label, |label, facts| {
            // RULING-PENDING(LABEL-92)
            label.allows(
                &make_principal(self.now, facts),
                self.requirements.labeled_delivery,
            )
        }) && self.satisfies_integrity(label, value_digest)
    }

    /// The same for a label that names policies of `records`. Each person's own
    /// facts decide what the policies release to that person.
    pub(crate) fn allows_with_policies(
        &self,
        label: &FactoredLabel,
        records: &[crate::ModulePolicy],
        value_digest: Option<&str>,
    ) -> bool {
        self.may_read(label, |label, facts| {
            label.exchange(records, facts).is_ok_and(|label| {
                label.allows(
                    &make_principal(self.now, facts),
                    self.requirements.labeled_delivery,
                )
            })
        }) && self.satisfies_integrity(label, value_digest)
    }

    /// Whether the session may read each part of the label as one of its readers,
    /// where `allows` says what a person with the given facts may read.
    fn may_read(
        &self,
        label: &FactoredLabel,
        allows: impl Fn(&FactoredLabel, &[Atom]) -> bool,
    ) -> bool {
        let readers = &self.requirements.readers;
        let one = |label: &FactoredLabel| {
            let public = label.is_public();
            readers
                .iter()
                .any(|reader| reader.may_read(&|facts| allows(label, facts), public))
        };
        // Different persons can meet different parts of a label.
        let several = readers.len() > 1
            || readers
                .iter()
                .any(|reader| reader.limit.as_ref().is_some_and(|limit| limit.len() > 1));
        one(label) || several && label.parts().all(|part| one(&part))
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

    fn users(names: &[&str]) -> Vec<Atom> {
        names.iter().map(|&name| Atom::User(name.into())).collect()
    }

    fn named(names: &[&str]) -> ReadLimit {
        names.iter().map(|&name| users(&[name])).collect()
    }

    fn session(name: &str, limit: Option<&[&str]>) -> Clearance {
        let limit = limit.map(named);
        let position = MemoPosition::default();
        let facts = users(&[name]);
        Clearance::new(&make_principal(0, &facts), &[], position, limit.as_ref())
    }

    /// Whether each session may read a label with the given clauses. All of them ask
    /// one dictionary, which remembers its answers.
    fn assert_reads(cases: &[(Clearance, &[&[&str]], bool)]) {
        let mut dictionary = LabelDictionary::new();
        for (session, clauses, expected) in cases {
            let label = Label {
                confidentiality: clauses.iter().map(|names| users(names)).collect(),
                ..Label::default()
            };
            let label = dictionary.intern(label).unwrap();
            for _ in 0..2 {
                let allowed = dictionary.can_access_id(session, &label);
                assert_eq!(allowed, Ok(*expected), "{session:?} {clauses:?}");
            }
            let shape = dictionary.resolve(&label).unwrap();
            assert_eq!(session.allows(shape), *expected);
        }
    }

    // RULING-PENDING(IDENT-17)
    #[test]
    fn a_limit_admits_a_label_if_each_clause_admits_a_named_person() {
        let ada = |limit| session("ada", limit);
        assert_reads(&[
            (ada(None), &[&["ada"]], true),
            (ada(Some(&[])), &[], true),
            (ada(Some(&[])), &[&["ada"]], false),
            (ada(Some(&["ada"])), &[&["ada"]], true),
            (ada(Some(&["ben"])), &[&["ada"]], false),
            (ada(Some(&["ben"])), &[&["ada", "ben"]], true),
            // Another person's data stays unreadable when the limit names them.
            (ada(Some(&["ben"])), &[&["ben"]], false),
            (
                ada(Some(&["ben", "cleo"])),
                &[&["ada", "ben"], &["ada", "cleo"]],
                true,
            ),
            (
                ada(Some(&["ben"])),
                &[&["ada", "ben"], &["ada", "cleo"]],
                false,
            ),
        ]);
    }

    /// What the grant admits is held to the limit of the grant only (IDENT-24).
    #[test]
    fn a_grant_adds_a_person_with_a_limit_of_its_own() {
        let profile = |own, grant: Option<&[&str]>| {
            session("profile", own).or_as(&users(&["ada"]), grant.map(named).as_ref())
        };
        assert_reads(&[
            (profile(None, None), &[&["ada"]], true),
            (profile(None, None), &[&["profile"]], true),
            (profile(None, None), &[&["ada"], &["profile"]], true),
            (profile(None, None), &[&["ada"], &["ben"]], false),
            (profile(None, Some(&[])), &[&["ada"]], false),
            (profile(None, Some(&[])), &[&["profile"]], true),
            (profile(Some(&[]), None), &[&["ada"]], true),
            (profile(Some(&[]), None), &[&["profile"]], false),
            (
                profile(Some(&[]), Some(&["ada"])),
                &[&["ada"], &["profile"]],
                false,
            ),
        ]);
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
        let direct = Clearance::new(&principal, &receipt_floor, position, None);
        let from_receipt = Clearance::new(&principal, &concept_floor, position, None)
            .with_trust_closure(Arc::new([IntegrityDerivation {
                witness: receipt.clone(),
                conclusion: DerivedIntegrity::Concept(concept.into()),
            }]));
        let to_receipt = Clearance::new(&principal, &receipt_floor, position, None)
            .with_trust_closure(Arc::new([IntegrityDerivation {
                witness: certification,
                conclusion: DerivedIntegrity::Atom(receipt),
            }]));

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
            None,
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
        let position = MemoPosition::default();
        let at = |now| Clearance::new(&make_principal(now, &alice), &[], position, None);
        let space = [1; 32];
        let reader = |now| at(now).with_spaces(|_| [(space, Membership::Reader)]);
        let closed = |now| at(now).with_spaces(|_| [(space, Membership::NotReader)]);
        assert!(reader(30).same_except_time(&reader(31)));
        assert!(closed(30).same_except_time(&closed(31)));
        for other in [at(30), reader(30)] {
            assert!(!closed(30).same_requirements(&other));
        }
        assert!(!at(30).same_requirements(&reader(30)));
    }
}
