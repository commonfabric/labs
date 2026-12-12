//! Arranges the pinned writer, flow and integrity checks for LABEL-45 to LABEL-50.

use crate::{
    Atom, IntegrityMatchEnv, IntegrityPattern, Label, Principal, can_access, can_write,
    decisions::authorize_write, integrity_satisfies_floor, join_labels,
};

/// The verified artifact and its locked handler symbol (§8.15.1).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Writer {
    pub artifact: [u8; 32],
    pub symbol: u32,
}

/// The author may see a failed requirement's origin only at its clearance.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    Field,
    Reference,
    Input,
    Uniform,
}

/// A resolved write requirement and its current authorized implementations.
/// An empty writer set denies all writes, including through a read-only binding.
#[derive(Clone, Copy)]
pub struct Requirement<'a> {
    pub writers: &'a [Writer],
    pub floor: &'a [IntegrityPattern],
    pub visibility: &'a Label,
}

/// Authenticated provenance and policy snapshots for one reference target.
/// The supplier label includes the choice of target. The input floor applies
/// to that supplier alone, independently of the recipient's own integrity.
pub struct ReferenceWrite<'a> {
    pub writer: Writer,
    pub actor: &'a Label,
    pub plan: &'a Label,
    pub supplier: &'a Label,
    pub field: Requirement<'a>,
    pub reference: Requirement<'a>,
    pub input_floor: &'a [IntegrityPattern],
    pub input_visibility: &'a Label,
    /// Evidence verified for the supplied reference, including its own digest.
    pub supplier_env: IntegrityMatchEnv<'a>,
    /// Evidence verified for the write under the actor's trust closure.
    pub env: IntegrityMatchEnv<'a>,
}

/// Row-dependent evidence at commit. The value label includes control flow.
/// Authorship, when required, must already be attested for the written value.
pub struct Commit<'a> {
    pub value: &'a Label,
    pub ceiling: &'a Label,
    pub authored_by_current_user: bool,
    /// Stored issuer of a statement being changed (DATA-57).
    pub issuer: Option<&'a str>,
}

