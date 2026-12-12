//! Holds committed rows in immutable, independently shared column chunks.

#![forbid(unsafe_code)]

mod columns;
mod order;
mod relation;
mod snapshots;
mod storage;

#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
mod sqlite;

#[cfg(test)]
mod tests;

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    sync::Arc,
};

use crate::{
    LabelClassId,
    schema::{Index, RelationKey, Value, key},
};

pub use columns::FixedChunk;
pub use order::{OrderColumn, OrderKey, OrderedIndex};
pub use relation::RelationImage;
pub use snapshots::{ImageReader, SnapshotAdmission, SnapshotGuard};
pub use storage::{Allocation, MemoryAccounting};

use storage::Map;

/// The number of row slots in each column chunk.
pub const CHUNK_ROWS: usize = 256;

/// The permanent identifier of a row.
pub type RowId = [u8; 32];

/// An array position within one load of a relation.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Slot(pub u32);

/// The full internal position of a space, including all private partitions.
#[derive(Clone, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub struct Positions {
    pub generation: u64,
    pub batch: u64,
    pub space_position: u64,
    pub partitions: BTreeMap<u32, u64>,
}

type Stamp = (u64, u64);

impl Positions {
    fn stamp(&self) -> Stamp {
        (self.generation, self.batch)
    }

    fn check_successor(&self, next: &Self) -> Result<()> {
        let valid_advance =
            |before: u64, after| after == before || Some(after) == before.checked_add(1);
        if self.generation != next.generation
            || self.batch.checked_add(1) != Some(next.batch)
            || !valid_advance(self.space_position, next.space_position)
            || self
                .partitions
                .keys()
                .any(|id| !next.partitions.contains_key(id))
            || next.partitions.iter().any(|(id, &position)| {
                !valid_advance(self.partitions.get(id).copied().unwrap_or(0), position)
            })
        {
            return Err(Error::Format(
                "Positions do not describe the next batch in this generation",
            ));
        }
        Ok(())
    }
}

/// Labels on a row as a whole.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RowLabels {
    pub declared: LabelClassId,
    pub derived: LabelClassId,
    pub integrity: LabelClassId,
    pub existence: LabelClassId,
    pub link: LabelClassId,
}

/// Overrides on a reference's label and integrity.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ReferenceLabels {
    pub link: LabelClassId,
    pub supplier: LabelClassId,
    pub requirement: LabelClassId,
}

/// The portable row representation used at the image's load and delta boundaries.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Row {
    pub id: RowId,
    pub partition: u32,
    pub owner: RowId,
    pub issuer: Option<RowId>,
    pub labels: RowLabels,
    pub expiry: Option<i64>,
    pub version: i64,
    pub occurrence: Option<Vec<u8>>,
    pub fields: BTreeMap<u32, Value>,
    pub field_labels: BTreeMap<u32, LabelClassId>,
    pub reference_labels: BTreeMap<u32, ReferenceLabels>,
    pub visibility: BTreeMap<Index, LabelClassId>,
}

/// The storage kind of a field, with a target relation for row references.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FieldKind {
    Value(key::Kind),
    Ref(RelationKey),
}

impl FieldKind {
    fn kind(self) -> key::Kind {
        match self {
            Self::Value(kind) => kind,
            Self::Ref(_) => key::Kind::Ref,
        }
    }
}

/// Column and ordered-key metadata supplied by the relation's installed plan.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RelationColumnSpec {
    pub fields: BTreeMap<u32, FieldKind>,
    pub indexes: BTreeMap<Index, Vec<OrderKey>>,
}

/// A bounded window in one visibility class approved by the kernel.
pub struct Window<'a> {
    pub index: Index,
    pub class: LabelClassId,
    /// Equality filters on leading keys. An absent value matches absence.
    pub prefix: &'a [Option<Value>],
    pub reverse: bool,
    pub limit: u32,
}

/// One change in a batch. An upsert carries the complete row after the change.
#[derive(Clone, Debug)]
pub enum RowChange {
    Upsert {
        relation: RelationKey,
        row: Box<Row>,
    },
    Delete {
        relation: RelationKey,
        id: RowId,
    },
}

