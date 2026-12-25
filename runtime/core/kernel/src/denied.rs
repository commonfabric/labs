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
}

/// A fault says that the kernel could not decide, for example because the record
/// of a policy in the label is not installed. It is not a refusal.
pub type Checked = Result<Access, KernelFault>;

impl LabelDictionary {
    /// Decides whether this person may read the value. A clearance can also
    /// require evidence. The refusal says that evidence is missing only if the
    /// person could read the value without the requirement.
    pub fn check_read(&mut self, who: &Clearance, value: &TimedLabel) -> Checked {
        if self.can_access_id(who, value)? {
            return Ok(Access::Allowed);
        }
        for facts in who.facts() {
            self.check_exchange(value, facts)?;
        }
        let readable = who.requires_evidence() && self.can_access_id(&who.requiring(&[]), value)?;
        let check = if readable {
            Check::Integrity
        } else {
            Check::Readers
        };
        Ok(refused(check, value, None))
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
    use super::*;
    use crate::{
        Atom, ExchangeFailure, ExchangeRule, IntegrityAtom, IntegrityPattern, Label, MemoPosition,
        ModulePolicy, PolicyRef, make_principal,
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
        match access.unwrap() {
            Access::Allowed => None,
            Access::Refused(denied) => Some(denied.check()),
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
