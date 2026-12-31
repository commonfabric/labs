//! What the kernel says when a label or its evidence forbids something. Only the
//! checks below create a [`Denied`], so whoever holds one knows that the kernel
//! decided, and not a role, a limit or a missing part of the host.

use crate::{Clearance, KernelFault, LabelDictionary, TimedLabel};

/// What was missing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Check {
    /// Whoever would receive the value may not read it.
    Readers,

    /// Somebody who can read the field may not read the value.
    FieldReaders,

    /// The value lacks the required evidence. After `check_read` this also means
    /// that the person could read the value without the requirement. After
    /// `check_evidence` it says nothing about readers.
    Integrity,
}

/// A decision of the kernel against one value. It has no public constructor and
/// cannot be copied, so one decision gives one refusal.
#[derive(Debug, Eq, PartialEq)]
pub struct Denied {
    check: Check,
    value: TimedLabel,
    field: Option<TimedLabel>,
}

impl Denied {
    pub fn check(&self) -> Check {
        self.check
    }

    /// The label of the value. It can name people, so it goes only to somebody
    /// who may read the value.
    pub fn value(&self) -> &TimedLabel {
        &self.value
    }

    /// The label that the field declares, for a write.
    pub fn field(&self) -> Option<&TimedLabel> {
        self.field.as_ref()
    }
}

/// Who learns what somebody sends to a service.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Recipient {
    /// The service alone. What it answers depends on nothing that another
    /// request sent.
    Service,

    /// A service that receives each part with its label and checks the
    /// observation policy before exposing that part to a model.
    LabeledService,

    /// Others can see what arrives, or read it back later.
    Everyone,
}

impl Recipient {
    // SPEC-PENDING https://github.com/commonfabric/specs/pull/166
    fn accepts(self, public: bool) -> bool {
        self != Self::Everyone || public
    }

    /// Checks the recipient of data already delivered to the acting person.
    /// A run can hold a value by handle outside the model's observation ceiling.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn may_send(self, delivered: &crate::Label) -> bool {
        self.accepts(delivered.confidentiality.is_empty())
    }

    /// Checks one transfer of already delivered inputs. Only a command
    /// selected for this transfer can lift its author's restrictions.
    // SPEC-PENDING https://github.com/commonfabric/specs/pull/166
    #[cfg(not(target_arch = "wasm32"))]
    pub fn may_leave<'a>(
        self,
        known: Option<&crate::Label>,
        changes: bool,
        mut commands: impl Iterator<Item = &'a crate::PromptSlotInfluence>,
        release: Option<usize>,
    ) -> Result<(), Check> {
        let known = known.ok_or(Check::Readers)?;
        if !self.may_send(known) {
            let command = release.and_then(|index| commands.nth(index));
            if !command.is_some_and(|command| {
                command.role == crate::PromptSlotRole::DirectCommand
                    && crate::links::may_lift(known, &command.subject)
            }) {
                return Err(Check::Readers);
            }
        } else if changes && !commands.any(|c| c.role == crate::PromptSlotRole::DirectCommand) {
            return Err(Check::Integrity);
        }
        Ok(())
    }
}

/// The answer of a check.
#[derive(Debug, Eq, PartialEq)]
#[must_use]
pub enum Access {
    Allowed,
    Refused(Denied),

    /// The answer depends on who may read the space, which the clearance does not
    /// know for each of its persons. The value is not read until that is known.
    Unknown([u8; 32]),
}

/// A fault says that the kernel could not decide, for example because the record
/// of a policy in the label is not installed. It is not a refusal.
pub type Checked = Result<Access, KernelFault>;

impl LabelDictionary {
    /// Decides whether this person may read the value. A clearance can also
    /// require evidence. The refusal says that evidence is missing only if the
    /// person could read the value without the requirement. Where a missing
    /// answer about a space decides, it names one such space to ask about.
    pub fn check_read(&mut self, who: &Clearance, value: &TimedLabel) -> Checked {
        if self.can_access_id(who, value)? {
            return Ok(Access::Allowed);
        }
        for facts in who.facts() {
            self.check_exchange(value, facts)?;
        }
        let person = who.requiring(&[]);
        let check = if who.requires_evidence() && self.can_access_id(&person, value)? {
            Check::Integrity
        } else if let Some(space) = self.missing_answer(&person, value)? {
            return Ok(Access::Unknown(space));
        } else {
            Check::Readers
        };
        Ok(refused(check, value, None))
    }

