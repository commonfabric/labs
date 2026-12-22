//! Pure decisions corresponding to the pinned CFC spec functions.

pub mod exchange;

use super::{Atom, Clause, Confidentiality, IntegrityAtom, Label, Principal};
use super::{IntegrityCheck, IntegrityPattern, Writer};

/// Joins confidentiality by concatenating the two conjunctions.
/// @spec 03-core-concepts.md §3.1.2 join_confidentiality sha256:9f1a08e3809a5ce5d0735755af3a02527b724c856672dfe030295f2ba19d606b
pub fn join_confidentiality(a: &[Clause], b: &[Clause]) -> Confidentiality {
    let mut joined = Vec::with_capacity(a.len() + b.len());
    joined.extend_from_slice(a);
    joined.extend_from_slice(b);
    joined
}

/// Retains hereditary integrity witnesses present in both operands.
/// @spec 03-core-concepts.md §3.1.6.2 join_integrity sha256:28d8990b0df9ea94c16a55f7678865beb60b8aa6ec90e3b9425a5b9321e1cc25
pub fn join_integrity(a: &[IntegrityAtom], b: &[IntegrityAtom]) -> Vec<IntegrityAtom> {
    let mut result = Vec::new();
    for atom in a {
        let hereditary = match atom {
            IntegrityAtom::PolicyCertified { .. } => true,
            // Value-bound claims under §15.
            IntegrityAtom::RepresentsPrincipal { .. }
            | IntegrityAtom::AuthoredBy { .. }
            | IntegrityAtom::ExternalIngest(_)
            | IntegrityAtom::TransformedBy(_) => false,
            // Environment provenance under §15.
            IntegrityAtom::RuntimeImage { .. } => false,
            // RULING-PENDING(LABEL-101) One invocation only.
            #[cfg(not(target_arch = "wasm32"))]
            IntegrityAtom::PromptSlotInfluence(_) => false,
        };
        if hereditary && b.contains(atom) {
            result.push(atom.clone());
        }
    }
    result
}

/// Computes both components of a joined label.
/// @spec 03-core-concepts.md §3.1.7 join_labels sha256:643756c76f7e44229f09f303e5c4e198fc80772578409efcf79af9d747936af8
pub fn join_labels(a: &Label, b: &Label) -> Label {
    Label {
        confidentiality: join_confidentiality(&a.confidentiality, &b.confidentiality),
        integrity: join_integrity(&a.integrity, &b.integrity),
    }
}

/// Forms one access context from authenticated facts and current time.
/// @spec 04-label-representation.md §4.4.5 make_principal sha256:cf7dc30d52f0a17632661de9f8d1a0cb6b49a5c36d0d8b3f3a93ac1a0d0e91b0
pub fn make_principal(now: u64, facts: &[Atom]) -> Principal<'_> {
    Principal { now, facts }
}

/// Tests whether the context satisfies at least one alternative per clause.
/// @spec 04-label-representation.md §4.4.5 can_access sha256:67e96e8a528562654f2fb7f07bd64d40e7fc7ce8434bf33f8b59c7f7e4d219f5
pub fn can_access(principal: &Principal<'_>, label: &Label) -> bool {
    label.confidentiality.iter().all(|clause| {
        if clause.len() != 1 && clause.iter().any(|a| matches!(a, Atom::Expires(_))) {
            return false;
        }
        clause.iter().any(|atom| match atom {
            Atom::Redacted { .. } => false,
            Atom::Expires(timestamp) => principal.now <= *timestamp,
            Atom::Ttl(_) | Atom::ModulePolicy(_) | Atom::SpaceReader { .. } => false,
            _ => principal.facts.contains(atom),
        })
    })
}

/// Tests whether satisfying the proposed atom also satisfies the current atom.
/// @spec 08-12-store-label-monotonicity.md §8.12.1 atom_le sha256:d74b2ec0efd4c76208eccd40e9def2602cc47761bbe95342910242e88c57e441
pub fn atom_le(proposed: &Atom, current: &Atom) -> bool {
    match (proposed, current) {
        (Atom::Expires(proposed), Atom::Expires(current)) => proposed <= current,
        _ => proposed == current,
    }
}

/// Tests the pinned sufficient confidentiality ordering for storage labels.
/// @spec 08-12-store-label-monotonicity.md §8.12.1 is_more_restrictive_cnf sha256:d74b2ec0efd4c76208eccd40e9def2602cc47761bbe95342910242e88c57e441
pub fn is_more_restrictive_cnf(current: &[Clause], proposed: &[Clause]) -> bool {
    current.iter().all(|old| {
        proposed.iter().any(|new| {
            new.iter()
                .all(|candidate| old.iter().any(|atom| atom_le(candidate, atom)))
        })
    })
}

