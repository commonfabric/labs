//! Durable inputs to grant evaluation and the create-only claim ledger.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use commonfabric_core_kernel::{Atom, FactoredLabel, Label};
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

/// A claim key projected onto its canonical confidentiality class.
#[derive(Eq, Hash, PartialEq)]
pub(super) struct ClaimKey {
    confidentiality: FactoredLabel,
    id: [u8; 32],
}

impl ClaimKey {
    pub fn new(class: &FactoredLabel, id: [u8; 32]) -> Self {
        let confidentiality = FactoredLabel::new(
            Label {
                confidentiality: class.confidentiality().to_vec(),
                integrity: Vec::new(),
            },
            class.exchange_units().to_vec(),
        )
        .expect("validated class shape");
        Self {
            confidentiality,
            id,
        }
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

#[derive(Default)]
pub(super) struct GrantState {
    pub active: BTreeMap<GrantId, Grant>,
    pub revoked: BTreeSet<GrantId>,
    pub claims: HashSet<ClaimKey>,
}

#[derive(Default)]
pub(super) struct GrantDelta {
    grants: BTreeMap<GrantId, Option<Grant>>,
    claims: HashSet<ClaimKey>,
}

impl GrantDelta {
    /// Replays create-only records against the committed and staged state.
    pub fn stage(
        &mut self,
        state: &GrantState,
        record: GrantRecord,
        claim_key: impl FnOnce(ConsumedClaim) -> Option<ClaimKey>,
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
                let key = claim_key(claim).ok_or(ReplayError::UnknownClaimClass)?;
                if state.claims.contains(&key) || !self.claims.insert(key) {
                    return Err(ReplayError::DuplicateClaim);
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
