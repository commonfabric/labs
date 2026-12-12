//! Durable inputs to grant evaluation and the create-only claim ledger.

use std::collections::{BTreeMap, BTreeSet};

use commonfabric_core_kernel::Atom;
use serde::{Deserialize, Serialize};

use crate::LabelClassId;

/// Identifies a grant supplied by the trusted policy writer.
pub type GrantId = [u8; 32];

/// A verified grant supplied to storage. The deadline is an input to
/// evaluation at the time of use.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Grant {
    pub id: GrantId,
    pub kind: String,
    pub resource: [u8; 32],
    pub grantee: Atom,
    pub deadline: Option<u64>,
}

/// Identifies a used approval or capability in its confidentiality class.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ConsumedClaim {
    pub class: LabelClassId,
    pub id: [u8; 32],
}

pub(super) enum GrantRecord {
    Grant(Grant),
    Revocation(GrantId),
    ConsumedClaim(ConsumedClaim),
}

#[derive(Default)]
pub(super) struct GrantState {
    pub active: BTreeMap<GrantId, Grant>,
    pub revoked: BTreeSet<GrantId>,
    pub claims: BTreeSet<ConsumedClaim>,
}

#[derive(Default)]
pub(super) struct GrantDelta {
    grants: BTreeMap<GrantId, Option<Grant>>,
    claims: BTreeSet<ConsumedClaim>,
}

impl GrantDelta {
    /// Replays create-only records against the committed and staged state.
    pub fn stage(
        &mut self,
        state: &GrantState,
        record: GrantRecord,
        class_exists: impl FnOnce(LabelClassId) -> bool,
    ) -> std::result::Result<(), &'static str> {
        match record {
            GrantRecord::Grant(grant) => {
                if state.active.contains_key(&grant.id)
                    || state.revoked.contains(&grant.id)
                    || self.grants.contains_key(&grant.id)
                {
                    return Err("duplicate grant ID");
                }
                self.grants.insert(grant.id, Some(grant));
            }
            GrantRecord::Revocation(id) => {
                let active = self
                    .grants
                    .get(&id)
                    .map_or_else(|| state.active.contains_key(&id), Option::is_some);
                if !active {
                    return Err("revocation refers to an absent or revoked grant");
                }
                self.grants.insert(id, None);
            }
            GrantRecord::ConsumedClaim(claim) => {
                if !class_exists(claim.class) {
                    return Err("consumed claim refers to an unknown class");
                }
                if state.claims.contains(&claim) || !self.claims.insert(claim) {
                    return Err("claim already consumed in this class");
                }
            }
        }
        Ok(())
    }

    /// Publishes the changes represented by the log records.
    pub fn apply(self, state: &mut GrantState) {
        for (id, grant) in self.grants {
            if let Some(grant) = grant {
                state.active.insert(id, grant);
            } else {
                state.active.remove(&id);
                state.revoked.insert(id);
            }
        }
        state.claims.extend(self.claims);
    }
}