impl ReferenceWrite<'_> {
    /// Checks the fixed part of the write at binding time (LABEL-49).
    pub fn bind(&self, principal: &Principal<'_>) -> Result<(), Refusal> {
        self.check(principal, None)
    }

    /// Checks the entire write using fresh policy and grant snapshots.
    /// A successful binding is never a credential for a subsequent commit.
    pub fn admit(&self, principal: &Principal<'_>, commit: &Commit<'_>) -> Result<(), Refusal> {
        self.check(principal, Some(commit))
    }

    fn check(&self, principal: &Principal<'_>, commit: Option<&Commit<'_>>) -> Result<(), Refusal> {
        let provenance = join_labels(&join_labels(self.actor, self.plan), self.supplier);
        let flow = match commit {
            Some(row) => join_labels(&provenance, row.value),
            None => provenance,
        };
        // Choosing among failures can itself reveal whether a hidden
        // requirement passed, even when the reported requirement is public.
        let refuse = |origin| {
            if [
                self.input_visibility,
                self.field.visibility,
                self.reference.visibility,
                &flow,
            ]
            .iter()
            .all(|label| can_access(principal, label))
                && commit.is_none_or(|row| can_access(principal, row.ceiling))
            {
                Err(origin)
            } else {
                Err(Refusal::Uniform)
            }
        };
        if !integrity_satisfies_floor(
            &self.supplier.integrity,
            self.input_floor,
            &self.supplier_env,
        ) {
            return refuse(Refusal::Input);
        }
        for (origin, rule) in [
            (Refusal::Field, self.field),
            (Refusal::Reference, self.reference),
        ] {
            if !authorize_write(&self.writer, rule.writers)
                || !integrity_satisfies_floor(&flow.integrity, rule.floor, &self.env)
            {
                return refuse(origin);
            }
        }
        let Some(row) = commit else { return Ok(()) };
        if !can_write(&flow, row.ceiling) {
            return refuse(Refusal::Field);
        }
        if row.authored_by_current_user || row.issuer.is_some() {
            let mut users = principal.facts.iter().filter_map(|fact| match fact {
                Atom::User(user) => Some(user),
                _ => None,
            });
            let Some(user) = users.next() else {
                return refuse(Refusal::Field);
            };
            if user.is_empty()
                || users.any(|other| other != user)
                || row.issuer.is_some_and(|issuer| issuer != user)
                || (row.authored_by_current_user
                    && !integrity_satisfies_floor(
                        &row.value.integrity,
                        &[IntegrityPattern::AuthoredBy {
                            sender: Some(user.clone()),
                            message_id: None,
                        }],
                        &self.env,
                    ))
            {
                return refuse(Refusal::Field);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{IntegrityAtom, make_principal};

    const WRITER: Writer = Writer {
        artifact: [1; 32],
        symbol: 7,
    };
    const USER: &str = "alice";

    fn certified(ids: &[&str]) -> Label {
        Label {
            integrity: ids
                .iter()
                .map(|id| IntegrityAtom::PolicyCertified {
                    policy_id: (*id).into(),
                    enforcer: None,
                })
                .collect(),
            ..Label::default()
        }
    }

    fn floor(id: &str) -> [IntegrityPattern; 1] {
        [IntegrityPattern::PolicyCertified {
            policy_id: Some(id.into()),
            enforcer: None,
        }]
    }

    fn binding<'a>(
        trusted: &'a Label,
        field: &'a [IntegrityPattern],
        reference: &'a [IntegrityPattern],
    ) -> ReferenceWrite<'a> {
        let rule = Requirement {
            writers: &[WRITER],
            floor: field,
            visibility: trusted,
        };
        ReferenceWrite {
            writer: WRITER,
            actor: trusted,
            plan: trusted,
            supplier: trusted,
            field: rule,
            reference: Requirement {
                floor: reference,
                ..rule
            },
            input_floor: &[],
            input_visibility: trusted,
            supplier_env: IntegrityMatchEnv::default(),
            env: IntegrityMatchEnv::default(),
        }
    }

    fn commit(value: &Label) -> Commit<'_> {
        Commit {
            value,
            ceiling: value,
            authored_by_current_user: false,
            issuer: None,
        }
    }

    #[test]
    fn all_three_requirements_are_independent() {
        let trusted = certified(&["field", "reference"]);
        let principal = make_principal(0, &[]);
        for mask in 0..8 {
            let field = floor(if mask & 1 == 0 { "field" } else { "absent" });
            let reference = floor(if mask & 2 == 0 { "reference" } else { "absent" });
            let input = floor(if mask & 4 == 0 { "supplier" } else { "absent" });
            let supplier = certified(&["field", "reference", "supplier"]);
            let mut write = binding(&trusted, &field, &reference);
            write.input_floor = &input;
            write.supplier = &supplier;
            let expected = match mask {
                0 => Ok(()),
                1 | 3 => Err(Refusal::Field),
                2 => Err(Refusal::Reference),
                _ => Err(Refusal::Input),
            };
            assert_eq!(write.bind(&principal), expected);
            assert_eq!(write.admit(&principal, &commit(&trusted)), expected);
        }
    }

    #[test]
    fn each_contributor_counts_even_without_an_input_floor() {
        let trusted = certified(&["trusted"]);
        let untrusted = Label::default();
        let required = floor("trusted");
        let principal = make_principal(0, &[]);
        for index in 0..4 {
            let mut write = binding(&trusted, &[], &required);
            let mut row = commit(&trusted);
            match index {
                0 => write.supplier = &untrusted,
                1 => write.actor = &untrusted,
                2 => write.plan = &untrusted,
                _ => row.value = &untrusted,
            }
            assert_eq!(write.bind(&principal).is_ok(), index == 3);
            assert_eq!(write.admit(&principal, &row), Err(Refusal::Reference));
        }
    }

    #[test]
    fn commit_rechecks_both_grants_and_the_full_handler_identity() {
        let public = Label::default();
        let mut write = binding(&public, &[], &[]);
        let principal = make_principal(0, &[]);
        let row = commit(&public);
        assert_eq!(write.bind(&principal), Ok(()));
        write.reference.writers = &[];
        assert_eq!(write.admit(&principal, &row), Err(Refusal::Reference));
        write.reference.writers = &[WRITER];
        write.field.writers = &[];
        assert_eq!(write.admit(&principal, &row), Err(Refusal::Field));
        write.field.writers = &[WRITER];
        for changed in [
            Writer {
                artifact: [2; 32],
                ..WRITER
            },
            Writer {
                symbol: 8,
                ..WRITER
            },
        ] {
            write.writer = changed;
            assert_eq!(write.admit(&principal, &row), Err(Refusal::Field));
        }
    }

    #[test]
    fn hidden_failures_are_uniform_and_the_target_choice_taints_the_write() {
        let public = Label::default();
        let facts = [Atom::User(USER.into())];
        let owner = make_principal(0, &facts);
        let guest = make_principal(0, &[]);
        let private = Label {
            confidentiality: vec![facts.to_vec()],
            ..Label::default()
        };
        let mut write = binding(&public, &[], &[]);
        write.supplier = &private;
        assert_eq!(write.admit(&guest, &commit(&public)), Err(Refusal::Uniform));
        assert_eq!(write.admit(&owner, &commit(&public)), Err(Refusal::Field));
        assert_eq!(write.admit(&owner, &commit(&private)), Ok(()));
        write.supplier = &public;
        let row = Commit {
            value: &private,
            ..commit(&public)
        };
        assert_eq!(write.admit(&guest, &row), Err(Refusal::Uniform));
        assert_eq!(write.admit(&owner, &row), Err(Refusal::Field));
        write.reference.writers = &[];
        write.reference.visibility = &private;
        assert_eq!(write.bind(&guest), Err(Refusal::Uniform));
        assert_eq!(write.bind(&owner), Err(Refusal::Reference));
        write.field.writers = &[];
        assert_eq!(write.bind(&guest), Err(Refusal::Uniform));
        assert_eq!(write.bind(&owner), Err(Refusal::Field));
    }

    #[test]
    fn authorship_and_statement_issuer_must_match_the_authenticated_user() {
        let mut value = Label::default();
        value.integrity.push(IntegrityAtom::AuthoredBy {
            sender: USER.into(),
            message_id: None,
        });
        let public = Label::default();
        let write = binding(&public, &[], &[]);
        let mut row = Commit {
            authored_by_current_user: true,
            ..commit(&value)
        };
        let facts = [Atom::User(USER.into())];
        let owner = make_principal(0, &facts);
        assert_eq!(write.admit(&owner, &row), Ok(()));
        for facts in [
            vec![],
            vec![Atom::User("bob".into())],
            vec![Atom::User(USER.into()), Atom::User("bob".into())],
        ] {
            assert_eq!(
                write.admit(&make_principal(0, &facts), &row),
                Err(Refusal::Field)
            );
        }
        row.issuer = Some("bob");
        assert_eq!(write.admit(&owner, &row), Err(Refusal::Field));
        row.issuer = Some(USER);
        row.value = &public;
        assert_eq!(write.admit(&owner, &row), Err(Refusal::Field));
    }
}
