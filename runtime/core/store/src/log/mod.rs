//! Records replay inputs and the prior row values needed to rewind a batch.

#![forbid(unsafe_code)]

pub(crate) mod arguments;
mod codec;
mod history;

use std::collections::BTreeMap;

use commonfabric_core_ir::plan::{LineageId, RelationId};
use serde::{Deserialize, Serialize};

use crate::{
    LabelClassId,
    binding::{ReferenceLabels, Row, RowLabels},
    schema::{
        Index, RelationKey, Value,
        key::Kind,
        outcome::{Detail, Disposition, Limit, Outcome, Reason, ReasonClass},
    },
};

pub use codec::CodecError;
pub(crate) use history::rebuild_with_senders;
pub use history::{
    RebuiltState, RenderState, batch_time, history_floor, read_batch, rebuild_at_batch,
    rebuild_at_positions, rebuild_render, trim_batch_log,
};

/// The identity and positions assigned to a committed batch.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Header {
    pub batch: u64,
    pub generation: u64,
    pub space_position: u64,
    /// Positions of all partitions, including zero. Older records hold only touched partitions.
    pub partition_positions: BTreeMap<u32, u64>,
    pub coarse_time_ms: i64,
}

/// An authority-confirmed remote position used by a freshness fence.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RemoteBasisEntry {
    #[serde(with = "serde_bytes")]
    pub space_id: [u8; 32],
    pub generation: u64,
    pub position: u64,
}

/// One input value with the durable class of its label.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct LoggedArgument {
    #[serde(with = "serde_bytes")]
    pub value: Vec<u8>,
    pub label: LabelClassId,
}

/// The recorded reason an event's overlay was discarded.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum RefusalReason {
    Denied(Reason),
    Fault,
    Undisclosed,
    /// The physical WAL frame guard rolled back the event (STORE-83).
    CommitPages,
}

impl RefusalReason {
    pub fn class(class: ReasonClass) -> Self {
        Self::Denied(Reason::new(class))
    }

    /// Converts a refusal without an invocation's observation label.
    pub fn disposition(self) -> Disposition {
        match self {
            Self::Denied(reason) => Disposition::Refused { reason },
            Self::CommitPages => Disposition::Refused {
                reason: Reason::new(ReasonClass::Budget),
            },
            Self::Fault => Disposition::Fault,
            Self::Undisclosed => Disposition::Undisclosed,
        }
    }
}

/// The durable result returned for an event, including a redelivery.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum EventOutcome {
    Accepted(#[serde(with = "serde_bytes")] Vec<u8>),
    Refused(RefusalReason),
    /// The decision to apply writes is private when the disposition is undisclosed.
    Invocation {
        receipt: Box<Outcome>,
        applied: bool,
    },
}

impl EventOutcome {
    /// Keep the shape across retries. The delivering session assigns the ID.
    pub fn record_observation(&mut self, label: Option<commonfabric_core_kernel::Label>) {
        if let Self::Invocation { receipt, .. } = self {
            receipt.observation = label
                .map(|label| Box::new(crate::schema::outcome::ObservationLabel { id: 0, label }));
        }
    }

    pub fn applied(&self) -> bool {
        match self {
            Self::Accepted(_) => true,
            Self::Refused(_) => false,
            Self::Invocation { receipt, applied } => match receipt.disposition {
                Disposition::Committed { .. } => true,
                Disposition::Undisclosed => *applied,
                _ => false,
            },
        }
    }

    /// Replaces a provisional decision after a failed commit check.
    pub fn refuse(&mut self, reason: RefusalReason) {
        if let Self::Invocation { receipt, applied } = self {
            *applied = false;
            if !matches!(receipt.disposition, Disposition::Undisclosed) {
                // CALL-29. The bound depends on the handler's reads. Without
                // an observation label only the budget class can be released.
                if reason == RefusalReason::CommitPages && receipt.observation.is_some() {
                    receipt.disposition = Disposition::Refused {
                        reason: Reason::detailed(Detail::Limit {
                            limit: Limit::CommitPages,
                            value: crate::binding::COMMIT_PAGES as u64,
                        }),
                    };
                } else {
                    receipt.observation = None;
                    receipt.disposition = reason.disposition();
                }
            }
        } else {
            *self = Self::Refused(reason);
        }
    }
}

/// Inputs to the original execution, with its durable verdict.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct LoggedEvent {
    pub ingress: u64,
    #[serde(with = "serde_bytes")]
    pub principal: [u8; 32],
    #[serde(with = "serde_bytes")]
    pub target: Vec<u8>,
    #[serde(with = "serde_bytes")]
    pub plan_hash: [u8; 32],
    pub arguments: Vec<LoggedArgument>,
    #[serde(with = "serde_bytes")]
    pub evidence: Option<Vec<u8>>,
    pub admitted_at_ms: i64,
    #[serde(with = "serde_bytes")]
    pub random_seed: [u8; 32],
    pub outcome: EventOutcome,
    /// The signing key is shared across acting principals in this space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signer_id: Option<u64>,
    #[serde(default, with = "serde_bytes", skip_serializing_if = "Option::is_none")]
    pub signature: Option<Vec<u8>>,
}

/// The portion of a row restored even when none of its field values changed.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RowHeader {
    pub partition: u32,
    #[serde(with = "serde_bytes")]
    pub owner: [u8; 32],
    #[serde(with = "serde_bytes")]
    pub issuer: Option<[u8; 32]>,
    #[serde(with = "RowLabelsWire")]
    pub labels: RowLabels,
    pub expiry: Option<crate::TimestampSecs<i64>>,
    pub version: i64,
    #[serde(with = "serde_bytes")]
    pub occurrence: Option<Vec<u8>>,
}

