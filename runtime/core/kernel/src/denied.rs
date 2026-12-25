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

/// The answer of a check.
#[derive(Debug, Eq, PartialEq)]
#[must_use]
pub enum Access {
    Allowed,
    Refused(Denied),

    /// The answer depends on whether this person may read the space, which the
    /// clearance does not know. Nobody reads the value until that is known.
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
        self.check_exchange(value, who.facts())?;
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

    /// For a value that this person cannot read by what is known: a space that
    /// they would have to be a reader of. `None` if no answer would help.
    fn missing_answer(
        &mut self,
        who: &Clearance,
        value: &TimedLabel,
    ) -> Result<Option<[u8; 32]>, KernelFault> {
        let mut asked = self.resolve(value)?.spaces();
        asked.retain(|space| who.membership(space).is_none());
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
        Clearance::new(&make_principal(0, facts), required, MemoPosition::default())
    }

    fn check_of(access: Checked) -> Option<Check> {
        match access.unwrap() {
            Access::Allowed => None,
            Access::Refused(denied) => Some(denied.check()),
            Access::Unknown(space) => panic!("no answer about {space:?}"),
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
            assert_eq!(read(&ada().with_spaces([(a, Reader)]), value), None);
            assert_eq!(
                read(&ada().with_spaces([(a, NotReader)]), value),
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
            let who = ada().with_spaces(known.clone());
            assert_eq!(read(&who, &both), of_both, "{known:?}");
            assert_eq!(read(&who, &either), of_either, "{known:?}");
        }

        // A later answer replaces the one before, also where a decision is kept.
        let left = ada()
            .with_spaces([(a, Reader)])
            .with_spaces([(a, NotReader)]);
        assert_eq!(read(&left, &one), Some(None));
        assert_eq!(left.membership(&a), Some(NotReader));
        assert_eq!(left.membership(&b), None);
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
            let ada = ada.clone().with_spaces([(space, membership)]);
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