    /// For a value that this session cannot read by what is known: a space whose
    /// readers would have to be asked about. `None` if no answer would help.
    fn missing_answer(
        &mut self,
        who: &Clearance,
        value: &TimedLabel,
    ) -> Result<Option<[u8; 32]>, KernelFault> {
        let mut asked = self.resolve(value)?.spaces();
        asked.retain(|space| who.must_ask(space));
        if asked.is_empty() || !self.can_access_id(&who.supposing(&asked), value)? {
            return Ok(None);
        }
        // Leave out each space that is not needed beside the others.
        for i in (0..asked.len()).rev() {
            let space = asked.remove(i);
            if !self.can_access_id(&who.supposing(&asked), value)? {
                asked.insert(i, space);
            }
        }
        Ok(asked.first().copied())
    }

    /// Decides whether a request of the person `asking` may carry the value to a
    /// service. The person must be allowed to read it. A service that others
    /// can read takes only labels without confidentiality restrictions.
    pub fn may_send(&mut self, asking: &Clearance, value: &TimedLabel, to: Recipient) -> Checked {
        let read = self.check_read(&asking.for_service(to), value)?;
        // No answer about a space makes such a value fit for this recipient.
        if !matches!(read, Access::Refused(_)) && !to.accepts(self.is_public(value)) {
            return Ok(refused(Check::Readers, value, None));
        }
        Ok(read)
    }

    /// Decides whether everybody who can read the field may read the value. The
    /// field's own policies are compared and not evaluated, so a missing record
    /// of one of them does not change the answer.
    pub fn check_write(&mut self, value: &TimedLabel, field: &TimedLabel) -> Checked {
        if self.can_write_ids(value, field)? {
            return Ok(Access::Allowed);
        }
        self.check_exchange(value, &[])?;
        Ok(refused(Check::FieldReaders, value, Some(field)))
    }

    /// Decides whether the value has the evidence that `floor` requires. It does
    /// not decide whether anybody may read the value.
    pub fn check_evidence(&self, floor: &Clearance, value: &TimedLabel) -> Checked {
        if self.satisfies_integrity_id(floor, value)? {
            return Ok(Access::Allowed);
        }
        Ok(refused(Check::Integrity, value, None))
    }
}

fn refused(check: Check, value: &TimedLabel, field: Option<&TimedLabel>) -> Access {
    Access::Refused(Denied {
        check,
        value: value.clone(),
        field: field.cloned(),
    })
}

#[cfg(test)]
mod tests {
    use std::slice::from_ref;

    use super::*;
    use crate::{
        Atom, ExchangeFailure, ExchangeRule, ExchangeUnit, FactoredLabel, IntegrityAtom,
        IntegrityPattern, Label, Membership, MemoPosition, ModulePolicy, PolicyRef, make_principal,
    };

    fn user(name: &str) -> Atom {
        Atom::User(name.into())
    }

    fn person(facts: &[Atom], required: &[IntegrityPattern]) -> Clearance {
        Clearance::new(
            &make_principal(0, facts),
            required,
            MemoPosition::default(),
            None,
        )
    }

    fn check_of(access: Checked) -> Option<Check> {
        let access = access.unwrap();
        assert!(!matches!(access, Access::Unknown(_)), "{access:?}");
        match access {
            Access::Refused(denied) => Some(denied.check()),
            _ => None,
        }
    }

    #[test]
    fn only_a_reader_learns_that_evidence_is_missing() {
        let mut labels = LabelDictionary::new();
        let note = labels
            .intern(Label {
                confidentiality: vec![vec![user("ada")]],
                integrity: vec![IntegrityAtom::PolicyCertified {
                    policy_id: "kitchen".into(),
                    enforcer: None,
                }],
            })
            .unwrap();
        let certified = |id: &str| {
            [IntegrityPattern::PolicyCertified {
                policy_id: Some(id.into()),
                enforcer: None,
            }]
        };
        for (name, floor, expected) in [
            ("ada", "kitchen", None),
            ("ada", "bakery", Some(Check::Integrity)),
            ("ben", "kitchen", Some(Check::Readers)),
            ("ben", "bakery", Some(Check::Readers)),
        ] {
            let who = person(&[user(name)], &certified(floor));
            let access = labels.check_read(&who, &note);
            assert_eq!(check_of(access), expected, "{name}, {floor}");
        }
        let nobody = person(&[], &certified("bakery"));
        let access = labels.check_evidence(&nobody, &note);
        assert_eq!(check_of(access), Some(Check::Integrity));
    }

