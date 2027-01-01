//! Classification of declared writes over the pinned confidentiality decision.

use crate::factored::needs_time;
use crate::{FactoredLabel, Label, can_write, join_labels};

/// The static subset of a policies section. Policies with requirements
/// that need context, including write-side integrity floors, use Runtime.
#[derive(Clone, Copy)]
pub enum DeclaredPolicy<'a> {
    ConfidentialityOnly(&'a Label),
    Runtime,
    /// An internable declaration. Exchange units and time-dependent terms
    /// leave the decision to commit, as PLAN-78 requires.
    FactoredConfidentialityOnly(&'a FactoredLabel),
}

/// One part of a joined label.
#[derive(Clone, Copy)]
pub enum LabelTerm {
    /// The declared policy at this place in the policies section.
    Declared(u32),
    /// A part that only a run knows, such as a parameter or a stored field.
    Dynamic,
}

#[derive(Debug, Eq, PartialEq)]
pub enum FlowVerdict {
    Allowed,
    Refused,
    NotStatic,
}

#[derive(Debug, Eq, PartialEq)]
pub struct UnknownPolicy(pub u32);

/// Judges one write without space, store, clock, or principal input (CORE-99).
/// Each side is the join of its terms. A static answer is a diagnostic and
/// leaves commit-time authorization intact.
pub fn check_flow(
    policies: &[DeclaredPolicy<'_>],
    source: &[LabelTerm],
    destination: &[LabelTerm],
) -> Result<FlowVerdict, UnknownPolicy> {
    let source = resolve(policies, source)?;
    let destination = resolve(policies, destination)?;
    Ok(match (source, destination) {
        (Some(source), Some(destination)) => {
            if can_write(&source, &destination) {
                FlowVerdict::Allowed
            } else {
                FlowVerdict::Refused
            }
        }
        _ => FlowVerdict::NotStatic,
    })
}

/// Joins the labels of `terms`, or gives `None` if one of them has no static
/// label.
fn resolve(
    policies: &[DeclaredPolicy<'_>],
    terms: &[LabelTerm],
) -> Result<Option<Label>, UnknownPolicy> {
    if terms.len() < 2 {
        return match terms.first() {
            None => Ok(Some(Label::default())),
            Some(LabelTerm::Dynamic) => Ok(None),
            Some(LabelTerm::Declared(id)) => match policies.get(*id as usize) {
                Some(policy) => Ok(declared(*policy).cloned()),
                None => Err(UnknownPolicy(*id)),
            },
        };
    }
    let (left, right) = terms.split_at(terms.len() / 2);
    let left = resolve(policies, left)?;
    let right = resolve(policies, right)?;
    Ok(match (left, right) {
        (Some(left), Some(right)) => Some(join_labels(&left, &right)),
        _ => None,
    })
}

/// The label that a policy states on its own. Time, evidence and context
/// leave the decision to commit.
fn declared<'a>(policy: DeclaredPolicy<'a>) -> Option<&'a Label> {
    let label = match policy {
        DeclaredPolicy::ConfidentialityOnly(label) => {
            (!needs_time(&label.confidentiality)).then_some(label)
        }
        DeclaredPolicy::FactoredConfidentialityOnly(label) => label.static_label(),
        DeclaredPolicy::Runtime => None,
    };
    label.filter(|label| label.integrity.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Atom, IntegrityAtom};

    #[test]
    fn policy_checks_classify_declared_branch_and_call_dependent_writes() {
        let public = Label::default();
        let private = Label {
            confidentiality: vec![vec![Atom::User("ada".into())]],
            integrity: vec![],
        };
        let expires = Label {
            confidentiality: vec![vec![Atom::Expires(30)]],
            integrity: vec![],
        };
        let policies = [
            DeclaredPolicy::ConfidentialityOnly(&public),
            DeclaredPolicy::ConfidentialityOnly(&private),
            DeclaredPolicy::ConfidentialityOnly(&expires),
            DeclaredPolicy::Runtime,
        ];
        let [known, secret, timed, runtime] = [0, 1, 2, 3].map(LabelTerm::Declared);
        let site = [known, secret];
        let input = [known, LabelTerm::Dynamic];
        for (source, destination, expected) in [
            (&site[..], &[known][..], FlowVerdict::Refused),
            (&site, &[secret], FlowVerdict::Allowed),
            (&input, &[secret], FlowVerdict::NotStatic),
            (&site, &[timed], FlowVerdict::NotStatic),
            (&site, &[runtime], FlowVerdict::NotStatic),
            (&[runtime], &site, FlowVerdict::NotStatic),
            (&[LabelTerm::Dynamic], &site, FlowVerdict::NotStatic),
        ] {
            assert_eq!(check_flow(&policies, source, destination), Ok(expected));
        }
    }

    #[test]
    fn defers_integrity_bearing_policies_to_runtime() {
        let certified = Label {
            integrity: vec![IntegrityAtom::PolicyCertified {
                policy_id: "safety".into(),
                enforcer: None,
            }],
            ..Label::default()
        };
        let factored = FactoredLabel::try_from(certified.clone()).unwrap();
        let public = Label::default();
        let policies = [
            DeclaredPolicy::ConfidentialityOnly(&public),
            DeclaredPolicy::ConfidentialityOnly(&certified),
            DeclaredPolicy::FactoredConfidentialityOnly(&factored),
        ];
        let public = LabelTerm::Declared(0);
        for certified in [1, 2].map(LabelTerm::Declared) {
            for (source, destination) in [
                (&[certified][..], &[public]),
                (&[public], &[certified]),
                (&[public, certified], &[public]),
            ] {
                assert_eq!(
                    check_flow(&policies, source, destination),
                    Ok(FlowVerdict::NotStatic)
                );
            }
        }
    }

    #[test]
    fn renumbering_policy_ids_preserves_writer_fit() {
        let public = Label::default();
        let private = Label {
            confidentiality: vec![vec![Atom::User("ada".into())]],
            integrity: vec![],
        };
        let first = [
            DeclaredPolicy::ConfidentialityOnly(&public),
            DeclaredPolicy::ConfidentialityOnly(&private),
        ];
        let second = [first[1], first[0]];
        let (a, b) = (&[LabelTerm::Declared(0)], &[LabelTerm::Declared(1)]);
        assert_eq!(check_flow(&first, a, b), Ok(FlowVerdict::Allowed));
        assert_eq!(check_flow(&second, b, a), Ok(FlowVerdict::Allowed));
        assert_eq!(check_flow(&first, b, a), Ok(FlowVerdict::Refused));
        assert_eq!(check_flow(&second, a, b), Ok(FlowVerdict::Refused));
    }

    #[test]
    fn invalid_policy_reference_faults_even_when_another_term_is_dynamic() {
        let terms = [LabelTerm::Dynamic, LabelTerm::Declared(9)];
        assert_eq!(
            check_flow(&[], &terms, &[LabelTerm::Dynamic]),
            Err(UnknownPolicy(9))
        );
    }
}

#[cfg(test)]
mod vectors {
    use serde::Deserialize;

    use crate::{Confidentiality, Label, LabelDictionary, can_write};

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Case {
        name: String,
        source: Confidentiality,
        destination: Confidentiality,
        writer_fits: bool,
    }

    #[test]
    fn pinned_writer_fit_matches_the_shared_runner_vectors() {
        let cases: Vec<Case> =
            serde_json::from_str(include_str!("../test-vectors/writer-fit.json")).unwrap();
        let mut dictionary = LabelDictionary::new();
        for case in cases {
            let source = Label {
                confidentiality: case.source,
                integrity: Vec::new(),
            };
            let destination = Label {
                confidentiality: case.destination,
                integrity: Vec::new(),
            };
            assert_eq!(
                can_write(&source, &destination),
                case.writer_fits,
                "{}",
                case.name
            );
            let source = dictionary.intern(source).unwrap();
            let destination = dictionary.intern(destination).unwrap();
            assert_eq!(
                dictionary.can_write_ids(&source, &destination),
                Ok(case.writer_fits),
                "{}",
                case.name
            );
        }
    }
}
