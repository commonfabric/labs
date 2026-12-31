//! Records replay inputs and the prior row values needed to rewind a batch.

#![forbid(unsafe_code)]

pub(crate) mod arguments;
mod codec;
mod history;
mod rights;
pub use rights::LaterRights;

use std::collections::BTreeMap;

use commonfabric_core_ir::plan::{LineageId, RelationId};
use serde::{Deserialize, Serialize};

use crate::{
    LabelClassId,
    binding::{ReferenceLabels, Row, RowLabels},
    schema::{
        Index, RelationKey, Value,
        key::Kind,
        outcome::{Disposition, Limit, Outcome, Reason, ReasonClass},
    },
};

pub use codec::CodecError;
pub(crate) use history::rebuild_with_senders;
pub use history::{
    BatchChanges, RebuiltState, RenderState, batch_changes, batch_header, batch_time,
    history_floor, last_time, read_batch, rebuild_at_batch, rebuild_at_positions, rebuild_render,
    trim_batch_log,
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

impl From<ReasonClass> for RefusalReason {
    fn from(class: ReasonClass) -> Self {
        match Reason::from_class(class) {
            Some(reason) => Self::Denied(reason),
            None => {
                eprintln!("Cannot record a label refusal without a kernel decision");
                Self::Fault
            }
        }
    }
}

impl RefusalReason {
    /// Converts a refusal without an invocation's observation label.
    pub fn disposition(self) -> Disposition {
        match self {
            Self::Denied(reason) => Disposition::Refused { reason },
            Self::CommitPages => Disposition::Refused {
                reason: Reason::budget(),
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

    /// Keeps both observations until delivery has checked the current viewer.
    pub fn record_invocation(&mut self, label: Option<crate::schema::outcome::ObservationLabel>) {
        if let Self::Invocation { receipt, .. } = self {
            receipt.observation = label.map(|mut entry| {
                if !matches!(receipt.disposition, Disposition::Committed { .. }) {
                    entry.discard_result();
                }
                Box::new(entry)
            });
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

    /// This outcome with the class of [`ReasonClass::recorded`], if that is
    /// another class than the one that the sender is told.
    pub(crate) fn recorded(&self) -> Option<Self> {
        let class = match self {
            Self::Refused(RefusalReason::Denied(reason)) => reason.class(),
            Self::Invocation { receipt, .. } => match &receipt.disposition {
                Disposition::Refused { reason } => reason.class(),
                _ => return None,
            },
            _ => return None,
        };
        let recorded = class.recorded();
        if recorded == class {
            return None;
        }
        let reason = RefusalReason::Denied(Reason::restored(recorded));
        Some(match self {
            Self::Invocation { receipt, applied } => {
                let mut receipt = receipt.clone();
                receipt.disposition = reason.disposition();
                Self::Invocation {
                    receipt,
                    applied: *applied,
                }
            }
            _ => Self::Refused(reason),
        })
    }

    /// Replaces a provisional decision after a failed commit check.
    pub fn refuse(&mut self, reason: RefusalReason) {
        if let Self::Invocation { receipt, applied } = self {
            *applied = false;
            // Nothing is stored, so no value of the event is lost (CALL-31).
            receipt.not_kept.clear();
            if let Some(held) = &mut receipt.observation {
                held.discard_result();
            }
            if !matches!(receipt.disposition, Disposition::Undisclosed) {
                // CALL-29. The bound depends on the handler's reads. Without
                // an observation label only the budget class can be released.
                if reason == RefusalReason::CommitPages && receipt.observation.is_some() {
                    receipt.disposition = Disposition::Refused {
                        reason: Reason::limited(
                            Limit::CommitPages,
                            crate::binding::COMMIT_PAGES as u64,
                        ),
                    };
                } else {
                    receipt.disposition = reason.disposition();
                }
            }
        } else {
            *self = Self::Refused(reason);
        }
    }
}

/// The label classes of the limits that a session stated with an event. The
/// entry keeps them beside its inputs: the event ran with the labels in
/// [`LoggedEvent::arguments`].
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct LoggedProvenance {
    /// The fact that the event happened.
    pub trigger: LoggedOrigin,
    /// The plan that drew the pressed control, which numbers the columns in
    /// [`LoggedOrigin::from`]. Absent without such a column.
    #[serde(with = "serde_bytes")]
    pub plan: Option<[u8; 32]>,
    /// One entry for each argument, under its number, in ascending order.
    pub arguments: Vec<(u32, LoggedOrigin)>,
    /// One entry for each tab field, in the order in which the event has them.
    pub fields: Vec<LoggedOrigin>,
}

/// The origin of one value of an event, as its session stated it.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct LoggedOrigin {
    /// The stated limits. The class also names the sender as the author if the
    /// person of the session entered every part of the value.
    pub label: LabelClassId,
    /// The earliest deadline of the limits, which the class does not contain.
    pub expires: Option<u64>,
    /// The column of the control's row that holds the same value.
    pub from: Option<u32>,
}

impl LoggedOrigin {
    const BYTES: usize = 4 + 9 + 5;
}

impl LoggedProvenance {
    /// The size that it counts in the batch bound, with fixed-width numbers.
    pub fn byte_len(&self) -> usize {
        33 + 2 * 4
            + (4 + LoggedOrigin::BYTES) * self.arguments.len()
            + LoggedOrigin::BYTES * (1 + self.fields.len())
    }
}

/// Inputs to the original execution, with its durable verdict.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize)]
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
    #[serde(default)]
    pub signer_id: Option<u64>,
    /// The session signature, as the log holds it.
    #[serde(default)]
    pub signature: Option<LoggedSignature>,
    /// What the session stated about the origin of the inputs. A replay keeps
    /// it. An event that runs now has none, because the server that runs after a
    /// rollback has to read its entry.
    #[serde(default)]
    pub provenance: Option<Box<LoggedProvenance>>,
}

/// An entry is an array, so a member is left out only if all after it are
/// absent too. An entry without the later members has the bytes that a build
/// without them wrote.
impl Serialize for LoggedEvent {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        use serde_bytes::{ByteArray, Bytes};
        let later = [
            self.signer_id.is_some(),
            self.signature.is_some(),
            self.provenance.is_some(),
        ];
        let later = later.iter().rposition(|set| *set).map_or(0, |at| at + 1);
        let mut entry = serializer.serialize_struct("LoggedEvent", 9 + later)?;
        entry.serialize_field("ingress", &self.ingress)?;
        entry.serialize_field("principal", &ByteArray::new(self.principal))?;
        entry.serialize_field("target", Bytes::new(&self.target))?;
        entry.serialize_field("plan_hash", &ByteArray::new(self.plan_hash))?;
        entry.serialize_field("arguments", &self.arguments)?;
        entry.serialize_field("evidence", &self.evidence.as_deref().map(Bytes::new))?;
        entry.serialize_field("admitted_at_ms", &self.admitted_at_ms)?;
        entry.serialize_field("random_seed", &ByteArray::new(self.random_seed))?;
        entry.serialize_field("outcome", &self.outcome)?;
        if later > 0 {
            entry.serialize_field("signer_id", &self.signer_id)?;
        }
        if later > 1 {
            entry.serialize_field("signature", &self.signature)?;
        }
        if later > 2 {
            entry.serialize_field("provenance", &self.provenance)?;
        }
        entry.end()
    }
}

/// A session signature as a space's log holds it (STORE-86): a `COSE_Sign1`
/// with a detached payload, which names the algorithm that made it.
///
/// An earlier build logged the signature alone. Such an entry keeps its
/// bytes, so its record reads as the same bytes it was written as, and a
/// replay copies it unchanged. It covers other bytes than a signature made
/// now, so [`LoggedSignature::signature`] returns none for it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LoggedSignature(Vec<u8>);

impl LoggedSignature {
    /// Size of the signature a message carries, which is what a byte budget
    /// for a queued event counts.
    pub const CARRIED_BYTES: usize = commonfabric_core_cose::SIGNATURE_BYTES;

    /// Wraps the signature a session made over the `Sig_structure` of its
    /// statement. Returns none for bytes of another length.
    pub fn new(signature: &[u8]) -> Option<Self> {
        Some(Self(commonfabric_core_cose::sign1(
            signature.try_into().ok()?,
        )))
    }

    /// Returns the signature, or none for an entry of an earlier build.
    pub fn signature(&self) -> Option<&[u8; commonfabric_core_cose::SIGNATURE_BYTES]> {
        commonfabric_core_cose::read_sign1(&self.0)
    }
}

impl Serialize for LoggedSignature {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bytes(&self.0)
    }
}

impl<'de> Deserialize<'de> for LoggedSignature {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let stored = serde_bytes::ByteBuf::deserialize(deserializer)?.into_vec();
        if commonfabric_core_cose::read_sign1(&stored).is_none() {
            if stored.len() != Self::CARRIED_BYTES {
                return Err(D::Error::custom("Invalid logged signature"));
            }
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| {
                eprintln!(
                    "warning: a space's log holds signatures that an earlier build wrote \
                     outside a COSE_Sign1, and they no longer verify"
                );
            });
        }
        Ok(Self(stored))
    }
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
    /// Member position just before a handler wrote the member relation.
    Membership { previous: u64 },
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
    apply, capture, check_replay_plans, decode_meta, head_batch, meta, purge_deferred,
    read_batch_header, sql_position, trim_one,
};

