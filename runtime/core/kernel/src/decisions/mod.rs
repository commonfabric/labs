//! Pure decisions corresponding to the pinned CFC spec functions.

pub mod exchange;
pub mod web_fetch;

use super::{Atom, Clause, Confidentiality, ExternalIngest, IntegrityAtom, Label, Principal};
use super::{IntegrityCheck, IntegrityPattern, Writer};

/// Joins confidentiality by concatenating the two conjunctions.
/// @spec 03-core-concepts.md §3.1.2 joinConfidentiality sha256:88d90dc528a9b95a9af8fdeab46bdc0bfa1547050fe4ca5585388b8a8e14edd6
pub fn join_confidentiality(a: &[Clause], b: &[Clause]) -> Confidentiality {
    let mut joined = Vec::with_capacity(a.len() + b.len());
    joined.extend_from_slice(a);
    joined.extend_from_slice(b);
    joined
}

/// Retains hereditary integrity witnesses present in both operands.
/// @spec 03-core-concepts.md §3.1.6.2 joinIntegrity sha256:2f94b090c52c363040faf44fdb43aba29cc1e8ec2d97b7abdd97e4c1bdfde4bc
pub fn join_integrity(a: &[IntegrityAtom], b: &[IntegrityAtom]) -> Vec<IntegrityAtom> {
    a.iter()
        .filter(|atom| {
            let hereditary = match atom {
                IntegrityAtom::PolicyCertified { .. } => true,
                // Value-bound claims under §15.
                IntegrityAtom::RepresentsPrincipal { .. }
                | IntegrityAtom::AuthoredBy { .. }
                | IntegrityAtom::ExternalIngest(_)
                | IntegrityAtom::NetworkProvenance { .. }
                | IntegrityAtom::TransformedBy(_) => false,
                // Each bound to its value or digest under §13.13.19.
                IntegrityAtom::ReleaseDecided { .. }
                | IntegrityAtom::AnswerReleased { .. }
                | IntegrityAtom::NeedReleased { .. }
                | IntegrityAtom::FetchPromptCovered { .. }
                | IntegrityAtom::Generalized { .. } => false,
                // Bound to one value under §4.9.6, as authorship is.
                IntegrityAtom::AuthoredFor { .. } => false,
                // Environment provenance under §15.
                IntegrityAtom::RuntimeImage { .. } => false,
                // RULING-PENDING(LABEL-101) One invocation only.
                #[cfg(not(target_arch = "wasm32"))]
                IntegrityAtom::PromptSlotInfluence(_) => false,
            };
            hereditary && b.contains(atom)
        })
        .cloned()
        .collect()
}

/// Computes both components of a joined label.
/// @spec 03-core-concepts.md §3.1.7 joinLabels sha256:83343e87261fc50eae2f56a60aaa6a34a96b8395aac5175315b871dff7856d34
pub fn join_labels(a: &Label, b: &Label) -> Label {
    Label {
        confidentiality: join_confidentiality(&a.confidentiality, &b.confidentiality),
        integrity: join_integrity(&a.integrity, &b.integrity),
    }
}

/// Forms one access context from authenticated facts and current time.
/// @spec 04-label-representation.md §4.4.5 makePrincipal sha256:57d8b0439c7fbb2a55002f8ef9bbf1b93082c9c911f0bdd842710081194b5c2a
pub fn make_principal(now: u64, facts: &[Atom]) -> Principal<'_> {
    Principal {
        now,
        facts,
        caveats: &[],
    }
}

/// Tests whether the context satisfies at least one alternative per clause.
/// @spec 04-label-representation.md §4.4.5 canAccess sha256:7c7b6c047a3769dc9e45df7c530361163aef5fd2c645958409f90da2790253a4
pub fn can_access(principal: &Principal<'_>, label: &Label) -> bool {
    label.confidentiality.iter().all(|clause| {
        if clause.len() != 1 && clause.iter().any(|a| matches!(a, Atom::Expires(_))) {
            return false;
        }
        clause.iter().any(|atom| match atom {
            Atom::Redacted { .. } => false,
            Atom::Expires(timestamp) => principal.now <= *timestamp,
            Atom::Ttl(_) | Atom::ModulePolicy(_) | Atom::SpaceReader { .. } => false,
            // A caveat answers to the observation policy of the node or the
            // sink that reads it, never to an identity (§3.1.8).
            // SPEC-PENDING https://github.com/commonfabric/specs/pull/167
            Atom::Caveat { kind, .. } => principal.caveats.contains(kind),
            _ => principal.facts.contains(atom),
        })
    })
}

