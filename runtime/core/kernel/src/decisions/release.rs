//! The label of a value that a person releases (§8.12.7, route 3).

use super::{Atom, Clause, Confidentiality};

/// Whether `actor` holds `clause`, because one of its alternatives names them or
/// a space that they may read. Someone who satisfies a clause in another way,
/// such as through a policy or before an expiry, does not hold it.
/// @spec 08-12-store-label-monotonicity.md §8.12.7 holdsClause sha256:6d7a5ea5fa0f0c2ac36dfdd07ef723b2afd07ea6413ab46b706baa29a9c37fa1
pub fn holds_clause(clause: &[Atom], actor: &super::super::Presser<'_>) -> bool {
    clause.iter().any(|atom| match atom {
        Atom::User(principal) => principal == actor.principal,
        Atom::Space(space) => actor.spaces.contains(space),
        _ => false,
    })
}

/// Whether the atom can stand beside others in a clause (§3.1.8). A duration
/// counts as the expiry that it becomes when the label is stored (§4.2.1).
/// @spec 08-12-store-label-monotonicity.md §8.12.7 mayAlternate sha256:6d7a5ea5fa0f0c2ac36dfdd07ef723b2afd07ea6413ab46b706baa29a9c37fa1
fn may_alternate(atom: &Atom) -> bool {
    !matches!(atom, Atom::Expires(_) | Atom::Ttl(_) | Atom::Caveat { .. })
}

/// A held clause, widened by one clause of the audience. An audience clause that
/// cannot be merged stays a clause of its own, which is stricter.
/// @spec 08-12-store-label-monotonicity.md §8.12.7 widenClause sha256:6d7a5ea5fa0f0c2ac36dfdd07ef723b2afd07ea6413ab46b706baa29a9c37fa1
fn widen_clause(clause: &[Atom], audience_clause: &[Atom]) -> Clause {
    let mut widened = audience_clause.to_vec();
    if audience_clause.iter().all(may_alternate) {
        widened.extend_from_slice(clause);
    }
    widened
}

/// Each clause that `actor` holds becomes "that clause, or the audience". The
/// others stay. An audience without clauses is everyone.
/// @spec 08-12-store-label-monotonicity.md §8.12.7 releaseByReview sha256:6d7a5ea5fa0f0c2ac36dfdd07ef723b2afd07ea6413ab46b706baa29a9c37fa1
pub fn release_by_review(
    confidentiality: &[Clause],
    actor: &super::super::Presser<'_>,
    audience: &[Clause],
) -> Confidentiality {
    let mut released = Vec::with_capacity(confidentiality.len());
    for clause in confidentiality {
        if holds_clause(clause, actor) {
            released.extend(audience.iter().map(|added| widen_clause(clause, added)));
        } else {
            released.push(clause.clone());
        }
    }
    released
}
