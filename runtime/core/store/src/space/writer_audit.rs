//! Admission-time writer changes for a single installation (§8.15.12).
//! Keep the record independent of the verifier's current plan encoding.

use crate::binding::{Error, Result};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum WriterChanges {
    V1(Vec<WriterChange>),
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct WriterChange {
    pub relation: u32,
    /// Collection membership has no field.
    pub field: Option<u32>,
    pub before: Vec<WriterGrant>,
    pub after: Vec<WriterGrant>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum WriterGrant {
    Handler(u32),
    Reviewed(u32),
    Paired {
        handler: u32,
        action: String,
        surface: String,
        integrity: Vec<String>,
    },
}

impl WriterChanges {
    pub fn encode(&self) -> Result<Vec<u8>> {
        rmp_serde::to_vec(self).map_err(|_| Error::Format("Cannot encode writer changes"))
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let changes: Self =
            rmp_serde::from_slice(bytes).map_err(|_| Error::Format("Invalid writer changes"))?;
        if changes.encode()? != bytes {
            return Err(Error::Format("Invalid writer change encoding"));
        }
        Ok(changes)
    }
}

/// The save receipt already identifies the sender and successor. A merge
/// can have a different approving owner and a separate delegation.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SaveApproval {
    pub prior: Option<[u8; 32]>,
    pub revision: u64,
    pub provenance: Option<super::Provenance>,
    pub changes: WriterChanges,
}

impl SaveApproval {
    pub fn encode(&self) -> Result<Vec<u8>> {
        rmp_serde::to_vec(self).map_err(|_| Error::Format("Cannot encode save approval"))
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let approval: Self =
            rmp_serde::from_slice(bytes).map_err(|_| Error::Format("Invalid save approval"))?;
        if approval.revision == 0 || approval.encode()? != bytes {
            return Err(Error::Format("Invalid save approval encoding"));
        }
        Ok(approval)
    }
}
