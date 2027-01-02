//! Deterministic inputs and transactional effects of one full-plan run.

use std::{collections::BTreeMap, rc::Rc};

use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_kernel::{Clearance, Recipient, TimedLabel};
use commonfabric_core_oplib::Fuel;

use super::{Datum, RowKey, RunFault};

/// A materialized row with a separate existence label and labeled absent slots.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Row {
    pub existence: TimedLabel,
    pub fields: BTreeMap<FieldId, Datum>,
}

/// Installed repeatable sink and the labels governing each derived request.
#[derive(Clone)]
pub struct EmbeddingBinding {
    pub model: [u8; 32],
    pub dimension: usize,
    pub recipient: Recipient,

    /// What an answer of the service carries as evidence.
    pub response: TimedLabel,
}

impl EmbeddingBinding {
    /// Checks the response against the binding that identified the request.
    pub(super) fn accepts(&self, origin: &VectorOrigin, components: &[Component]) -> bool {
        matches!(origin, VectorOrigin::Model { digest } if *digest == self.model)
            && components.len() == self.dimension
    }
}

/// Authenticated inputs shared by function calls in one event.
#[derive(Clone, Default)]
pub struct World {
    pub embeddings: BTreeMap<String, EmbeddingBinding>,
    pub rows: BTreeMap<RowKey, Row>,
    /// Authenticated value bindings, including arrays supplied to query inputs.
    pub inputs: BTreeMap<InputId, Datum>,
    pub tombstones: BTreeMap<RowKey, TimedLabel>,
    /// Declared existence labels of the relations.
    pub existence: BTreeMap<RelationId, TimedLabel>,
    /// Authenticated bounds on row and tombstone existence, including rows that
    /// could be present in a different snapshot. A mixed-label relation must
    /// supply a bound here or through its membership write ceiling.
    pub existence_ceilings: BTreeMap<RelationId, TimedLabel>,
    /// The declared labels of rows and fields without the clauses that name the
    /// acting person, where different people can write. They apply where the store
    /// says whose the row or the value is (LABEL-72).
    pub common_labels: BTreeMap<(RelationId, Option<FieldId>), TimedLabel>,
    /// Stored occurrence order where it differs from row-identifier order.
    pub row_order: BTreeMap<RowKey, (u64, TimedLabel)>,
    /// Order positions named by authenticated query cursors.
    /// The cursor value's label covers the saved order, including upstream keys.
    pub cursors: BTreeMap<Bytes, QueryCursor>,
    /// Authenticated non-caller parameters for queries in this snapshot.
    pub query_parameters: BTreeMap<(QueryId, ParameterId), Datum>,
    pub policies: BTreeMap<PolicyId, TimedLabel>,
    pub field_labels: BTreeMap<(RelationId, FieldId), TimedLabel>,
    pub context: BTreeMap<ContextValue, Datum>,
    pub reasons: BTreeMap<ParameterId, Datum>,
    pub destinations: BTreeMap<Destination, WritePolicy>,

    /// Who learns what the service of an effect receives.
    pub services: BTreeMap<EffectId, Recipient>,
    pub integrity: BTreeMap<PolicyId, Clearance>,
}

/// The explicit fields and complete upstream order saved at a window cursor.
#[derive(Clone)]
pub struct QueryCursor {
    pub fields: BTreeMap<FieldId, Datum>,
    pub input_order: Rc<QueryOrder>,
    pub id: Id,
}

/// The stable order position produced by an upstream query operator.
#[derive(Clone)]
pub enum QueryOrder {
    Scan {
        occurrence: Option<u64>,
        id: Id,
    },
    Ordinal(u64),
    Identity(Id),
    Field {
        value: Datum,
        direction: Direction,
    },
    Tuple {
        keys: Vec<Rc<QueryOrder>>,
        direction: Direction,
    },
}

/// The policy checked at a commit boundary for one destination.
#[derive(Clone)]
pub struct WritePolicy {
    pub ceiling: TimedLabel,
    pub integrity: Option<Clearance>,
}

/// A destination selected by the operation and the resolved reference.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Destination {
    Field(RelationId, FieldId),
    Membership(RelationId),
    Handler(HandlerId),
    Effect(EffectId),
    Space,
    Member(InterfaceId, VerbId),
    Verb(commonfabric_core_ir::identity::Id),
    Collection(commonfabric_core_ir::identity::Id),
    Instance(SubPlanUseId),
}

/// A staged handler operation. The host receives these only as an atomic batch.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Change {
    Set(RowKey, FieldId, Datum),
    Create(RowKey, Row),
    Remove(RowKey),
    MoveAfter(RowKey, RowKey),
    Send(HandlerId, Datum),
    Enqueue(EffectId, Datum),
    Space(SpaceAction, Option<Datum>),
    SendMember(Datum, InterfaceId, VerbId, Datum),
    SendVerb(Datum, Datum),
    Collection(CollectionEdit),
    CreateInstance { target: Datum, instance: Datum },
}

impl Change {
    /// Replays in event order, retaining removed anchors until all moves have resolved.
    pub(super) fn reorder(&self, keys: &mut Vec<RowKey>) {
        match self {
            Self::Create(key, _) => keys.push(key.clone()),
            Self::MoveAfter(key, anchor) => {
                let index = keys.iter().position(|k| k == key).expect("live row");
                let row = keys.remove(index);
                let at = keys.iter().position(|k| k == anchor).expect("live anchor");
                keys.insert(at + 1, row);
            }
            _ => {}
        }
    }