/// Tests whether satisfying the proposed atom also satisfies the current atom.
/// @spec 08-12-store-label-monotonicity.md §8.12.1 atomLe sha256:dbfe493cbbac9e3b10b084660b36c13bc8b3c8cd1d5945e5c8aded0b0959ac89
pub fn atom_le(proposed: &Atom, current: &Atom) -> bool {
    match (proposed, current) {
        (Atom::Expires(proposed), Atom::Expires(current)) => proposed <= current,
        _ => proposed == current,
    }
}

/// Tests the pinned sufficient confidentiality ordering for storage labels.
/// @spec 08-12-store-label-monotonicity.md §8.12.1 isMoreRestrictiveCNF sha256:dbfe493cbbac9e3b10b084660b36c13bc8b3c8cd1d5945e5c8aded0b0959ac89
pub fn is_more_restrictive_cnf(current: &[Clause], proposed: &[Clause]) -> bool {
    current.iter().all(|old| {
        proposed.iter().any(|new| {
            new.iter()
                .all(|candidate| old.iter().any(|atom| atom_le(candidate, atom)))
        })
    })
}

/// Checks that a declaration only tightens readers and removes claims.
/// @spec 08-12-store-label-monotonicity.md §8.12.1 canUpdateStoreLabel sha256:dbfe493cbbac9e3b10b084660b36c13bc8b3c8cd1d5945e5c8aded0b0959ac89
pub fn can_update_store_label(current: &Label, proposed: &Label) -> bool {
    is_more_restrictive_cnf(&current.confidentiality, &proposed.confidentiality)
        && proposed
            .integrity
            .iter()
            .all(|atom| current.integrity.contains(atom))
}

/// Checks the written confidentiality against the destination's declared policy.
/// @spec 08-12-store-label-monotonicity.md §8.12.4 canWrite sha256:d51ea854fe7d3c04a4b0da5db192df90d1ad77ea2c5d09d88bd038d956b395a1
pub fn can_write(data_label: &Label, store_label: &Label) -> bool {
    is_more_restrictive_cnf(&data_label.confidentiality, &store_label.confidentiality)
}

/// Checks trusted binding consistency and requires a shared carried witness
/// per resolved pattern across the consumed labels.
/// Every witness matches under the same verified derivations and value digest.
/// @spec 08-10-validation-at-boundaries.md §8.10.3 verifyRequiredIntegrityCoherent sha256:339a1284f4cf6f4cd7a77b98fc30d93cf4291a7b9daecadf762ec17f7a512465
pub fn verify_required_integrity_coherent(
    required: &[IntegrityPattern],
    consumed: &[&[IntegrityAtom]],
    check: &IntegrityCheck<'_, impl Eq>,
) -> bool {
    let bindings = check.bindings;
    if !bindings.iter().enumerate().all(|(index, (name, value))| {
        bindings[..index]
            .iter()
            .all(|(prior_name, prior_value)| name != prior_name || value == prior_value)
    }) {
        return false;
    }
    let Some((first, rest)) = consumed.split_first() else {
        return required.is_empty();
    };

    // Supported atoms have no projection scope, so equality with a matching
    // atom checks both its witness key and its match in every label.
    required.iter().all(|pattern| {
        first.iter().any(|witness| {
            check.env.matches(pattern, witness) && rest.iter().all(|label| label.contains(witness))
        })
    })
}

/// Requires the exact implementation identity in the field's writer set.
/// @spec 08-15-write-authority.md §8.15.6 authorizeWrite sha256:bee59e86a2b81149ea1344cf023ec9d31895d5071e7956d99affb130799c2781
pub fn authorize_write(handler: &Writer, write_authorized_by: &[Writer]) -> bool {
    write_authorized_by.contains(handler)
}

/// One alternative on a retained local target, matched by its locked symbol.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WriterRequirement {
    pub symbol: u32,
    pub gesture: bool,
}

/// Checks the nonempty replacement and both gesture conditions for one
/// retained writer set. The upgrade verifier classifies the writer clause,
/// matches owned targets and checks independent policies. Source save,
/// follow cutover and standalone succession check authority at commit and
/// record installation (see the runtime conformance statement).
/// @spec 08-15-write-authority.md §8.15.12 reauthorizeWriters sha256:0592ef8c8047656051982741e604636db74dc912540604fc9865392b617bfd9d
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
