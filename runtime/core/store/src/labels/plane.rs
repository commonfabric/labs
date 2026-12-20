//! Durable inputs to grant evaluation and the create-only claim ledger.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use commonfabric_core_kernel::{Atom, FactoredLabel};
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
    pub deadline: Option<crate::TimestampSecs<u64>>,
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

/// Consumed confidentiality scopes grouped by evidence ID.
#[derive(Default, Clone)]
struct ClaimScopes(HashMap<[u8; 32], Vec<FactoredLabel>>);

impl ClaimScopes {
    fn contains(&self, id: &[u8; 32], class: &FactoredLabel) -> bool {
        self.0.get(id).is_some_and(|scopes| {
            scopes
                .iter()
                .any(|scope| scope.confidentiality_equivalent(class))
        })
    }
}

/// A semantic log violation and the field responsible for it.
#[derive(Debug)]
pub(super) enum ReplayError {
    DuplicateGrant,
    InactiveRevocation,
    UnknownClaimClass,
    DuplicateClaim,
}

impl ReplayError {
    pub fn check(&self) -> &'static str {
        match self {
            Self::DuplicateGrant => "duplicate grant ID",
            Self::InactiveRevocation => "revocation refers to an absent or revoked grant",
            Self::UnknownClaimClass => "consumed claim refers to an unknown class",
            Self::DuplicateClaim => "claim already consumed in this class",
        }
    }
}

#[derive(Default, Clone)]
pub(super) struct GrantState {
    pub active: BTreeMap<GrantId, Grant>,
    pub revoked: BTreeSet<GrantId>,
    claims: ClaimScopes,
}

impl GrantState {
    pub fn is_consumed(&self, claim: &ConsumedClaim, class: &FactoredLabel) -> bool {
        self.claims.contains(&claim.id, class)
    }
}

#[derive(Default)]
pub(super) struct GrantDelta {
    grants: BTreeMap<GrantId, Option<Grant>>,
    claims: ClaimScopes,
}

impl GrantDelta {
    /// Replays create-only records against the committed and staged state.
    pub fn stage<'a>(
        &mut self,
        state: &GrantState,
        record: GrantRecord,
        class_shape: impl FnOnce(LabelClassId) -> Option<&'a FactoredLabel>,
    ) -> std::result::Result<(), ReplayError> {
        match record {
            GrantRecord::Grant(grant) => {
                if state.active.contains_key(&grant.id)
                    || state.revoked.contains(&grant.id)
                    || self.grants.contains_key(&grant.id)
                {
                    return Err(ReplayError::DuplicateGrant);
                }
                self.grants.insert(grant.id, Some(grant));
            }
            GrantRecord::Revocation(id) => {
                let active = self
                    .grants
                    .get(&id)
                    .map_or_else(|| state.active.contains_key(&id), Option::is_some);
                if !active {
                    return Err(ReplayError::InactiveRevocation);
                }
                self.grants.insert(id, None);
            }
            GrantRecord::ConsumedClaim(claim) => {
                let class = class_shape(claim.class).ok_or(ReplayError::UnknownClaimClass)?;
                if state.is_consumed(&claim, class) || self.claims.contains(&claim.id, class) {
                    return Err(ReplayError::DuplicateClaim);
                }
                self.claims
                    .0
                    .entry(claim.id)
                    .or_default()
                    .push(class.clone());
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
        for (id, scopes) in self.claims.0 {
            state.claims.0.entry(id).or_default().extend(scopes);
        }
    }
}