/// The value type to reconstruct from external bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum BlobKind {
    Text,
    Bytes,
    Compound,
    Opaque,
}

impl BlobKind {
    fn of(value: &Value) -> Option<Self> {
        match value {
            Value::Text(_) => Some(Self::Text),
            Value::Bytes(_) => Some(Self::Bytes),
            Value::Record(_)
            | Value::Union(..)
            | Value::Array(_)
            | Value::Vector(_)
            | Value::Blob(_) => Some(Self::Compound),
            Value::Opaque(_) => Some(Self::Opaque),
            _ => None,
        }
    }

    fn encoding(self) -> Kind {
        match self {
            Self::Text => Kind::Text,
            Self::Bytes => Kind::Bytes,
            Self::Compound => Kind::Compound,
            Self::Opaque => Kind::Opaque,
        }
    }
}

/// The state of one field slot before the batch.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum PriorFieldValue {
    Absent,
    Inline(Value),
    BlobHash {
        kind: BlobKind,
        #[serde(with = "serde_bytes")]
        hash: [u8; 32],
    },
}

/// The prior row's header, labels, and each field whose value changed.
/// On deletion, the changed fields contain the complete prior value map.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct PriorRow {
    pub prior_header: RowHeader,
    pub changed_fields: BTreeMap<u32, PriorFieldValue>,
    pub prior_field_labels: BTreeMap<u32, LabelClassId>,
    #[serde(with = "codec::reference_labels")]
    pub prior_reference_labels: BTreeMap<u32, ReferenceLabels>,
    #[serde(with = "codec::visibility")]
    pub prior_visibility: BTreeMap<Index, LabelClassId>,
}

/// Whether the row existed when the batch began.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum PriorRowState {
    Absent,
    Existed(Box<PriorRow>),
}

/// A row lifetime boundary that changes the sender charged for the key.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SenderChange {
    pub before: Option<crate::schema::admin::PrincipalId>,
    pub after: Option<crate::schema::admin::PrincipalId>,
}

/// One reversal entry, keyed by a relation and row identifier.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct PriorRowChange {
    #[serde(with = "RelationWire")]
    pub relation: RelationKey,
    #[serde(with = "serde_bytes")]
    pub id: [u8; 32],
    pub prior: PriorRowState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender: Option<SenderChange>,
}

/// A durable change to the policy or authority plane. The owning plane
/// supplies the encoded records and stable grant or claim identifiers.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum PlaneRecord {
    Policy {
        id: u64,
        #[serde(with = "serde_bytes")]
        record: Vec<u8>,
    },
    Grant {
        #[serde(with = "serde_bytes")]
        id: [u8; 32],
        #[serde(with = "serde_bytes")]
        record: Vec<u8>,
    },
    Revocation {
        #[serde(with = "serde_bytes")]
        grant: [u8; 32],
        #[serde(with = "serde_bytes")]
        record: Vec<u8>,
    },
    ConsumedClaim {
        #[serde(with = "serde_bytes")]
        claim: [u8; 32],
    },
    Text {
        #[serde(with = "serde_bytes")]
        record: Vec<u8>,
    },
    Space {
        #[serde(with = "serde_bytes")]
        record: Vec<u8>,
        digest: [u8; 32],
    },
    ExternalInstance {
        #[serde(with = "serde_bytes")]
        space: [u8; 32],
        #[serde(with = "serde_bytes")]
        instance: [u8; 32],
    },
}

/// The sole history record for a commit (STORE-31).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct BatchRecord {
    pub header: Header,
    /// Sorted by space identifier, with one basis per remote space.
    pub remote_basis: Vec<RemoteBasisEntry>,
    /// Sorted by ingress identifier.
    pub events: Vec<LoggedEvent>,
    /// Sorted by relation and row identifier, with one entry per changed row.
    pub prior_rows: Vec<PriorRowChange>,
    pub plane_records: Vec<PlaneRecord>,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "RelationKey")]
pub(crate) struct RelationWire {
    #[serde(with = "serde_bytes")]
    #[serde(getter = "relation_lineage")]
    lineage: [u8; 32],
    #[serde(getter = "relation_id")]
    relation: u32,
}

fn relation_lineage(key: &RelationKey) -> [u8; 32] {
    key.lineage.0
}

fn relation_id(key: &RelationKey) -> u32 {
    key.relation.0
}

impl From<RelationWire> for RelationKey {
    fn from(key: RelationWire) -> Self {
        Self {
            lineage: LineageId(key.lineage),
            relation: RelationId(key.relation),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "RowLabels")]
struct RowLabelsWire {
    declared: LabelClassId,
    derived: LabelClassId,
    integrity: LabelClassId,
    existence: LabelClassId,
    link: LabelClassId,
}

/// The row reconstructed from its prior header and the restored field slots.
fn restore_row(id: [u8; 32], prior: PriorRow, fields: BTreeMap<u32, Value>) -> Row {
    let header = prior.prior_header;
    Row {
        id,
        partition: header.partition,
        owner: header.owner,
        issuer: header.issuer,
        labels: header.labels,
        expiry: header.expiry,
        version: header.version,
        occurrence: header.occurrence,
        fields,
        field_labels: prior.prior_field_labels,
        reference_labels: prior.prior_reference_labels,
        visibility: prior.prior_visibility,
    }
}

pub(crate) use codec::visibility::encode_index;
pub(crate) use history::{
    apply, capture, check_replay_plans, head_batch, meta, purge_deferred, read_batch_header,
    sql_position, trim_one,
};
