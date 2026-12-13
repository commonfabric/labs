//! RULING-PENDING(LABEL-97). Plan identity under one authenticated statement.
//! The host supplies verified claims and the current revocation status.

use std::collections::BTreeMap;

use crate::trusted::Endorsement;

type Digest = [u8; 32];

/// RULING-PENDING(LABEL-97). A deployment opts in separately for each space.
#[derive(Clone, Copy, Debug, Default)]
pub struct SuccessionSettings {
    pub successor_trust: bool,
}

/// A principal signature verified over both hashes and the lineage.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SuccessionLink {
    pub issuer: Digest,
    pub lineage: Digest,
    pub from_plan: Digest,
    pub to_plan: Digest,
}

/// A plan endorsement or trust requirement scoped to its signed lineage.
/// The issuer names any delegates in the endorsement's succession_signers.
pub struct PlanStatement<'a> {
    pub lineage: Digest,
    pub endorsement: Endorsement<'a>,
}

/// RULING-PENDING(LABEL-97). Each path inherits only the original issuer's
/// delegations. Removing each predecessor bounds traversal by the number
/// of signed edges, including in a graph with cycles or competing paths.
pub fn plan_matches_statement(
    statement: &PlanStatement<'_>,
    candidate_plan: Digest,
    links: &[SuccessionLink],
    settings: SuccessionSettings,
) -> bool {
    let root = &statement.endorsement;
    if root.revoked {
        return false;
    }
    if root.plan_hash == candidate_plan {
        return true;
    }
    // RULING-PENDING(LABEL-97). Strict deployments never follow a link.
    if !settings.successor_trust {
        return false;
    }
    let mut edges = BTreeMap::<Digest, Vec<Digest>>::new();
    for link in links {
        if link.lineage == statement.lineage && root.authorizes_successor(link.issuer) {
            edges.entry(link.from_plan).or_default().push(link.to_plan);
        }
    }
    let mut pending = vec![root.plan_hash];
    while let Some(plan) = pending.pop() {
        if let Some(successors) = edges.remove(&plan) {
            if successors.contains(&candidate_plan) {
                return true;
            }
            pending.extend(successors);
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    const ON: SuccessionSettings = SuccessionSettings {
        successor_trust: true,
    };

    fn root() -> PlanStatement<'static> {
        PlanStatement {
            lineage: [9; 32],
            endorsement: Endorsement {
                issuer: [4; 32],
                plan_hash: [1; 32],
                succession_signers: &[[5; 32]],
                revoked: false,
            },
        }
    }

    fn hop(from: u8, to: u8, signer: u8) -> SuccessionLink {
        SuccessionLink {
            issuer: [signer; 32],
            lineage: [9; 32],
            from_plan: [from; 32],
            to_plan: [to; 32],
        }
    }

    #[test]
    fn strict_default_accepts_only_the_live_named_plan() {
        let links = [hop(1, 2, 4)];
        let strict = SuccessionSettings::default();
        assert!(plan_matches_statement(&root(), [1; 32], &[], strict));
        assert!(!plan_matches_statement(&root(), [2; 32], &links, strict));
    }

    #[test]
    fn issuer_and_delegate_can_sign_each_hop_in_either_order() {
        for first in [4, 5] {
            for second in [4, 5] {
                let path = [hop(2, 3, second), hop(1, 2, first)];
                assert!(plan_matches_statement(&root(), [2; 32], &path, ON));
                assert!(plan_matches_statement(&root(), [3; 32], &path, ON));
            }
        }
    }

    #[test]
    fn cycles_gaps_and_unauthorized_edges_do_not_extend_a_path() {
        for edge in [
            hop(2, 1, 4),
            hop(7, 3, 4),
            hop(2, 3, 6),
            SuccessionLink {
                lineage: [8; 32],
                ..hop(2, 3, 4)
            },
        ] {
            let links = [hop(1, 2, 5), edge];
            assert!(!plan_matches_statement(&root(), [3; 32], &links, ON));
        }
    }

    #[test]
    fn revocation_covers_the_root_and_all_successors() {
        let mut statement = root();
        statement.endorsement.revoked = true;
        for plan in 1..=3 {
            assert!(!plan_matches_statement(
                &statement,
                [plan; 32],
                &[hop(1, 2, 4), hop(2, 3, 5)],
                ON
            ));
        }
    }
}