    #[test]
    fn a_space_admits_its_readers_and_a_missing_answer_is_no_refusal() {
        let (a, b) = ([1; 32], [2; 32]);
        let [in_a, in_b] = [a, b].map(Atom::Space);
        let ada = || person(&[user("ada")], &[]);
        let mut labels = LabelDictionary::new();
        let mut label = |confidentiality: &[&[Atom]]| {
            let confidentiality = confidentiality.iter().map(|c| c.to_vec()).collect();
            labels
                .intern(Label {
                    confidentiality,
                    ..Label::default()
                })
                .unwrap()
        };
        let one = label(&[from_ref(&in_a)]);
        let shared = label(&[&[user("ben"), in_a.clone()]]);
        let both = label(&[from_ref(&in_a), from_ref(&in_b)]);
        let either = label(&[&[in_a.clone(), in_b.clone()]]);
        let of_ben = label(&[from_ref(&in_a), &[user("ben")]]);
        let nested = FactoredLabel::new(
            Label::default(),
            vec![ExchangeUnit::new(vec![vec![user("ben")]], vec![vec![in_a]], vec![]).unwrap()],
        );
        let nested = labels.intern(nested.unwrap()).unwrap();

        // `None` is "allowed", and `Some(None)` is "refused".
        let mut read =
            |who: &Clearance, value: &TimedLabel| match labels.check_read(who, value).unwrap() {
                Access::Allowed => None,
                Access::Refused(denied) => {
                    assert_eq!(denied.check(), Check::Readers);
                    Some(None)
                }
                Access::Unknown(space) => Some(Some(space)),
            };
        use Membership::{NotReader, Reader};
        for value in [&one, &shared, &nested] {
            assert_eq!(read(&ada(), value), Some(Some(a)));
            assert_eq!(read(&ada().with_spaces(|_| [(a, Reader)]), value), None);
            assert_eq!(
                read(&ada().with_spaces(|_| [(a, NotReader)]), value),
                Some(None)
            );
        }
        assert_eq!(read(&person(&[user("ben")], &[]), &shared), None);
        // No answer about a space helps against the clause of another person.
        assert_eq!(read(&ada(), &of_ben), Some(None));

        for (known, of_both, of_either) in [
            (vec![], Some(Some(a)), Some(Some(a))),
            (vec![(a, Reader)], Some(Some(b)), None),
            (vec![(a, NotReader)], Some(None), Some(Some(b))),
            (vec![(a, NotReader), (b, Reader)], Some(None), None),
            (vec![(a, NotReader), (b, NotReader)], Some(None), Some(None)),
            (vec![(a, Reader), (b, Reader)], None, None),
        ] {
            let who = ada().with_spaces(|_| known.clone());
            assert_eq!(read(&who, &both), of_both, "{known:?}");
            assert_eq!(read(&who, &either), of_either, "{known:?}");
        }

        // A later answer replaces the one before, also where a decision is kept.
        let left = ada()
            .with_spaces(|_| [(a, Reader)])
            .with_spaces(|_| [(a, NotReader)]);
        assert_eq!(read(&left, &one), Some(None));
        assert!(!left.must_ask(&a) && left.must_ask(&b));
    }