    /// Returns the boundary values whose publication depends on admission.
    pub(super) fn payloads(&mut self) -> Vec<&mut Datum> {
        match self {
            Self::Set(_, _, value) | Self::Send(_, value) | Self::Enqueue(_, value) => vec![value],
            Self::Space(_, subject) => subject.iter_mut().collect(),
            Self::SendMember(target, _, _, value)
            | Self::SendVerb(target, value)
            | Self::CreateInstance {
                target,
                instance: value,
            } => vec![target, value],
            Self::Collection(edit) => match edit {
                CollectionEdit::Append {
                    collection,
                    value,
                    occurrence,
                } => vec![collection, value, occurrence],
                CollectionEdit::Insert {
                    collection,
                    value,
                    before,
                    occurrence,
                } => vec![collection, value, before, occurrence],
                CollectionEdit::Move {
                    collection,
                    occurrence,
                    before,
                } => {
                    let mut values = vec![collection, occurrence];
                    values.extend(before.as_mut());
                    values
                }
                CollectionEdit::Remove {
                    collection,
                    occurrence,
                } => vec![collection, occurrence],
            },
            Self::MoveAfter(..) | Self::Create(..) | Self::Remove(..) => Vec::new(),
        }
    }
}

/// A collection edit supplied to subsequent reads as part of the overlay.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CollectionEdit {
    Append {
        collection: Datum,
        value: Datum,
        occurrence: Datum,
    },
    Insert {
        collection: Datum,
        value: Datum,
        before: Datum,
        occurrence: Datum,
    },
    Move {
        collection: Datum,
        occurrence: Datum,
        before: Option<Datum>,
    },
    Remove {
        collection: Datum,
        occurrence: Datum,
    },
}

/// A read of a host-owned binding, index, output, or collection.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Read {
    /// Returns Undefined while pending, Text on failure or a model vector on success.
    Embedding {
        sink: String,
        model: [u8; 32],
        dimension: usize,
        text: Datum,
    },
    QueryRef(Datum, Vec<Datum>, Cardinality),
    TextSearch(QueryId, Vec<Datum>),
    Nearest(QueryId, Vec<Datum>),
    Collection(Datum),
    CollectionPoint(Datum, Datum),
    Output(Datum, Cardinality),
}

/// Host-owned reads include shape labels and the labels of all contributors.
///
/// A refusal carries a labeled observation, including when no matching row
/// exists. Work is charged against the current run's budget before it occurs.
pub trait SnapshotReader {
    fn read(
        &self,
        request: Read,
        world: &World,
        staged: &[Staged],
        fuel: &mut Fuel,
    ) -> Result<ReadValue, ReadFault>;
}

/// The result shape and the separate label of the work needed to produce it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReadValue {
    pub value: Datum,
    pub work_label: TimedLabel,
}

/// The label on a relational refusal or failure.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReadFault {
    pub fault: RunFault,
    pub label: TimedLabel,
}

/// A staged operation, its destination, and its instruction site.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Staged {
    pub change: Change,
    pub destination: Destination,
    pub site: InstructionSite,

    /// Operation label joined with the admission observation at commit. For
    /// [`Change::Set`], the value label carries the integrity checked against
    /// the write-side floor.
    pub label: TimedLabel,
}

impl RowKey {
    /// Lower bound for all keys of a relation in snapshot and overlay maps.
    pub(super) fn start(relation: RelationId) -> Self {
        Self {
            relation,
            id: "cfrow1:0000000000000000000000000000000000000000000000000000000000000000"
                .parse()
                .expect("zero row ID"),
        }
    }
}

impl World {
    /// Resolves occurrence order with row identity as the final tie breaker.
    pub(super) fn ordered_keys(&self, relation: RelationId) -> Vec<RowKey> {
        let mut keys: Vec<_> = self
            .rows
            .range(RowKey::start(relation)..)
            .take_while(|(key, _)| key.relation == relation)
            .map(|(key, _)| key.clone())
            .collect();
        keys.sort_by_key(|k| {
            self.row_order
                .get(k)
                .map_or((true, 0), |(position, _)| (false, *position))
        });
        keys
    }
}

impl super::Run {
    /// Applies the committed row overlay to the next event's snapshot.
    /// Other changes remain observations for the host to deliver.
    pub fn apply_rows(&self, world: &mut World) {
        let mut sequences = BTreeMap::new();
        for entry in &self.changes {
            if let Change::Create(key, _) | Change::MoveAfter(key, _) = &entry.change {
                let (keys, label, moved) = sequences
                    .entry(key.relation)
                    .or_insert_with(|| (world.ordered_keys(key.relation), &entry.label, false));
                entry.change.reorder(keys);
                *label = &entry.label;
                *moved |= matches!(entry.change, Change::MoveAfter(..));
            }
        }
        for entry in &self.changes {
            match &entry.change {
                Change::Create(key, row) => {
                    world.rows.insert(key.clone(), row.clone());
                    world.tombstones.remove(key);
                }
                Change::Set(key, field, value) => {
                    if let Some(row) = world.rows.get_mut(key) {
                        row.fields.insert(*field, value.clone());
                    }
                }
                Change::Remove(key) => {
                    world.rows.remove(key);
                    world.row_order.remove(key);
                    world.tombstones.insert(key.clone(), entry.label.clone());
                }
                _ => {}
            }
        }
        for (keys, label, moved) in sequences.into_values() {
            for (index, key) in keys.into_iter().enumerate() {
                if world.rows.contains_key(&key) {
                    world
                        .row_order
                        .entry(key)
                        .and_modify(|(position, prior)| {
                            *position = index as u64;
                            if moved {
                                *prior = label.clone();
                            }
                        })
                        .or_insert((index as u64, label.clone()));
                }
            }
        }
    }
}
