//! A person's release of a value that they were shown (CFC §8.12.7, route 3).

use crate::{Atom, Clause, Label, sort_unique};

/// The person who pressed, and the spaces that they may read at that time.
#[derive(Clone, Copy, Debug)]
pub struct Presser<'a> {
    pub principal: &'a str,
    pub spaces: &'a [[u8; 32]],
}

/// Whether `person` can lift `clause`, because one of its alternatives names
/// them or a space that they may read. Someone who satisfies a clause in
/// another way, such as through a policy or before an expiry, cannot lift it.
pub fn may_lift(person: &Presser<'_>, clause: &[Atom]) -> bool {
    clause.iter().any(|atom| match atom {
        Atom::User(principal) => principal == person.principal,
        Atom::Space(space) => person.spaces.contains(space),
        _ => false,
    })
}

/// The label of the copy that a press hands to the handler. Each clause that
/// `person` can lift becomes "that clause, or the audience", and every other
/// clause stays. An empty audience is everyone.
///
/// The caller has checked that this person pressed a control which showed the
/// value, and takes the audience from the declaration of the receiving field.
// SPEC-PENDING https://github.com/commonfabric/specs/pull/158
pub fn release(label: &Label, person: &Presser<'_>, audience: &[Clause]) -> Label {
    let mut confidentiality = Vec::with_capacity(label.confidentiality.len());
    for clause in &label.confidentiality {
        if may_lift(person, clause) {
            confidentiality.extend(audience.iter().map(|readers| widen(clause, readers)));
        } else {
            confidentiality.push(clause.clone());
        }
    }
    sort_unique(&mut confidentiality);
    Label {
        confidentiality,
        integrity: label.integrity.clone(),
    }
}

/// `clause`, or one clause of the audience. A limit in time cannot be an
/// alternative (§3.1.8), so a clause with one stays as strict as it is.
fn widen(clause: &[Atom], readers: &[Atom]) -> Clause {
    let timed = |atom: &Atom| matches!(atom, Atom::Expires(_) | Atom::Ttl(_));
    let mut widened = readers.to_vec();
    if !readers.iter().any(timed) {
        widened.extend_from_slice(clause);
    }
    sort_unique(&mut widened);
    widened
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{IntegrityAtom, can_access, can_write, make_principal};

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
    fn any_person_whom_a_clause_names_can_lift_it() {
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
    fn a_reader_of_a_space_can_lift_the_clause_of_the_space() {
        let (family, judges) = ([1; 32], [2; 32]);
        let note = label(&[&[Atom::Space(family)]]);
        let for_judges = label(&[&[Atom::Space(judges)]]);
        let lift = |principal, spaces: &[[u8; 32]]| {
            let person = Presser { principal, spaces };
            release(&note, &person, &for_judges.confidentiality)
        };

        // The family and the judges can read the copy.
        let copy = label(&[&[Atom::Space(family), Atom::Space(judges)]]);
        assert_eq!(lift("ana", &[family]), copy);
        assert!(can_write(&copy, &for_judges));
        // A judge who is not in the family releases nothing of it.
        assert_eq!(lift("bob", &[judges]), note);
        assert_eq!(lift("ana", &[]), note);

        // A clause of a person beside it needs that person.
        let both = label(&[&[Atom::Space(family)], &[user("sofia")]]);
        let ana = Presser {
            principal: "ana",
            spaces: &[family],
        };
        assert_eq!(release(&both, &ana, &[]), label(&[&[user("sofia")]]));
    }

    #[test]
    fn a_clause_that_does_not_name_the_person_stays() {
        let policy = Atom::Redacted { digest: [7; 32] };
        let unknown = crate::UnknownAtom::new("group".into(), vec![1]).unwrap();
        let unknown = Atom::Unknown(Box::new(unknown));
        let displayable = Atom::DisplayableToUser("ana".into());
        for atom in [Atom::Expires(9), Atom::Ttl(9), policy, displayable, unknown] {
            let limited = label(&[std::slice::from_ref(&atom), &[user("ana")]]);
            assert_eq!(release(&limited, &by("ana"), &[]), label(&[&[atom]]));
        }
        assert!(!may_lift(&by("ana"), &[]));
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
    fn a_release_changes_no_evidence() {
        let mut draft = label(&[&[user("ana")]]);
        draft.integrity = vec![IntegrityAtom::AuthoredBy {
            sender: "ana".into(),
            message_id: None,
        }];
        assert_eq!(release(&draft, &by("ana"), &[]).integrity, draft.integrity);
    }
}
