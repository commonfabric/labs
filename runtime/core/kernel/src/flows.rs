//! Classification of declared writes over the pinned confidentiality decision.

use std::borrow::Borrow;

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

/// A validated plan's label expressions. IDs are local to its policies section.
pub enum LabelExpr<'a> {
    Declared(u32),
    Param(u32),
    Field(u32, u32),
    Existence(u32),
    Context(u32),
    Join(&'a [LabelExpr<'a>]),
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

/// Answers each CORE-99 pair without space, store, clock, or principal input.
/// A static answer is a diagnostic and leaves commit-time authorization intact.
pub fn check_flows(
    policies: &[DeclaredPolicy<'_>],
    pairs: &[(&LabelExpr<'_>, &LabelExpr<'_>)],
) -> Result<Vec<FlowVerdict>, UnknownPolicy> {
    pairs
        .iter()
        .map(|(source, destination)| {
            let source = resolve(policies, source)?;
            let destination = resolve(policies, destination)?;
            Ok(verdict(source.as_deref(), destination.as_deref()))
        })
        .collect()
}

/// Judges one write whose source and destination join these labels. `None`
/// marks a side that has no static label.
fn verdict(source: Option<&[&Label]>, destination: Option<&[&Label]>) -> FlowVerdict {
    match (source, destination) {
        (Some(source), Some(destination)) => {
            if can_write(&join(source), &join(destination)) {
                FlowVerdict::Allowed
            } else {
                FlowVerdict::Refused
            }
        }
        _ => FlowVerdict::NotStatic,
    }
}

/// Collects the static labels that an expression joins.
fn resolve<'a>(
    policies: &[DeclaredPolicy<'a>],
    expression: &LabelExpr<'_>,
) -> Result<Option<Vec<&'a Label>>, UnknownPolicy> {
    let mut pending = vec![expression];
    let mut labels = Vec::new();
    let mut dynamic = false;
    while let Some(expr) = pending.pop() {
        match expr {
            LabelExpr::Declared(id) => {
                let policy = policies.get(*id as usize).ok_or(UnknownPolicy(*id))?;
                match declared(*policy) {
                    Some(label) if !dynamic => labels.push(label),
                    None => dynamic = true,
                    Some(_) => {}
                }
            }
            LabelExpr::Join(terms) => pending.extend(terms.iter().rev()),
            LabelExpr::Field(..)
            | LabelExpr::Param(_)
            | LabelExpr::Existence(_)
            | LabelExpr::Context(_)
            | LabelExpr::Dynamic => dynamic = true,
        }
    }
    Ok((!dynamic).then_some(labels))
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

fn join<T: Borrow<Label>>(labels: &[T]) -> Label {
    if labels.len() < 2 {
        return match labels.first() {
            Some(label) => label.borrow().clone(),
            None => Label::default(),
        };
    }
    let (left, right) = labels.split_at(labels.len() / 2);
    join_labels(&join(left), &join(right))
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
        let site = LabelExpr::Join(&[LabelExpr::Declared(0), LabelExpr::Declared(1)]);
        let input = LabelExpr::Join(&[LabelExpr::Declared(0), LabelExpr::Existence(7)]);
        assert_eq!(
            check_flows(
                &policies,
                &[
                    (&site, &LabelExpr::Declared(0)),
                    (&site, &LabelExpr::Declared(1)),
                    (&input, &LabelExpr::Declared(1)),
                    (&site, &LabelExpr::Declared(2)),
                    (&site, &LabelExpr::Declared(3)),
                    (&LabelExpr::Declared(3), &site),
                    (&LabelExpr::Param(0), &site),
                    (&LabelExpr::Context(0), &site),
                    (&LabelExpr::Field(1, 0), &site),
                ]
            ),
            Ok(vec![
                FlowVerdict::Refused,
                FlowVerdict::Allowed,
                FlowVerdict::NotStatic,
                FlowVerdict::NotStatic,
                FlowVerdict::NotStatic,
                FlowVerdict::NotStatic,
                FlowVerdict::NotStatic,
                FlowVerdict::NotStatic,
                FlowVerdict::NotStatic,
            ])
        );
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
        let public = LabelExpr::Declared(0);
        for id in [1, 2] {
            let certified = LabelExpr::Declared(id);
            let joined = LabelExpr::Join(&[LabelExpr::Declared(0), LabelExpr::Declared(id)]);
            assert_eq!(
                check_flows(
                    &policies,
                    &[
                        (&certified, &public),
                        (&public, &certified),
                        (&joined, &public)
                    ]
                ),
                Ok(vec![
                    FlowVerdict::NotStatic,
                    FlowVerdict::NotStatic,
                    FlowVerdict::NotStatic,
                ])
            );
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
        let a = LabelExpr::Declared(0);
        let b = LabelExpr::Declared(1);
        assert_eq!(
            check_flows(&first, &[(&a, &b), (&b, &a)]),
            check_flows(&second, &[(&b, &a), (&a, &b)]),
        );
    }

    #[test]
    fn invalid_policy_reference_faults_even_when_another_term_is_dynamic() {
        assert_eq!(
            check_flows(
                &[],
                &[(
                    &LabelExpr::Join(&[LabelExpr::Dynamic, LabelExpr::Declared(9)]),
                    &LabelExpr::Dynamic
                )]
            ),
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