#[cfg(test)]
mod outcome_tests {
    use super::*;

    #[test]
    fn only_the_disposition_survives_a_late_refusal() {
        use crate::schema::outcome::{ObservationLabel, Shown};
        use commonfabric_core_kernel::{Atom, Label};
        let private = Label {
            confidentiality: vec![vec![Atom::User("ada".into())]],
            ..Label::default()
        };
        let mut repeated = ObservationLabel {
            id: 0,
            label: private.clone(),
        };
        repeated.with_result(&private);
        assert_eq!(repeated.id, 0);
        assert_eq!(repeated.label, private);
        let mut held = ObservationLabel {
            id: 0,
            label: Label::default(),
        };
        held.with_result(&private);
        // Rollback readers still see two fields, with every result limit.
        let encoded = rmp_serde::to_vec(&held).unwrap();
        let (_, full): (u32, Label) = rmp_serde::from_slice(&encoded).unwrap();
        assert_eq!(full, private);
        let old = rmp_serde::to_vec(&(0u32, &private)).unwrap();
        assert_eq!(
            rmp_serde::from_slice::<ObservationLabel>(&old)
                .unwrap()
                .disposition_label(),
            None
        );
        let mut outcome = EventOutcome::Invocation {
            receipt: Box::new(Outcome {
                event: None,
                request: None,
                generation: 0,
                disposition: Disposition::Committed {
                    positions: Default::default(),
                    result: Shown::Value(Value::Unit),
                    minted: vec![],
                },
                not_kept: vec![],
                observation: None,
            }),
            applied: true,
        };
        outcome.record_invocation(Some(held.clone()));
        let EventOutcome::Invocation { receipt, .. } = &outcome else {
            unreachable!()
        };
        assert_eq!(receipt.observation.as_deref(), Some(&held));
        for reason in [RefusalReason::CommitPages, RefusalReason::Fault] {
            let mut retry = EventOutcome::decode(&outcome.encode().unwrap()).unwrap();
            retry.refuse(reason);
            let EventOutcome::Invocation { receipt, .. } = retry else {
                unreachable!()
            };
            let shown = receipt.observation.unwrap();
            assert_eq!(shown.id, 0);
            assert_eq!(shown.label, Label::default());
        }
    }