/// Checks that a declaration only tightens readers and removes claims.
/// @spec 08-12-store-label-monotonicity.md §8.12.1 can_update_store_label sha256:d74b2ec0efd4c76208eccd40e9def2602cc47761bbe95342910242e88c57e441
pub fn can_update_store_label(current: &Label, proposed: &Label) -> bool {
    is_more_restrictive_cnf(&current.confidentiality, &proposed.confidentiality)
        && proposed
            .integrity
            .iter()
            .all(|atom| current.integrity.contains(atom))
}

/// Checks the written confidentiality against the destination's declared policy.
/// @spec 08-12-store-label-monotonicity.md §8.12.4 can_write sha256:deb0d02390fefcf5544529669fd9df614808058edaf04b80c529557c901c5db1
pub fn can_write(data_label: &Label, store_label: &Label) -> bool {
    is_more_restrictive_cnf(&data_label.confidentiality, &store_label.confidentiality)
}

/// Checks trusted binding consistency and requires a shared carried witness
/// per resolved pattern across the consumed labels.
/// Every witness matches under the same verified derivations and value digest.
/// @spec 08-10-validation-at-boundaries.md §8.10.3 verify_required_integrity_coherent sha256:30722690b56544653cdbf962482325c1ca483116cf2d3d4e8149b86c9115d1d6
pub fn verify_required_integrity_coherent(
    required: &[IntegrityPattern],
    consumed: &[&[IntegrityAtom]],
    check: &IntegrityCheck<'_, impl Eq>,
) -> bool {
    if !bindings_agree(check.bindings) {
        return false;
    }
    let Some((first, rest)) = consumed.split_first() else {
        return required.is_empty();
    };
    let witnesses = Witnesses { first, rest, check };
    required.iter().all(|pattern| witnesses.share(pattern))
}

fn bindings_agree<K: Eq, T: Eq>(bindings: &[(K, T)]) -> bool {
    bindings.iter().enumerate().all(|(i, (name, value))| {
        bindings[..i]
            .iter()
            .all(|(prior_name, prior_value)| name != prior_name || value == prior_value)
    })
}

// Unscoped witnesses use the complete atom as the key in every label.
struct Witnesses<'a, T> {
    first: &'a [IntegrityAtom],
    rest: &'a [&'a [IntegrityAtom]],
    check: &'a IntegrityCheck<'a, T>,
}

impl<T> Witnesses<'_, T> {
    fn share(&self, pattern: &IntegrityPattern) -> bool {
        self.first.iter().any(|witness| {
            self.check.env.matches(pattern, witness)
                && self.rest.iter().all(|label| label.contains(witness))
        })
    }
}

/// Requires the exact implementation identity in the field's writer set.
/// @spec 08-15-write-authority.md §8.15.6 authorize_write sha256:592d208880e12131e13956ae97d3b1da0913c0258f7d007f74b377aebf39d33c
pub fn authorize_write(handler: &Writer, write_authorized_by: &[Writer]) -> bool {
    write_authorized_by.contains(handler)
}

/// One alternative on a retained local target, matched by its locked symbol.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WriterRequirement {
    pub symbol: u32,
    pub gesture: bool,
}

/// Tests the writer part of an upgrade. The host verifies admission at
/// installation and checks the independent requirements on the target.
/// @spec 08-15-write-authority.md §8.15.12 reauthorize_writers sha256:334702d8e645be52d92610d7ccaea3d0752d16a53d0ad682d49cf3104cba5a81
pub fn reauthorize_writers(before: &[WriterRequirement], after: &[WriterRequirement]) -> bool {
    if before.is_empty() || after.is_empty() {
        return false;
    }
    if after.iter().all(|w| w.gesture) {
        return true;
    }
    if before.iter().all(|w| w.gesture) {
        return false;
    }
    // For a mixed policy, the first entry for a symbol is its least
    // restrictive alternative. A new symbol has no prior requirement.
    let mut prior: Vec<_> = before.iter().map(|w| (w.symbol, w.gesture)).collect();
    prior.sort_unstable();
    after.iter().filter(|w| !w.gesture).all(|w| {
        let first = prior.partition_point(|(symbol, _)| *symbol < w.symbol);
        prior.get(first) != Some(&(w.symbol, true))
    })
}
