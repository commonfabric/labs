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
    use crate::{
        Atom, Clearance, ExchangeUnit, FactoredLabel, IntegrityAtom, Label, LabelDictionary,
        MemoPosition, TimedLabel,
        decisions::exchange::{derive_transformed_label, evaluate_exchange_rules},
        make_principal,
    };

    const SPACE: [u8; 32] = [3; 32];

    fn count() -> Operation {
        Operation::Verified {
            code_hash: [1; 32],
            operation: "count".into(),
        }
    }

    fn release() -> ExchangeRule {
        ExchangeRule::Transform {
            required: vec![count()],
            to_seal: false,
        }
    }

    fn seal() -> ExchangeRule {
        ExchangeRule::Transform {
            required: vec![count()],
            to_seal: true,
        }
    }

    fn policy(symbol: &str, rules: Vec<ExchangeRule>) -> (Atom, ModulePolicy) {
        let reference = PolicyRef {
            module: [1; 32],
            symbol: symbol.into(),
            digest: [2; 32],
            space: SPACE,
        };
        (
            Atom::ModulePolicy(Box::new(reference.clone())),
            ModulePolicy { reference, rules },
        )
    }

    fn user(name: &str) -> Atom {
        Atom::User(name.into())
    }

    fn clauses(labels: &LabelDictionary, label: &TimedLabel) -> Vec<Vec<Atom>> {
        labels.resolve(label).unwrap().confidentiality().to_vec()
    }

    /// A counted value, so every release rule above has its witness.
    fn counted(confidentiality: Vec<Vec<Atom>>) -> Label {
        derive_transformed_label(
            &[Label {
                confidentiality,
                ..Default::default()
            }],
            &count(),
        )
    }

    #[test]
    fn a_release_never_takes_access_from_a_reader() {
        let reader = [
            user("bob"),
            Atom::SpaceReader {
                space: SPACE,
                principal: "bob".into(),
            },
        ];
        let [viewer, stranger] = [&reader[..], &[user("cy")]].map(|facts| {
            Clearance::new(
                &make_principal(0, facts),
                &[],
                MemoPosition::default(),
                None,
            )
        });
        for rules in [
            vec![ExchangeRule::Reader, release()],
            vec![release(), ExchangeRule::Reader],
        ] {
            let (atom, record) = policy("rules", rules);
            let mut labels = LabelDictionary::new();
            labels.install_exchange(vec![record]);
            // Ana or a reader of the space may read. The other clause is the policy alone.
            let mut shared = vec![user("ana"), atom.clone()];
            shared.sort();
            let [mixed, both] =
                [vec![shared.clone()], vec![shared.clone(), vec![atom]]].map(|confidentiality| {
                    labels
                        .intern(Label {
                            confidentiality,
                            ..Default::default()
                        })
                        .unwrap()
                });
            for value in [mixed, both] {
                assert_eq!(labels.can_access_id(&viewer, &value), Ok(true));
                let inputs = std::slice::from_ref(&value);
                // A handler stores the evidence. A pure call also applies its releases.
                let stored = labels.stamp(&value, inputs, &count()).unwrap();
                assert_eq!(labels.can_access_id(&viewer, &stored), Ok(true));
                assert_eq!(
                    clauses(&labels, &stored),
                    clauses(&labels, &value),
                    "evidence alone releases nothing"
                );
                let computed = labels.transformed(&value, inputs, &count()).unwrap();
                assert_eq!(labels.can_access_id(&viewer, &computed), Ok(true));
                assert_eq!(clauses(&labels, &computed), [shared.clone()]);
                assert_eq!(labels.can_access_id(&stranger, &computed), Ok(false));
            }
        }
    }

    #[test]
    fn a_clause_goes_only_when_every_alternative_is_released() {
        let (p, first) = policy("first", vec![release()]);
        let (q, second) = policy("second", vec![release()]);
        let (r, silent) = policy("silent", vec![ExchangeRule::Reader]);
        let records = [first, second, silent];
        let evaluate = |clause: &[Atom], fuel| {
            evaluate_exchange_rules(&counted(vec![clause.to_vec()]), &[], &records, fuel)
        };
        for clause in [vec![p.clone()], vec![p.clone(), q.clone()]] {
            assert!(evaluate(&clause, 1).unwrap().confidentiality.is_empty());
            assert_eq!(evaluate(&clause, 0), Err(ExchangeFailure::Exhausted));
        }
        for clause in [
            vec![user("ada"), p.clone()],
            vec![p.clone(), r],
            vec![p.clone(), Atom::CustodySeal],
            vec![],
        ] {
            let mut kept = counted(vec![clause.clone()]);
            kept.confidentiality[0].sort();
            assert_eq!(evaluate(&clause, 0), Ok(kept));
        }
        let mixed = vec![user("ada"), p.clone()];
        assert_eq!(
            evaluate_exchange_rules(&counted(vec![mixed.clone(), vec![p]]), &[], &records, 1),
            Ok(counted(vec![mixed]))
        );
    }

    #[test]
    fn a_release_is_decided_before_other_rules_add_alternatives() {
        let reader = Atom::SpaceReader {
            space: SPACE,
            principal: "bob".into(),
        };
        for rules in [
            vec![ExchangeRule::Reader, seal(), release()],
            vec![release(), seal(), ExchangeRule::Reader],
        ] {
            let (atom, record) = policy("rules", rules);
            let released = evaluate_exchange_rules(
                &counted(vec![vec![atom]]),
                std::slice::from_ref(&reader),
                &[record],
                1,
            );
            assert!(released.unwrap().confidentiality.is_empty());
        }
    }

    #[test]
    fn a_rule_that_requires_an_operation_of_another_module_releases_nothing() {
        let foreign = Operation::Verified {
            code_hash: [9; 32],
            operation: "count".into(),
        };
        let (atom, record) = policy(
            "rules",
            vec![ExchangeRule::Transform {
                required: vec![foreign.clone()],
                to_seal: false,
            }],
        );
        let secret = Label {
            confidentiality: vec![vec![atom]],
            ..Default::default()
        };
        // The value carries the evidence that the rule asks for.
        let value = derive_transformed_label(&[secret], &foreign);
        assert_eq!(
            evaluate_exchange_rules(&value, &[], &[record], 1),
            Ok(value)
        );
    }

    #[test]
    fn a_claim_about_an_author_is_no_evidence_of_a_transformation() {
        let (atom, record) = policy("rules", vec![release()]);
        let value = Label {
            confidentiality: vec![vec![atom]],
            integrity: vec![IntegrityAtom::AuthoredBy {
                sender: "ana".into(),
                message_id: None,
            }],
        };
        assert_eq!(
            evaluate_exchange_rules(&value, &[], &[record], 1),
            Ok(value)
        );
    }

    #[test]
    fn a_policy_resolves_only_to_a_single_record_with_rules() {
        let (atom, record) = policy("rules", vec![release()]);
        let (_, empty) = policy("rules", vec![]);
        let value = counted(vec![vec![atom]]);
        let evaluate = |records: &[ModulePolicy]| evaluate_exchange_rules(&value, &[], records, 1);
        assert!(
            evaluate(std::slice::from_ref(&record))
                .unwrap()
                .confidentiality
                .is_empty()
        );
        for records in [vec![empty], vec![record.clone(), record]] {
            assert_eq!(evaluate(&records), Err(ExchangeFailure::Unresolved));
        }
    }

    #[test]
    fn a_computation_without_a_restricted_input_starts_a_new_record() {
        for inputs in [vec![], vec![Label::default()], vec![counted(vec![])]] {
            let computed = derive_transformed_label(&inputs, &count());
            assert!(computed.confidentiality.is_empty());
            assert_eq!(
                computed.integrity,
                [IntegrityAtom::TransformedBy(TransformedBy {
                    chain: vec![count()]
                })]
            );
        }
    }

    /// An input that only an exchange unit restricts has no plain clause. If it did not
    /// count as restricted, the record of the other input would cover it.
    #[test]
    fn an_input_under_an_exchange_unit_needs_the_same_record_as_the_others() {
        let (atom, _) = policy("rules", vec![release()]);
        let mut labels = LabelDictionary::new();
        let secret = labels.intern(counted(vec![vec![atom]])).unwrap();
        let unit = ExchangeUnit::new(vec![vec![user("bob")]], vec![vec![]], vec![]).unwrap();
        let [with_record, without] = [counted(vec![]), Label::default()].map(|plain| {
            labels
                .intern(FactoredLabel::new(plain, vec![unit.clone()]).unwrap())
                .unwrap()
        });
        let place = labels.public();
        for (input, continued) in [(with_record, true), (without, false)] {
            // No record of the policy is installed, so the computed value keeps its label.
            let computed = labels
                .transformed(&place, &[secret.clone(), input], &count())
                .unwrap();
            let computed = labels.resolve(&computed).unwrap();
            assert_eq!(computed.confidentiality().len(), 1);
            assert_eq!(computed.exchange_units(), std::slice::from_ref(&unit));
            let longer = IntegrityAtom::TransformedBy(TransformedBy {
                chain: vec![count(), count()],
            });
            assert_eq!(computed.integrity().contains(&longer), continued);
        }
    }
}