    #[test]
    fn each_person_of_a_session_needs_an_answer_about_the_space() {
        use Membership::{NotReader, Reader};
        let space = [1; 32];
        let mut labels = LabelDictionary::new();
        let note = labels
            .intern(Label {
                confidentiality: vec![vec![Atom::Space(space)]],
                ..Label::default()
            })
            .unwrap();
        let limit = vec![vec![user("ben")], vec![user("cleo")]];
        let ada = [user("ada")];
        let new = |limit| {
            let position = MemoPosition::default();
            Clearance::new(&make_principal(0, &ada), &[], position, limit)
        };
        // Ada, whose session may read only what Ben or Cleo may read too.
        let limited = new(Some(&limit));
        // Ada's session, which may also read as Ben.
        let granted = new(None).or_as(&limit[0], None);
        let unknown = Ok(Access::Unknown(space));
        for (who, answers, expected) in [
            (&limited, vec![("ada", Reader)], None),
            (&limited, vec![("ben", Reader)], None),
            (&limited, vec![("ada", Reader), ("ben", NotReader)], None),
            (
                &limited,
                vec![("ada", Reader), ("cleo", Reader)],
                Some(true),
            ),
            (&limited, vec![("ada", NotReader)], Some(false)),
            (
                &limited,
                vec![("ada", Reader), ("ben", NotReader), ("cleo", NotReader)],
                Some(false),
            ),
            (&granted, vec![("ada", NotReader)], None),
            (
                &granted,
                vec![("ada", NotReader), ("ben", Reader)],
                Some(true),
            ),
            (
                &granted,
                vec![("ada", NotReader), ("ben", NotReader)],
                Some(false),
            ),
        ] {
            let who = who.with_spaces(|facts| {
                let mut known = answers
                    .iter()
                    .filter(|(name, _)| facts.contains(&user(name)));
                known.next().map(|(_, membership)| (space, *membership))
            });
            let read = labels.check_read(&who, &note);
            match expected {
                None => assert_eq!(read, unknown, "{answers:?}"),
                Some(true) => assert_eq!(read, Ok(Access::Allowed), "{answers:?}"),
                Some(false) => assert_eq!(check_of(read), Some(Check::Readers), "{answers:?}"),
            }
        }
    }

    #[test]
    fn a_request_waits_for_an_answer_about_a_space_only_if_it_could_be_sent() {
        let space = [1; 32];
        let mut labels = LabelDictionary::new();
        let note = labels
            .intern(Label {
                confidentiality: vec![vec![Atom::Space(space)]],
                ..Label::default()
            })
            .unwrap();
        let ada = person(&[user("ada")], &[]);
        for to in [Recipient::Service, Recipient::LabeledService] {
            assert_eq!(labels.may_send(&ada, &note, to), Ok(Access::Unknown(space)));
        }
        let refused = labels.may_send(&ada, &note, Recipient::Everyone);
        assert_eq!(check_of(refused), Some(Check::Readers));
    }

    #[test]
    fn an_atom_of_a_later_version_admits_nobody() {
        let unknown = crate::UnknownAtom::new("group".into(), vec![1, 2, 3]).unwrap();
        let unknown = Atom::Unknown(Box::new(unknown));
        let mut labels = LabelDictionary::new();
        let mut label = |clause: &[Atom]| {
            labels
                .intern(Label {
                    confidentiality: vec![clause.to_vec()],
                    ..Label::default()
                })
                .unwrap()
        };
        let alone = label(std::slice::from_ref(&unknown));
        let shared = label(&[user("ada"), unknown.clone()]);
        let public = labels.public();
        // Also not for somebody who states the same atom as a fact.
        let ben = person(&[user("ben"), unknown], &[]);
        let ada = person(&[user("ada")], &[]);
        for (who, value, check) in [
            (&ben, &alone, Some(Check::Readers)),
            (&ben, &shared, Some(Check::Readers)),
            (&ada, &alone, Some(Check::Readers)),
            (&ada, &shared, None),
        ] {
            assert_eq!(check_of(labels.check_read(who, value)), check);
        }
        for (field, check) in [(&alone, None), (&public, Some(Check::FieldReaders))] {
            assert_eq!(check_of(labels.check_write(&alone, field)), check);
        }
    }

    #[test]
    fn a_missing_answer_comes_before_missing_evidence() {
        let space = [1; 32];
        let mut labels = LabelDictionary::new();
        let note = labels
            .intern(Label {
                confidentiality: vec![vec![Atom::Space(space)]],
                ..Label::default()
            })
            .unwrap();
        let floor = [IntegrityPattern::PolicyCertified {
            policy_id: Some("kitchen".into()),
            enforcer: None,
        }];
        let ada = person(&[user("ada")], &floor);
        assert_eq!(labels.check_read(&ada, &note), Ok(Access::Unknown(space)));
        for (membership, check) in [
            (Membership::Reader, Check::Integrity),
            (Membership::NotReader, Check::Readers),
        ] {
            let ada = ada.clone().with_spaces(|_| [(space, membership)]);
            assert_eq!(check_of(labels.check_read(&ada, &note)), Some(check));
        }
    }

