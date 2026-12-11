//! Portable CFC labels and the pinned pure decisions supported by this core.

#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

pub mod clearance;
pub mod decisions;
pub mod dictionary;
mod factored;
pub mod flows;

pub use clearance::Clearance;
pub use decisions::{
    atom_le, can_access, can_write, is_more_restrictive_cnf, join_confidentiality, join_integrity,
    join_labels, make_principal,
};
pub use dictionary::{KernelFault, LabelDictionary, LabelId, MemoPosition, PUBLIC};
pub use factored::{ExchangeUnit, FactoredLabel};
pub use flows::{DeclaredPolicy, FlowVerdict, LabelExpr, UnknownPolicy, check_flows};

/// Supported confidentiality atoms from the pinned specification.
#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Atom {
    User(String),
    DisplayableToUser(String),
    Expires(u64),
    Ttl(u64),
}

/// A disjunction of alternatives.
pub type Clause = Vec<Atom>;

/// A conjunction of clauses.
pub type Confidentiality = Vec<Clause>;

/// Integrity witnesses supported by the current kernel.
#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum IntegrityAtom {
    PolicyCertified {
        policy_id: String,
    },
    AuthoredBy {
        sender: String,
        message_id: Option<String>,
    },
}

/// A confidentiality conjunction and a set of integrity witnesses.
#[derive(Clone, Debug, Default, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Label {
    pub confidentiality: Confidentiality,
    pub integrity: Vec<IntegrityAtom>,
}

/// Exact facts the caller has authenticated for one access check.
pub struct Principal<'a> {
    now: u64,
    facts: &'a [Atom],
}

#[cfg(test)]
mod vectors;

#[cfg(test)]
mod tests {
    use super::*;

    fn disclosure(actor: &str) -> Atom {
        Atom::User(actor.into())
    }

    #[test]
    fn requires_an_alternative_from_every_clause_including_expiry() {
        let a = disclosure("ada");
        let b = disclosure("bea");
        let label = Label {
            confidentiality: vec![vec![a.clone(), b.clone()], vec![Atom::Expires(30)]],
            integrity: vec![],
        };
        assert!(can_access(&make_principal(30, &[a]), &label));
        assert!(can_access(
            &make_principal(29, std::slice::from_ref(&b)),
            &label
        ));
        assert!(!can_access(&make_principal(31, &[b]), &label));
        assert!(!can_access(&make_principal(1, &[]), &label));
        assert!(!can_access(
            &make_principal(1, &[Atom::Ttl(90)]),
            &Label {
                confidentiality: vec![vec![Atom::Ttl(90)]],
                integrity: vec![]
            }
        ));
        assert!(!can_access(
            &make_principal(1, &[]),
            &Label {
                confidentiality: vec![vec![]],
                integrity: vec![]
            }
        ));
    }

    #[test]
    fn joins_confidential_alternatives_and_only_shared_hereditary_evidence() {
        let shared = IntegrityAtom::PolicyCertified {
            policy_id: "safety".into(),
        };
        let direct = IntegrityAtom::AuthoredBy {
            sender: "ada".into(),
            message_id: None,
        };
        let a = Label {
            confidentiality: vec![vec![disclosure("ada"), disclosure("bea")]],
            integrity: vec![shared.clone(), direct.clone()],
        };
        let b = Label {
            confidentiality: vec![vec![disclosure("bea")]],
            integrity: vec![shared.clone(), direct],
        };
        let joined = join_labels(&a, &b);
        assert_eq!(
            joined.confidentiality,
            [a.confidentiality.clone(), b.confidentiality.clone()].concat()
        );
        assert_eq!(joined.integrity, vec![shared]);
        assert!(!can_access(
            &make_principal(0, &[disclosure("ada")]),
            &joined
        ));
        assert!(can_access(
            &make_principal(0, &[disclosure("bea")]),
            &joined
        ));
    }

    #[test]
    fn tighter_clauses_and_expiry_flow_in_only_one_direction() {
        let alternatives = vec![
            vec![disclosure("ada"), disclosure("bea")],
            vec![Atom::Expires(30)],
        ];
        let restricted = vec![vec![disclosure("bea")], vec![Atom::Expires(20)]];
        assert!(is_more_restrictive_cnf(&alternatives, &restricted));
        assert!(!is_more_restrictive_cnf(&restricted, &alternatives));
        assert!(is_more_restrictive_cnf(&[], &restricted));
        assert!(!is_more_restrictive_cnf(&restricted, &[]));
        assert!(!is_more_restrictive_cnf(
            &restricted,
            &[vec![disclosure("ada")]]
        ));
    }
}
