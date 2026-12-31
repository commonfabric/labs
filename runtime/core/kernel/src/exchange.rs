//! Module identities, verified operation chains and the closed exchange grammar.

/// A policy is selected by its entire defining identity and the owning space.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(
    any(feature = "serde", test, not(target_arch = "wasm32")),
    derive(serde::Serialize, serde::Deserialize),
    serde(deny_unknown_fields)
)]
pub struct PolicyRef {
    pub module: [u8; 32],
    pub symbol: String,
    pub digest: [u8; 32],
    pub space: [u8; 32],
}

/// Each step identifies the code and the exported operation within it.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(
    any(feature = "serde", test, not(target_arch = "wasm32")),
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "snake_case", deny_unknown_fields)
)]
pub enum Operation {
    Verified {
        code_hash: [u8; 32],
        operation: String,
    },
    CustodySeal,
}

/// A value-bound claim, outermost operation first.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(
    any(feature = "serde", test, not(target_arch = "wasm32")),
    derive(serde::Serialize, serde::Deserialize),
    serde(deny_unknown_fields)
)]
pub struct TransformedBy {
    pub(crate) chain: Vec<Operation>,
}

impl TransformedBy {
    pub fn operations(&self) -> &[Operation] {
        &self.chain
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ExchangeRule {
    Reader,
    Transform {
        required: Vec<Operation>,
        to_seal: bool,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ModulePolicy {
    pub reference: PolicyRef,
    pub rules: Vec<ExchangeRule>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExchangeFailure {
    Unresolved,
    Exhausted,
}

pub const DEFAULT_EXCHANGE_FUEL: usize = 64;
pub const INPUT_WITNESS_MAX_DEPTH: usize = 3;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Atom, Label, LabelDictionary,
        decisions::exchange::{derive_transformed_label, evaluate_exchange_rules},
        join_labels,
    };

    fn reference() -> PolicyRef {
        PolicyRef {
            module: [1; 32],
            symbol: "ballotRules".into(),
            digest: [2; 32],
            space: [3; 32],
        }
    }

    fn secret() -> Label {
        Label {
            confidentiality: vec![vec![Atom::ModulePolicy(Box::new(reference()))]],
            ..Label::default()
        }
    }

    fn operation(name: &str) -> Operation {
        Operation::Verified {
            code_hash: [1; 32],
            operation: name.into(),
        }
    }

    fn ballot() -> ModulePolicy {
        ModulePolicy {
            reference: reference(),
            rules: vec![ExchangeRule::Transform {
                required: ["tally", "commit", "submit"].map(operation).to_vec(),
                to_seal: false,
            }],
        }
    }

    #[test]
    fn reader_requires_the_exact_home_and_never_discharges_a_sibling() {
        let mut original = secret();
        original
            .confidentiality
            .push(vec![Atom::User("other".into())]);
        let mut record = ballot();
        record.rules = vec![ExchangeRule::Reader];
        let fact = Atom::SpaceReader {
            space: [3; 32],
            principal: "ada".into(),
        };
        let evaluate = |facts: &[Atom], records: &[ModulePolicy], fuel| {
            evaluate_exchange_rules(&original, facts, records, fuel)
        };
        let records = [record.clone()];
        assert_eq!(evaluate(&[], &records, 0), Ok(original.clone()));
        let other = Atom::SpaceReader {
            space: [4; 32],
            principal: "ada".into(),
        };
        assert_eq!(evaluate(&[other], &records, 1), Ok(original.clone()));
        let facts = [fact.clone(), fact];
        let released = evaluate(&facts, &records, 1).unwrap();
        assert_eq!(released.confidentiality[1], original.confidentiality[1]);
        assert!(released.confidentiality[0].contains(&Atom::User("ada".into())));
        assert_eq!(
            evaluate(&facts, &records, 0),
            Err(ExchangeFailure::Exhausted)
        );
        assert_eq!(evaluate(&facts, &[], 64), Err(ExchangeFailure::Unresolved));
        record.reference.module[0] ^= 1;
        assert_eq!(
            evaluate(&facts, &[record], 64),
            Err(ExchangeFailure::Unresolved)
        );
        let many = (0..65)
            .map(|i| Atom::SpaceReader {
                space: [3; 32],
                principal: i.to_string(),
            })
            .collect::<Vec<_>>();
        assert_eq!(
            evaluate(&many, &records, usize::MAX),
            Err(ExchangeFailure::Exhausted)
        );
        assert_eq!(original.confidentiality[0].len(), 1);
    }

    #[test]
    fn seal_release_converges_without_granting_a_reader() {
        let operation = operation("project");
        let record = ModulePolicy {
            reference: reference(),
            rules: vec![ExchangeRule::Transform {
                required: vec![operation.clone(), Operation::CustodySeal],
                to_seal: true,
            }],
        };
        let records = [record];
        let project = |input| derive_transformed_label(&[input], &operation);
        let raw = project(secret());
        assert_eq!(evaluate_exchange_rules(&raw, &[], &records, 0), Ok(raw));
        let sealed = derive_transformed_label(&[secret()], &Operation::CustodySeal);
        let released = evaluate_exchange_rules(&project(sealed), &[], &records, 1).unwrap();
        assert_eq!(released.confidentiality[0].len(), 2);
        assert!(released.confidentiality[0].contains(&Atom::CustodySeal));
        assert_eq!(
            evaluate_exchange_rules(&released, &[], &records, 0),
            Ok(released)
        );
    }

    #[test]
    fn only_the_common_ordered_chain_releases_a_tally() {
        let submitted = derive_transformed_label(&[secret()], &operation("submit"));
        let commit = |inputs: &[Label]| derive_transformed_label(inputs, &operation("commit"));
        let committed = commit(&[submitted.clone(), Label::default()]);
        let allowed = |inputs: &[Label]| {
            let tally = derive_transformed_label(inputs, &operation("tally"));
            evaluate_exchange_rules(&tally, &[], &[ballot()], 1)
                .unwrap()
                .confidentiality
                .is_empty()
        };
        assert!(allowed(std::slice::from_ref(&committed)));
        assert!(!allowed(&[commit(&[submitted.clone(), secret()])]));
        assert!(!allowed(&[derive_transformed_label(
            std::slice::from_ref(&committed),
            &operation("relay")
        )]));
        assert!(!allowed(&[join_labels(&committed, &submitted)]));
        assert!(!allowed(&[derive_transformed_label(
            &[submitted],
            &operation("forge")
        )]));
        assert!(!allowed(&[derive_transformed_label(
            &[commit(&[secret()])],
            &operation("submit")
        )]));
        let foreign = Operation::Verified {
            code_hash: [2; 32],
            operation: "commit".into(),
        };
        assert!(!allowed(&[derive_transformed_label(
            std::slice::from_ref(&committed),
            &foreign
        )]));
        // Exhaust every ordering of four genuine or planted confidential inputs.
        for mask in 0..16 {
            let mut inputs = (0..4)
                .map(|i| {
                    if mask & (1 << i) == 0 {
                        committed.clone()
                    } else {
                        secret()
                    }
                })
                .collect::<Vec<_>>();
            assert_eq!(allowed(&inputs), mask == 0);
            let first = derive_transformed_label(&inputs, &operation("tally"));
            inputs.reverse();
            assert_eq!(
                first,
                derive_transformed_label(&inputs, &operation("tally"))
            );
        }
    }

    #[test]
    fn repeated_steps_stop_retaining_deeper_witnesses_and_joins_stay_factored() {
        let mut value = secret();
        for _ in 0..100 {
            value = derive_transformed_label(&[value], &operation("repeat"));
            assert!(value.integrity.len() <= INPUT_WITNESS_MAX_DEPTH + 1);
        }
        let mut labels = LabelDictionary::new();
        let mut joined = labels.public();
        for _ in 0..100 {
            let id = labels.intern(value.clone()).unwrap();
            joined = labels.join_ids(&joined, &id).unwrap();
        }
        let resolved = labels.resolve(&joined).unwrap();
        assert!(resolved.integrity().is_empty());
        assert_eq!(resolved.confidentiality().len(), 1);
    }
}

#[cfg(test)]
mod alternatives {
    use super::*;
    use crate::{Atom, Clearance, Label, LabelDictionary, MemoPosition, make_principal};

    #[test]
    fn dropping_a_policy_preserves_the_larger_home_clauses_remaining_alternative() {
        let reference = PolicyRef {
            module: [1; 32],
            symbol: "rules".into(),
            digest: [2; 32],
            space: [3; 32],
        };
        let policy = Atom::ModulePolicy(Box::new(reference.clone()));
        let user = Atom::User("ada".into());
        let operation = Operation::Verified {
            code_hash: [1; 32],
            operation: "count".into(),
        };
        let mut labels = LabelDictionary::new();
        labels.install_exchange(vec![ModulePolicy {
            reference,
            rules: vec![ExchangeRule::Transform {
                required: vec![operation.clone()],
                to_seal: false,
            }],
        }]);
        let source = labels
            .intern(Label {
                confidentiality: vec![vec![policy.clone()], vec![policy, user.clone()]],
                ..Default::default()
            })
            .unwrap();
        let result = labels
            .transformed(&source, std::slice::from_ref(&source), &operation)
            .unwrap();
        for (facts, expected) in [(vec![], false), (vec![user], true)] {
            let viewer = Clearance::new(
                &make_principal(0, &facts),
                &[],
                MemoPosition::default(),
                None,
            );
            assert_eq!(labels.can_access_id(&viewer, &result), Ok(expected));
        }
    }
}
