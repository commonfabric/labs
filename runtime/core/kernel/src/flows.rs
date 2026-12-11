//! Classification of declared writes over the pinned confidentiality decision.

use crate::{Atom, Label, can_write, join_labels};

/// The static subset of a policies section. Policies with requirements
/// that need context, including write-side integrity floors, use Runtime.
#[derive(Clone, Copy)]
pub enum DeclaredPolicy<'a> {
    ConfidentialityOnly(&'a Label),
    Runtime,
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
        })
        .collect()
}

fn resolve(
    policies: &[DeclaredPolicy<'_>],
    expression: &LabelExpr<'_>,
) -> Result<Option<Label>, UnknownPolicy> {
    let mut pending = vec![expression];
    let mut labels = Vec::new();
    let mut dynamic = false;
    while let Some(expr) = pending.pop() {
        match expr {
            LabelExpr::Declared(id) => {
                let policy = policies.get(*id as usize).ok_or(UnknownPolicy(*id))?;
                match policy {
                    DeclaredPolicy::ConfidentialityOnly(label) => {
                        // PLAN-78 sends time-dependent flows to execution.
                        if label
                            .confidentiality
                            .iter()
                            .flatten()
                            .any(|atom| matches!(atom, Atom::Expires(_) | Atom::Ttl(_)))
                        {
                            dynamic = true;
                        }
                        if !dynamic {
                            labels.push(*label);
                        }
                    }
                    DeclaredPolicy::Runtime => dynamic = true,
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
    Ok((!dynamic).then(|| join(&labels)))
}

fn join(labels: &[&Label]) -> Label {
    match labels {
        [] => Label::default(),
        [label] => (*label).clone(),
        many => {
            let (left, right) = many.split_at(many.len() / 2);
            join_labels(&join(left), &join(right))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    use crate::{Confidentiality, Label, can_write};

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
        }
    }
}