    #[test]
    fn a_write_compares_the_spaces_of_two_labels() {
        let mut labels = LabelDictionary::new();
        let mut in_space = |space| {
            labels
                .intern(Label {
                    confidentiality: vec![vec![Atom::Space([space; 32])]],
                    ..Label::default()
                })
                .unwrap()
        };
        let (a, b) = (in_space(1), in_space(2));
        let both = labels.join_ids(&a, &b).unwrap();
        let public = labels.public();
        for (value, field, expected) in [
            (&a, &a, None),
            (&public, &a, None),
            (&a, &both, None),
            (&a, &b, Some(Check::FieldReaders)),
            (&both, &a, Some(Check::FieldReaders)),
            (&a, &public, Some(Check::FieldReaders)),
        ] {
            assert_eq!(check_of(labels.check_write(value, field)), expected);
        }
    }

    #[test]
    fn a_policy_without_its_record_gives_a_fault_and_no_refusal() {
        let reference = PolicyRef {
            module: [1; 32],
            symbol: "readers".into(),
            digest: [2; 32],
            space: [3; 32],
        };
        let mut labels = LabelDictionary::new();
        let policy = Atom::ModulePolicy(Box::new(reference.clone()));
        let ballot = labels
            .intern(Label {
                confidentiality: vec![vec![policy]],
                ..Label::default()
            })
            .unwrap();
        let member = |space| {
            let principal = "ada".into();
            person(&[Atom::SpaceReader { space, principal }, user("ada")], &[])
        };
        let public = labels.public();
        let missing = Err(KernelFault::Exchange(ExchangeFailure::Unresolved));
        assert_eq!(labels.check_read(&member([3; 32]), &ballot), missing);
        assert_eq!(labels.check_write(&ballot, &public), missing);
        let note = labels
            .intern(Label {
                confidentiality: vec![vec![user("ada")]],
                ..Label::default()
            })
            .unwrap();
        let written = labels.check_write(&note, &ballot);
        assert_eq!(check_of(written), Some(Check::FieldReaders));

        labels.install_exchange(vec![ModulePolicy {
            reference,
            rules: vec![ExchangeRule::Reader],
        }]);
        assert_eq!(check_of(labels.check_read(&member([3; 32]), &ballot)), None);
        let stranger = labels.check_read(&member([4; 32]), &ballot);
        assert_eq!(check_of(stranger), Some(Check::Readers));
        let written = labels.check_write(&ballot, &public);
        assert_eq!(check_of(written), Some(Check::FieldReaders));
    }

    /// A policy releases a value to the members of a space. A limit admits the value
    /// if one of the persons whom it names is a member.
    #[test]
    fn a_policy_is_evaluated_for_the_persons_of_a_limit() {
        let reference = PolicyRef {
            module: [1; 32],
            symbol: "readers".into(),
            digest: [2; 32],
            space: [3; 32],
        };
        let member = |name: &str| {
            let (space, principal) = ([3; 32], name.into());
            vec![user(name), Atom::SpaceReader { space, principal }]
        };
        let mut labels = LabelDictionary::new();
        labels.install_exchange(vec![ModulePolicy {
            reference: reference.clone(),
            rules: vec![ExchangeRule::Reader],
        }]);
        let policy = Atom::ModulePolicy(Box::new(reference));
        let ballot = labels
            .intern(Label {
                confidentiality: vec![vec![policy]],
                ..Label::default()
            })
            .unwrap();
        for (limit, expected) in [
            (vec![], Some(Check::Readers)),
            (vec![vec![user("ada")]], Some(Check::Readers)),
            (vec![member("ada")], None),
            (vec![vec![user("ada")], member("ben")], None),
        ] {
            let position = MemoPosition::default();
            let facts = member("ada");
            let who = Clearance::new(&make_principal(0, &facts), &[], position, Some(&limit));
            assert_eq!(check_of(labels.check_read(&who, &ballot)), expected);
        }
        // The reader's own exchange succeeds, but evaluating the limit
        // exhausts the exchange budget. The kernel must report the fault.
        let many = (0..65)
            .map(|i| Atom::SpaceReader {
                space: [3; 32],
                principal: i.to_string(),
            })
            .collect();
        let who = Clearance::new(
            &make_principal(0, &member("ada")),
            &[],
            MemoPosition::default(),
            Some(&vec![many]),
        );
        assert_eq!(
            labels.check_read(&who, &ballot),
            Err(KernelFault::Exchange(ExchangeFailure::Exhausted))
        );
    }