    #[test]
    fn a_role_refusal_recorded_before_the_observation_keeps_only_the_decision_label() {
        use crate::schema::{Role, outcome::ObservationLabel};
        use commonfabric_core_kernel::{Atom, Label};

        let decision = Label {
            confidentiality: vec![vec![Atom::User("ada".into())]],
            ..Label::default()
        };
        let mut held = ObservationLabel {
            id: 0,
            label: decision.clone(),
        };
        held.with_result(&Label {
            confidentiality: vec![vec![Atom::User("bob".into())]],
            ..Label::default()
        });
        let class = ReasonClass::missing_role(Some(Role::Reader), Role::Writer);
        assert_eq!(class.case(), Some("writer"));
        for role in [None, Some(Role::Sender)] {
            assert_eq!(
                ReasonClass::missing_role(role, Role::Writer),
                ReasonClass::NotFound
            );
        }
        let mut outcome = EventOutcome::Invocation {
            receipt: Box::new(Outcome {
                event: None,
                request: None,
                generation: 0,
                disposition: RefusalReason::from(class).disposition(),
                not_kept: vec![],
                observation: None,
            }),
            applied: false,
        };
        outcome.record_invocation(Some(held));
        let recorded = outcome.recorded().unwrap();
        for (entry, expected) in [(outcome, class), (recorded, ReasonClass::Label)] {
            let EventOutcome::Invocation { receipt, applied } = entry else {
                unreachable!()
            };
            assert!(!applied);
            let Disposition::Refused { reason } = receipt.disposition else {
                panic!("Expected a refusal");
            };
            assert_eq!(reason.class(), expected);
            assert!(reason.detail().is_none());
            let shown = receipt.observation.unwrap();
            assert_eq!(shown.id, 0);
            assert_eq!(shown.label, decision);
        }
    }

