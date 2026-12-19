//! LIFE-60. Both checks in the migration engine use the authority of the
//! staged event. Only the executor constructs an actor with a follow proof.

use super::*;

#[path = "../migration.rs"]
mod migration;
pub(super) use migration::UpgradeEngine;

/// The first field is the principal recorded on private migration batches.
#[derive(Clone, Copy)]
pub(super) struct Actor<'a>(
    pub(super) [u8; 32],
    pub(super) Option<&'a follow::Admission>,
);

fn can_upgrade_plan(
    members: &Members,
    actor: Actor<'_>,
    space: [u8; 32],
    lineage: LineageId,
    candidate: &VerifiedPlan<'_>,
) -> bool {
    match actor.1 {
        None => super::can_upgrade_plan(members, PrincipalId(actor.0), space, lineage, candidate),
        Some(proof) => {
            proof.automatic()
                && proof.actor().0 == actor.0
                && proof.space() == space
                && proof.follow().target.lineage == lineage.0
                && candidate.header.lineage == lineage
                && proof.plan() == candidate.hash()
        }
    }
}
