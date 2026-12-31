//! A person's release of a value that they were shown (CFC §8.12.7, route 3).

use crate::{Clause, Label, decisions::release::release_by_review, sort_unique};

/// The person who pressed.
#[derive(Clone, Copy, Debug)]
pub struct Presser<'a> {
    pub principal: &'a str,
    /// The spaces that they may read by the access lists, which are read for this
    /// release. An earlier answer is not enough.
    pub spaces: &'a [[u8; 32]],
}

/// The label of the copy that a press hands to the handler. Each clause that
/// `person` holds becomes "that clause, or the audience", and every other clause
/// stays. An empty audience is everyone. The evidence stays as it is.
///
/// The caller has checked that this person pressed a control which showed the
/// value, and takes the audience from the declaration of the receiving field.
pub fn release(label: &Label, person: &Presser<'_>, audience: &[Clause]) -> Label {
    let mut confidentiality = release_by_review(&label.confidentiality, person, audience);
    confidentiality.iter_mut().for_each(sort_unique);
    sort_unique(&mut confidentiality);
    Label {
        confidentiality,
        integrity: label.integrity.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Atom, IntegrityAtom, PROMPT_RISK, can_access, can_write, holds_clause, make_principal,
        validate_clauses,
    };

    fn user(name: &str) -> Atom {
        Atom::User(name.into())
    }

    fn label(confidentiality: &[&[Atom]]) -> Label {
        Label {
            confidentiality: confidentiality.iter().map(|c| c.to_vec()).collect(),
            integrity: vec![],
        }
    }

    fn by(principal: &str) -> Presser<'_> {
        Presser {
            principal,
            spaces: &[],
        }
    }

    #[test]
    fn a_private_draft_gets_the_audience_as_an_alternative() {
        let judges = label(&[&[user("ana"), user("bob")]]);
        let draft = label(&[&[user("ana")]]);
        let copy = release(&draft, &by("ana"), &judges.confidentiality);
        assert_eq!(copy, judges);
        assert!(can_write(&copy, &judges));
        // The copy is no wider than the audience.
        assert!(!can_write(&copy, &label(&[&[user("carl")]])));
        assert_eq!(release(&draft, &by("ana"), &[]), Label::default());
    }

    #[test]
    fn any_person_whom_a_clause_names_can_release_it() {
        let room = [vec![user("lin"), user("sofia"), user("tomas")]];
        let shared = label(&[&[user("sofia"), user("tomas")]]);
        for host in ["sofia", "tomas"] {
            assert_eq!(
                release(&shared, &by(host), &room).confidentiality,
                room.to_vec()
            );
        }
        assert_eq!(release(&shared, &by("lin"), &room), shared);

        // Each of two clauses needs somebody whom it names.
        let both = label(&[&[user("sofia")], &[user("tomas")]]);
        assert_eq!(
            release(&both, &by("tomas"), &room),
            label(&[
                &[user("lin"), user("sofia"), user("tomas")],
                &[user("sofia")]
            ])
        );
    }

    #[test]
    fn a_reader_of_a_space_can_release_the_clause_of_the_space() {
        let (family, judges) = ([1; 32], [2; 32]);
        let note = label(&[&[Atom::Space(family)]]);
        let for_judges = label(&[&[Atom::Space(judges)]]);
        let copied = |principal, spaces: &[[u8; 32]]| {
            let person = Presser { principal, spaces };
            release(&note, &person, &for_judges.confidentiality)
        };

        // The family and the judges can read the copy.
        let copy = label(&[&[Atom::Space(family), Atom::Space(judges)]]);
        assert_eq!(copied("ana", &[family]), copy);
        assert!(can_write(&copy, &for_judges));
        // A judge who is not in the family releases nothing of it.
        assert_eq!(copied("bob", &[judges]), note);
        assert_eq!(copied("ana", &[]), note);

        // A clause of a person beside it needs that person.
        let both = label(&[&[Atom::Space(family)], &[user("sofia")]]);
        let ana = Presser {
            principal: "ana",
            spaces: &[family],
        };
        assert_eq!(release(&both, &ana, &[]), label(&[&[user("sofia")]]));
    }

    fn caveat() -> Atom {
        Atom::Caveat {
            kind: PROMPT_RISK.into(),
            source: [3; 32],
        }
    }

    #[test]
    fn a_clause_that_does_not_name_the_person_stays() {
        let redacted = Atom::Redacted { digest: [7; 32] };
        let unknown = crate::UnknownAtom::new("group".into(), vec![1]).unwrap();
        let unknown = Atom::Unknown(Box::new(unknown));
        let displayable = Atom::DisplayableToUser("ana".into());
        let limits = [Atom::Expires(9), Atom::Ttl(9), caveat()];
        for atom in limits.into_iter().chain([redacted, displayable, unknown]) {
            let limited = label(&[std::slice::from_ref(&atom), &[user("ana")]]);
            assert_eq!(release(&limited, &by("ana"), &[]), label(&[&[atom]]));
        }
        assert!(!holds_clause(&[], &by("ana")));
    }

    #[test]
    fn a_limit_in_time_of_the_audience_stays_a_clause_of_its_own() {
        let audience = [vec![user("bob")], vec![Atom::Expires(9)]];
        let copy = release(&label(&[&[user("ana")]]), &by("ana"), &audience);
        assert_eq!(
            copy,
            label(&[&[user("ana"), user("bob")], &[Atom::Expires(9)]])
        );
        for (time, readable) in [(9, true), (10, false)] {
            let bob = [user("bob")];
            assert_eq!(can_access(&make_principal(time, &bob), &copy), readable);
        }
    }

    #[test]
    fn a_limit_of_the_audience_that_cannot_be_an_alternative_stays_a_clause() {
        for limit in [Atom::Expires(9), Atom::Ttl(9), caveat()] {
            let audience = [vec![user("bob")], vec![limit.clone()]];
            let copy = release(&label(&[&[user("ana")]]), &by("ana"), &audience);
            assert_eq!(copy, label(&[&[user("ana"), user("bob")], &[limit]]));
            assert!(validate_clauses(&copy.confidentiality).is_ok());
        }
    }

    #[test]
    fn a_release_changes_no_evidence() {
        let mut draft = label(&[&[user("ana")]]);
        draft.integrity = vec![IntegrityAtom::AuthoredBy {
            sender: "ana".into(),
            message_id: None,
        }];
        assert_eq!(release(&draft, &by("ana"), &[]).integrity, draft.integrity);
    }
}