    #[test]
    fn a_refused_commit_does_not_say_that_a_value_is_not_kept() {
        let mut outcome = EventOutcome::Invocation {
            receipt: Box::new(crate::schema::outcome::Outcome {
                event: None,
                request: None,
                generation: 0,
                disposition: Disposition::Committed {
                    positions: Default::default(),
                    result: crate::schema::outcome::Shown::Withheld,
                    minted: vec![],
                },
                not_kept: vec![crate::schema::outcome::NotKept::Unnamed],
                observation: None,
            }),
            applied: true,
        };
        outcome.refuse(RefusalReason::CommitPages);
        let EventOutcome::Invocation { receipt, applied } = outcome else {
            unreachable!()
        };
        assert!(!applied && receipt.not_kept.is_empty());
        assert!(matches!(receipt.disposition, Disposition::Refused { .. }));
    }
}

#[cfg(test)]
mod logged_signature_tests {
    use super::*;

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Entry {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        signature: Option<LoggedSignature>,
    }

    /// An entry as an earlier build wrote it, with the signature alone.
    fn earlier() -> Vec<u8> {
        #[derive(Serialize)]
        struct Earlier {
            #[serde(with = "serde_bytes")]
            signature: Option<Vec<u8>>,
        }
        rmp_serde::to_vec(&Earlier {
            signature: Some(vec![7; 3309]),
        })
        .unwrap()
    }

    #[test]
    fn writes_a_signature_as_a_cose_sign1_and_reads_the_signature_back() {
        let entry = Entry {
            signature: LoggedSignature::new(&[7; 3309]),
        };
        let stored = rmp_serde::to_vec(&entry).unwrap();
        // One array member: a byte string of 3,321 bytes.
        assert_eq!(stored[..4], [0x91, 0xc5, 0x0c, 0xf9]);
        assert_eq!(
            stored[4..16],
            [
                0xd2, 0x84, 0x44, 0xa1, 0x01, 0x38, 0x30, 0xa0, 0xf6, 0x59, 0x0c, 0xed
            ]
        );
        assert_eq!(stored[16..], [7; 3309]);
        let read: Entry = rmp_serde::from_slice(&stored).unwrap();
        assert_eq!(read, entry);
        assert_eq!(read.signature.unwrap().signature(), Some(&[7; 3309]));
    }

    #[test]
    fn wraps_no_signature_of_another_length() {
        assert_eq!(LoggedSignature::new(&[7; 3308]), None);
        assert_eq!(LoggedSignature::new(&[]), None);
    }

    #[test]
    fn writes_back_the_bytes_of_a_signature_that_an_earlier_build_logged_alone() {
        let stored = earlier();
        let read: Entry = rmp_serde::from_slice(&stored).unwrap();
        // The entry holds no signature that verifies now, and its record
        // reads as the bytes it was written as.
        assert_eq!(read.signature.as_ref().unwrap().signature(), None);
        assert_eq!(rmp_serde::to_vec(&read).unwrap(), stored);
    }