impl RowChange {
    fn relation(&self) -> RelationKey {
        match self {
            Self::Upsert { relation, .. } | Self::Delete { relation, .. } => *relation,
        }
    }

    fn id(&self) -> RowId {
        match self {
            Self::Upsert { row, .. } => row.id,
            Self::Delete { id, .. } => *id,
        }
    }
}

/// The row changes and resulting positions of one sequenced or committed batch.
#[derive(Clone, Debug)]
pub struct DeltaBatch {
    pub positions: Positions,
    pub changes: Vec<RowChange>,
}

/// A row, spec, or position that cannot be represented in the image.
#[derive(Debug, Eq, PartialEq)]
pub enum Error {
    InvalidValue,
    Format(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidValue => key::InvalidKey.fmt(formatter),
            Self::Format(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for Error {}

impl From<key::InvalidKey> for Error {
    fn from(_: key::InvalidKey) -> Self {
        Self::InvalidValue
    }
}

/// The result of an image operation.
pub type Result<T> = std::result::Result<T, Error>;

type Relations = Map<RelationKey, Arc<RelationImage>>;
type Dependents = Map<(RelationKey, Option<(RelationKey, u32)>), ()>;

/// One immutable state of the space's loaded relations.
#[derive(Clone)]
pub struct Root {
    positions: Arc<Positions>,
    relations: Relations,
    dependents: Dependents,
}

impl Root {
    /// The complete position represented by this root.
    pub fn positions(&self) -> &Positions {
        &self.positions
    }

    /// Borrows a loaded relation and records use at the space's current tick.
    pub fn relation(&self, key: RelationKey) -> Option<&RelationImage> {
        let relation = self.relations.get(&key)?;
        relation.touch();
        Some(relation)
    }

    /// Reports this root's bytes for a relation, including its directory nodes.
    pub fn relation_bytes(&self, key: RelationKey) -> usize {
        self.relations.get(&key).map_or(0, |relation| {
            relation.bytes()
                + Relations::node_bytes()
                + relation.ref_fields().count() * Dependents::node_bytes()
        })
    }

    /// Resolves a reference in the same root as its source row.
    pub fn follow_ref(
        &self,
        source_rel: RelationKey,
        source_slot: Slot,
        field: u32,
    ) -> Option<(RelationKey, Slot)> {
        let source = self.relation(source_rel)?;
        source.live_id(source_slot)?;
        let column = source.reference(field)?;
        let reference = column.get(source_slot)?;
        let target = self.relation(column.target)?;
        let slot = reference
            .slot
            .filter(|&slot| target.live_id(slot) == Some(reference.id))
            .or_else(|| target.lookup_slot(&reference.id))?;
        Some((column.target, slot))
    }

    fn relation_mut(&mut self, key: RelationKey) -> &mut RelationImage {
        Arc::make_mut(self.relations.get_mut(&key).expect("Loaded relation"))
    }

    fn apply(&mut self, batch: DeltaBatch) -> Result<()> {
        self.positions.check_successor(&batch.positions)?;
        let mut groups = BTreeMap::<_, Vec<_>>::new();
        for change in batch.changes {
            groups.entry(change.relation()).or_default().push(change);
        }
        let mut targets = BTreeSet::new();
        let mut sources = BTreeSet::new();
        for (key, changes) in groups {
            if self.relations.get(&key).is_none() {
                continue;
            }
            let relation = self.relation_mut(key);
            relation.fork_orders();
            for change in changes {
                let id = change.id();
                let before = relation.lookup_slot(&id);
                relation.apply(&change)?;
                if relation.lookup_slot(&id) != before {
                    targets.insert((key, id));
                }
                if matches!(change, RowChange::Upsert { .. }) {
                    sources.insert((key, id));
                }
            }
        }
        for (key, id) in sources {
            let relation = self.relations.get(&key).expect("Loaded source");
            if let Some(slot) = relation.lookup_slot(&id) {
                let fields: Vec<_> = relation.ref_fields().map(|(field, _)| field).collect();
                for field in fields {
                    self.bind_reference(key, field, slot);
                }
            }
        }
        for (key, id) in targets {
            self.rebind_target(key, Some(id));
        }
        self.positions = Arc::new(batch.positions);
        Ok(())
    }

    fn bind_reference(&mut self, source: RelationKey, field: u32, slot: Slot) {
        let column = self
            .relations
            .get(&source)
            .and_then(|image| image.reference(field))
            .expect("Declared reference column");
        if let Some(reference) = column.get(slot) {
            let target = self
                .relations
                .get(&column.target)
                .and_then(|image| image.lookup_slot(&reference.id));
            if target != reference.slot {
                self.relation_mut(source)
                    .resolve_reference(field, slot, target);
            }
        }
    }

    fn rebind_target(&mut self, target: RelationKey, id: Option<RowId>) {
        let fields: Vec<_> = self
            .dependents
            .range_from(&(target, None))
            .take_while(|((key, _), ())| *key == target)
            .map(|((_, source), ())| source.expect("Registered reference column"))
            .collect();
        for (source, field) in fields {
            self.rebind_column(source, field, id);
        }
    }

    fn rebind_column(&mut self, source: RelationKey, field: u32, id: Option<RowId>) {
        let column = self
            .relations
            .get(&source)
            .and_then(|image| image.reference(field))
            .expect("Declared reference column");
        let target = self.relations.get(&column.target);
        let lookup = |id| target.and_then(|image| image.lookup_slot(&id));
        let known_slot = id.map(lookup);
        let edits: Vec<_> = column
            .pointing_to(id)
            .filter_map(|(id, slot)| {
                let resolved = known_slot.unwrap_or_else(|| lookup(id));
                (column.get(slot).expect("Live reference").slot != resolved)
                    .then_some((slot, resolved))
            })
            .collect();
        if !edits.is_empty() {
            let relation = self.relation_mut(source);
            for (slot, target) in edits {
                relation.resolve_reference(field, slot, target);
            }
        }
    }

    fn insert_relation(&mut self, loaded: Arc<RelationImage>) {
        let key = loaded.key;
        let fields: Vec<_> = loaded.ref_fields().collect();
        for &(field, target) in &fields {
            self.dependents
                .insert(&loaded.arena, (target, Some((key, field))), ());
        }
        loaded.touch();
        let arena = loaded.arena.clone();
        self.relations.insert(&arena, key, loaded);
        for (field, target) in fields {
            if target != key {
                self.rebind_column(key, field, None);
            }
        }
        self.rebind_target(key, None);
    }

    fn remove_relations(&mut self, removed: &[RelationKey]) {
        for &key in removed {
            let relation = self.relations.get(&key).expect("Loaded relation");
            for (field, target) in relation.ref_fields() {
                self.dependents.remove(&(target, Some((key, field))));
            }
            self.relations.remove(&key);
        }
        for &key in removed {
            self.rebind_target(key, None);
        }
    }
}

/// Sequences batches and publishes the durable image of a single space.
pub struct MemoryImage {
    reader: ImageReader,
    sequenced: Arc<Root>,
    arena: MemoryAccounting,
}

impl MemoryImage {
    /// Creates an image with no loaded relations at the space's durable position.
    pub fn new(positions: Positions) -> Self {
        let root = Arc::new(Root {
            positions: Arc::new(positions),
            relations: Map::default(),
            dependents: Map::default(),
        });
        Self {
            reader: ImageReader::new(root.clone()),
            sequenced: root,
            arena: MemoryAccounting::default(),
        }
    }

    /// Returns a handle for use on reader threads.
    pub fn reader(&self) -> ImageReader {
        self.reader.clone()
    }

    /// Returns the space's arena handle for off-sequencer loading.
    pub fn accounting(&self) -> MemoryAccounting {
        self.arena.clone()
    }

    /// Returns all bytes held by this space's live and historical images.
    pub fn total_bytes(&self) -> usize {
        self.arena.total_bytes()
    }

    /// Returns the bytes of a relation in the current durable root.
    pub fn relation_bytes(&self, key: RelationKey) -> usize {
        self.reader.durable().relation_bytes(key)
    }

    /// Returns the sequencer's root, which may be one batch ahead of readers.
    pub fn sequenced(&self) -> &Root {
        &self.sequenced
    }

    /// Runs a batch against a private root pending durable publication.
    pub fn sequence(&mut self, batch: DeltaBatch) -> Result<()> {
        self.require_durable()?;
        let mut next = (*self.sequenced).clone();
        next.apply(batch)?;
        self.sequenced = Arc::new(next);
        Ok(())
    }

    /// Publishes the sequenced root after the matching store batch is durable.
    pub fn publish_durable(&mut self) {
        self.reader.publish(self.sequenced.clone());
    }

    /// Discards the unpublished root of a failed batch.
    pub fn abort_sequenced(&mut self) {
        self.sequenced = self.reader.durable();
    }

    /// Advances the monotonic time used to record relation accesses.
    pub fn advance_tick(&self, tick: u64) {
        self.arena.advance_tick(tick);
    }

    /// Installs an off-sequencer load after applying every intervening
    /// durable batch. The supplied base positions name the loader's snapshot.
    pub fn install_relation(
        &mut self,
        mut loaded: Arc<RelationImage>,
        base: &Positions,
        catch_up: &[DeltaBatch],
    ) -> Result<()> {
        self.require_durable()?;
        if self.sequenced.relations.get(&loaded.key).is_some() {
            return Err(Error::Format("Relation is already loaded"));
        }
        if !self.arena.same_space(&loaded.arena) {
            return Err(Error::Format(
                "Relation was loaded in another space's arena",
            ));
        }
        let mut positions = base;
        for batch in catch_up {
            positions.check_successor(&batch.positions)?;
            positions = &batch.positions;
        }
        if positions != self.sequenced.positions() {
            return Err(Error::Format(
                "Relation load does not reach the durable position",
            ));
        }
        if !catch_up.is_empty() {
            let loaded = Arc::make_mut(&mut loaded);
            loaded.fork_orders();
            let key = loaded.key;
            for batch in catch_up {
                for change in batch
                    .changes
                    .iter()
                    .filter(|change| change.relation() == key)
                {
                    loaded.apply(change)?;
                }
            }
        }
        let mut next = (*self.sequenced).clone();
        next.insert_relation(loaded);
        self.sequenced = Arc::new(next);
        self.publish_durable();
        Ok(())
    }

    /// Drops relations idle for at least the grace interval from the next root.
    pub fn drop_unused_relations(
        &mut self,
        now_tick: u64,
        grace_ticks: u64,
    ) -> Result<Vec<RelationKey>> {
        self.require_durable()?;
        self.advance_tick(now_tick);
        let removed: Vec<_> = self
            .sequenced
            .relations
            .iter()
            .filter(|(_, relation)| now_tick.saturating_sub(relation.last_access()) >= grace_ticks)
            .map(|(&key, _)| key)
            .collect();
        if !removed.is_empty() {
            let mut next = (*self.sequenced).clone();
            next.remove_relations(&removed);
            self.sequenced = Arc::new(next);
            self.publish_durable();
        }
        Ok(removed)
    }

    fn require_durable(&self) -> Result<()> {
        if Arc::ptr_eq(&self.sequenced, &self.reader.durable()) {
            Ok(())
        } else {
            Err(Error::Format("An unpublished batch is pending"))
        }
    }
}

impl MemoryAccounting {
    /// Builds a relation from materialized rows in this space's arena.
    pub fn build_relation(
        &self,
        relation: RelationKey,
        spec: &RelationColumnSpec,
        rows: impl IntoIterator<Item = Row>,
    ) -> Result<Arc<RelationImage>> {
        let mut image = RelationImage::new(self, relation, spec)?;
        for row in rows {
            if image.lookup_slot(&row.id).is_some() {
                return Err(Error::Format(
                    "Relation load contains a duplicate row identifier",
                ));
            }
            image.upsert(&row)?;
        }
        Ok(Arc::new(image))
    }
}