    #[test]
    fn a_service_receives_what_the_person_who_asks_may_read() {
        let mut labels = LabelDictionary::new();
        let mut readers = |names: &[&str]| {
            let clause = names.iter().map(|name| user(name)).collect::<Vec<_>>();
            let confidentiality = [clause].into_iter().filter(|c| !c.is_empty());
            let label = Label {
                confidentiality: confidentiality.collect(),
                ..Label::default()
            };
            labels.intern(label).unwrap()
        };
        let (note, shared, public) = (readers(&["ada"]), readers(&["ada", "ben"]), readers(&[]));
        // Anybody can read it now, but a service that publishes it could
        // keep showing it after the deadline.
        let timed = labels
            .intern(Label {
                confidentiality: vec![vec![Atom::Expires(20)]],
                ..Label::default()
            })
            .unwrap();
        for (name, value, to, expected) in [
            ("ada", &timed, Recipient::Service, None),
            ("ada", &timed, Recipient::Everyone, Some(Check::Readers)),
            ("ada", &note, Recipient::Service, None),
            ("ben", &note, Recipient::Service, Some(Check::Readers)),
            ("ben", &shared, Recipient::Service, None),
            ("ada", &note, Recipient::Everyone, Some(Check::Readers)),
            ("ada", &public, Recipient::Everyone, None),
            ("ben", &public, Recipient::Service, None),
        ] {
            let sent = labels.may_send(&person(&[user(name)], &[]), value, to);
            assert_eq!(check_of(sent), expected, "{name}, {to:?}");
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_delivered_value_can_go_to_a_service_but_keeps_its_readers_and_expiration() {
        for restriction in [user("ada"), Atom::Expires(20)] {
            let note = Label {
                confidentiality: vec![vec![restriction]],
                ..Label::default()
            };
            assert!(Recipient::Service.may_send(&note));
            assert!(!Recipient::Everyone.may_send(&note));
        }
        assert!(Recipient::Everyone.may_send(&Label::default()));
    }

    #[test]
    fn a_rule_of_the_label_decides_for_the_person_and_for_everyone() {
        let reference = PolicyRef {
            module: [1; 32],
            symbol: "published".into(),
            digest: [2; 32],
            space: [3; 32],
        };
        let mut labels = LabelDictionary::new();
        let policy = Atom::ModulePolicy(Box::new(reference.clone()));
        let post = labels
            .intern(Label {
                confidentiality: vec![vec![policy]],
                ..Label::default()
            })
            .unwrap();
        let member = Atom::SpaceReader {
            space: [3; 32],
            principal: "ada".into(),
        };
        let ada = person(&[member, user("ada")], &[]);
        let missing = Err(KernelFault::Exchange(ExchangeFailure::Unresolved));
        assert_eq!(labels.may_send(&ada, &post, Recipient::Service), missing);
        labels.install_exchange(vec![ModulePolicy {
            reference,
            rules: vec![ExchangeRule::Reader],
        }]);
        let private = labels.may_send(&ada, &post, Recipient::Service);
        assert_eq!(check_of(private), None);
        let shown = labels.may_send(&ada, &post, Recipient::Everyone);
        assert_eq!(check_of(shown), Some(Check::Readers));
    }

    #[test]
    fn a_refused_write_keeps_both_deadlines() {
        let mut labels = LabelDictionary::new();
        let mut until = |time| {
            let confidentiality = vec![vec![Atom::Expires(time)]];
            let label = Label {
                confidentiality,
                ..Label::default()
            };
            labels.intern(label).unwrap()
        };
        let (value, field) = (until(20), until(30));
        assert_eq!(value.class_id(), field.class_id());
        let Access::Refused(denied) = labels.check_write(&value, &field).unwrap() else {
            panic!("a value that ends earlier was stored in a field that ends later");
        };
        assert_eq!((denied.value(), denied.field()), (&value, Some(&field)));
        assert_ne!(denied.value(), denied.field().unwrap());
    }
}