    #[test]
    fn reads_no_other_bytes_as_a_signature() {
        #[derive(Serialize)]
        struct Other {
            #[serde(with = "serde_bytes")]
            signature: Option<Vec<u8>>,
        }
        for len in [0, 3308, 3310, 3321] {
            let stored = rmp_serde::to_vec(&Other {
                signature: Some(vec![7; len]),
            })
            .unwrap();
            assert!(rmp_serde::from_slice::<Entry>(&stored).is_err(), "{len}");
        }
    }

    #[test]
    fn reads_an_entry_with_no_signature() {
        let stored = rmp_serde::to_vec(&Entry { signature: None }).unwrap();
        assert_eq!(
            rmp_serde::from_slice::<Entry>(&stored).unwrap(),
            Entry { signature: None }
        );
    }
}

#[cfg(test)]
mod logged_event_tests {
    use super::*;

    fn event() -> LoggedEvent {
        LoggedEvent {
            ingress: 3,
            principal: [1; 32],
            target: vec![2; 36],
            plan_hash: [3; 32],
            arguments: vec![LoggedArgument {
                value: vec![4, 5],
                label: 6,
            }],
            evidence: Some(vec![7]),
            admitted_at_ms: 8,
            random_seed: [9; 32],
            outcome: EventOutcome::Accepted(vec![10]),
            signer_id: None,
            signature: None,
            provenance: None,
        }
    }

    fn stated() -> Option<Box<LoggedProvenance>> {
        Some(Box::new(LoggedProvenance {
            trigger: LoggedOrigin {
                label: 11,
                ..Default::default()
            },
            plan: Some([12; 32]),
            arguments: vec![(
                13,
                LoggedOrigin {
                    label: 14,
                    expires: Some(15),
                    from: Some(16),
                },
            )],
            fields: vec![LoggedOrigin::default()],
        }))
    }

    #[test]
    fn reads_what_a_session_stated_with_and_without_a_signature() {
        for signer_id in [None, Some(1)] {
            for signature in [None, LoggedSignature::new(&[7; 3309])] {
                for provenance in [None, stated()] {
                    let entry = LoggedEvent {
                        signer_id,
                        signature: signature.clone(),
                        provenance,
                        ..event()
                    };
                    let stored = rmp_serde::to_vec(&entry).unwrap();
                    assert_eq!(
                        rmp_serde::from_slice::<LoggedEvent>(&stored).unwrap(),
                        entry
                    );
                }
            }
        }
    }

    #[test]
    fn keeps_the_bytes_of_an_entry_without_a_statement() {
        /// An entry as a build without statements wrote it.
        #[derive(Serialize)]
        struct Earlier {
            ingress: u64,
            #[serde(with = "serde_bytes")]
            principal: [u8; 32],
            #[serde(with = "serde_bytes")]
            target: Vec<u8>,
            #[serde(with = "serde_bytes")]
            plan_hash: [u8; 32],
            arguments: Vec<LoggedArgument>,
            #[serde(with = "serde_bytes")]
            evidence: Option<Vec<u8>>,
            admitted_at_ms: i64,
            #[serde(with = "serde_bytes")]
            random_seed: [u8; 32],
            outcome: EventOutcome,
            #[serde(skip_serializing_if = "Option::is_none")]
            signer_id: Option<u64>,
            #[serde(skip_serializing_if = "Option::is_none")]
            signature: Option<LoggedSignature>,
        }
        for (signer_id, signature) in [
            (None, None),
            (Some(1), None),
            (Some(1), LoggedSignature::new(&[7; 3309])),
        ] {
            let entry = LoggedEvent {
                signer_id,
                signature,
                ..event()
            };
            let earlier = Earlier {
                ingress: entry.ingress,
                principal: entry.principal,
                target: entry.target.clone(),
                plan_hash: entry.plan_hash,
                arguments: entry.arguments.clone(),
                evidence: entry.evidence.clone(),
                admitted_at_ms: entry.admitted_at_ms,
                random_seed: entry.random_seed,
                outcome: entry.outcome.clone(),
                signer_id: entry.signer_id,
                signature: entry.signature.clone(),
            };
            assert_eq!(
                rmp_serde::to_vec(&entry).unwrap(),
                rmp_serde::to_vec(&earlier).unwrap()
            );
        }
    }
}
