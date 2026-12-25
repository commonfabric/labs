//! Holds committed rows in immutable, independently shared column chunks.

#![forbid(unsafe_code)]

mod columns;
mod order;
#[cfg(not(feature = "server"))]
mod publication;
mod relation;
#[cfg(feature = "server")]
mod snapshots;
mod storage;

#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
mod blobs;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
mod sqlite;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub use sqlite::SpaceArena;

/// Leaves room under the 200 MB process target for SQLite and execution.
pub const DEFAULT_MEMORY_BUDGET: usize = 96 * 1024 * 1024;

#[cfg(test)]
mod tests;

use std::{cmp::Ordering, fmt, sync::Arc};

use commonfabric_core_ir::plan::{PlanMap, PlanSet, PlanTable};

use crate::{
    LabelClassId,
    schema::{Index, RelationKey, Value, key},
};

pub use columns::FixedChunk;
pub use order::{Cursor, OrderColumn, OrderKey, OrderedIndex};
#[cfg(not(feature = "server"))]
pub use publication::ImageReader;
pub use relation::RelationImage;
#[cfg(feature = "server")]
pub use snapshots::{ImageReader, SnapshotAdmission, SnapshotGuard};
pub use storage::{Allocation, Entries as IndexEntries, MemoryAccounting, SlotIndex};

use storage::{Charge, Map, arc_bytes};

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
    pub partitions: PartitionPositions,
}

/// A persistent map of user partition positions.
#[derive(Clone, Default)]
pub struct PartitionPositions {
    entries: Map<u32, u64>,
    arena: Option<MemoryAccounting>,
}

impl PartitionPositions {
    /// Returns a user partition's position.
    pub fn get(&self, id: &u32) -> Option<&u64> {
        self.entries.get(id)
    }

    /// Visits user partition positions in partition order.
    pub fn iter(&self) -> impl Iterator<Item = (&u32, &u64)> {
        self.entries.iter()
    }

    /// Sets a user partition's position, sharing untouched paths with clones.
    pub fn insert(&mut self, id: u32, position: u64) {
        if self.get(&id) != Some(&position) {
            self.entries.insert(
                self.arena.get_or_insert_with(MemoryAccounting::default),
                id,
                position,
            );
        }
    }

    fn in_arena(&self, arena: &MemoryAccounting) -> Self {
        if self
            .arena
            .as_ref()
            .is_some_and(|previous| previous.same_space(arena))
        {
            return self.clone();
        }
        let mut result = Self {
            entries: Map::default(),
            arena: Some(arena.clone()),
        };
        for (&id, &position) in self.iter() {
            result.insert(id, position);
        }
        result
    }
}

impl FromIterator<(u32, u64)> for PartitionPositions {
    fn from_iter<T: IntoIterator<Item = (u32, u64)>>(iter: T) -> Self {
        let mut positions = Self::default();
        for (id, position) in iter {
            positions.insert(id, position);
        }
        positions
    }
}

impl fmt::Debug for PartitionPositions {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_map().entries(self.iter()).finish()
    }
}

impl PartialEq for PartitionPositions {
    fn eq(&self, other: &Self) -> bool {
        self.entries.shares_root(&other.entries) || self.iter().eq(other.iter())
    }
}

impl Eq for PartitionPositions {}

impl Ord for PartitionPositions {
    fn cmp(&self, other: &Self) -> Ordering {
        if self.entries.shares_root(&other.entries) {
            Ordering::Equal
        } else {
            self.iter().cmp(other.iter())
        }
    }
}

impl PartialOrd for PartitionPositions {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// The position of a batch and the resulting positions of its touched user partitions.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PositionDelta {
    pub generation: u64,
    pub batch: u64,
    pub space_position: u64,

    /// User partition positions supplied by the batch. Omitted positions carry forward.
    pub partitions: PlanTable<u32, u64>,
}

#[cfg(feature = "server")]
type Stamp = (u64, u64);

impl Positions {
    #[cfg(feature = "server")]
    fn stamp(&self) -> Stamp {
        (self.generation, self.batch)
    }

    fn advance(&self, next: &PositionDelta) -> Result<Self> {
        let valid_advance =
            |before: u64, after| after == before || Some(after) == before.checked_add(1);
        if self.generation != next.generation
            || self.batch.checked_add(1) != Some(next.batch)
            || !valid_advance(self.space_position, next.space_position)
        {
            return Err(Error::Format(
                "Positions do not describe the next batch in this generation",
            ));
        }
        let mut partitions = self.partitions.clone();
        for (&id, &position) in &next.partitions {
            if id == 0 || !valid_advance(self.partitions.get(&id).copied().unwrap_or(0), position) {
                return Err(Error::Format("Invalid user partition position"));
            }
            partitions.insert(id, position);
        }
        Ok(Self {
            generation: next.generation,
            batch: next.batch,
            space_position: next.space_position,
            partitions,
        })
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
    pub fields: PlanTable<u32, Value>,
    pub field_labels: PlanTable<u32, LabelClassId>,
    pub reference_labels: PlanTable<u32, ReferenceLabels>,
    pub visibility: PlanTable<Index, LabelClassId>,
}

/// The storage kind of a field, with a target relation for row references.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FieldKind {
    Value(key::Kind),
    Ref(RelationKey),
    /// A reference with no single target for an inverse index.
    Handle,
}

impl FieldKind {
    fn kind(self) -> key::Kind {
        match self {
            Self::Value(kind) => kind,
            Self::Ref(_) | Self::Handle => key::Kind::Ref,
        }
    }
}

/// Column and ordered-key metadata supplied by the relation's installed plan.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RelationColumnSpec {
    pub fields: PlanTable<u32, FieldKind>,
    pub indexes: PlanTable<Index, Vec<OrderKey>>,
}

impl RelationColumnSpec {
    /// Estimates a dense image before a pass. The 96-byte header covers two
    /// identifiers, partition, five labels and version. Variable fields use
    /// an end offset and a digest. Sparse optional columns and inline lengths
    /// are accounted at their actual capacities during construction.
    pub fn estimated_bytes(&self, rows: usize) -> usize {
        let mut width = Map::<RowId, Slot>::node_bytes() + 96 + self.indexes.len() * 4;
        for field in self.fields.values() {
            width += match field {
                FieldKind::Ref(_) => 40 + Map::<(RowId, Slot), ()>::node_bytes(),
                FieldKind::Handle => 32,
                FieldKind::Value(key::Kind::Number) => 9,
                FieldKind::Value(kind) => kind.fixed_width().unwrap_or(32 + size_of::<usize>()),
            };
        }
        rows.saturating_mul(width)
            .saturating_add(size_of::<RelationImage>())
    }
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
    pub positions: PositionDelta,
    pub changes: Vec<RowChange>,
}

/// A row, spec, or position that cannot be represented in the image.
#[derive(Debug, Eq, PartialEq)]
pub enum Error {
    InvalidValue,
    Format(&'static str),
}

impl Error {
    /// A pass that cannot fit the space's budget (STORE-84).
    pub const BUDGET_EXCEEDED: Self = Self::Format("budget");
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
    positions: Arc<Allocation<Positions>>,
    _charge: Charge,
    relations: Relations,
    dependents: Dependents,
}

impl Root {
    fn empty(arena: &MemoryAccounting, positions: Positions) -> Self {
        Self {
            positions: arena.allocate(positions, 0),
            _charge: Charge::new(arena, arc_bytes::<Root>()),
            relations: Map::default(),
            dependents: Map::default(),
        }
    }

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

    fn apply<const ORDERED: bool>(
        &mut self,
        arena: &MemoryAccounting,
        batch: DeltaBatch,
    ) -> Result<Box<[RelationKey]>> {
        let positions = self.positions.advance(&batch.positions)?;
        let changed = self.apply_rows::<ORDERED>(batch.changes)?;
        self.positions = arena.allocate(positions, 0);
        Ok(changed)
    }

    fn apply_rows<const ORDERED: bool>(
        &mut self,
        changes: Vec<RowChange>,
    ) -> Result<Box<[RelationKey]>> {
        let mut groups = PlanMap::<_, Vec<_>>::new();
        let mut sources = Vec::new();
        for change in changes {
            let key = change.relation();
            if self.relations.get(&key).is_some() {
                if matches!(change, RowChange::Upsert { .. }) {
                    sources.push((key, change.id()));
                }
                groups.entry(key).or_default().push(change);
            }
        }
        // Only ordered publication needs to inherit index state.
        let changed = if ORDERED {
            groups.keys().copied().collect()
        } else {
            Box::default()
        };
        for (key, changes) in groups {
            let before = self.relations.get(&key).expect("Loaded relation").clone();
            self.relation_mut(key)
                .apply_changes::<ORDERED>(&before, changes.iter())?;
        }
        for (key, id) in sources.into_iter().collect::<PlanSet<_>>() {
            let relation = self.relations.get(&key).expect("Loaded source");
            if let Some(slot) = relation.lookup_slot(&id) {
                let fields: Vec<_> = relation.ref_fields().map(|(field, _)| field).collect();
                for field in fields {
                    self.bind_reference(key, field, slot);
                }
            }
        }
        Ok(changed)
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

    fn rebind_target(&mut self, target: RelationKey) {
        for ((key, source), ()) in self.dependents.clone().range_from(&(target, None)) {
            if *key != target {
                break;
            }
            let (source, field) = source.expect("Registered reference column");
            self.rebind_column(source, field);
        }
    }

    fn rebind_column(&mut self, source: RelationKey, field: u32) {
        let column = self
            .relations
            .get(&source)
            .and_then(|image| image.reference(field))
            .expect("Declared reference column");
        let target = self.relations.get(&column.target);
        let lookup = |id| target.and_then(|image| image.lookup_slot(&id));
        let mut edits = Vec::new();
        for (id, slot) in column.references() {
            let resolved = lookup(id);
            if column.get(slot).expect("Live reference").slot != resolved {
                edits.push((slot, resolved));
            }
        }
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
                self.rebind_column(key, field);
            }
        }
        self.rebind_target(key);
    }

    fn remove_relations(&mut self, removed: &[RelationKey]) {
        for &key in removed {
            let relation = self.relations.get(&key).expect("Loaded relation");
            for (field, target) in relation.ref_fields() {
                self.dependents.remove(&(target, Some((key, field))));
            }
            self.relations.remove(&key);
        }
    }
}

/// A subscription loads all its relations together and never evicts a
/// target independently. Bind the columns once after loading the whole
/// set, without building the directory of dependents for later installs.
pub struct SubscriptionImage {
    current: Root,
    staged: Option<Root>,
    arena: MemoryAccounting,
}

impl SubscriptionImage {
    /// Builds one unordered snapshot, including forward and cyclic references.
    pub fn load(relations: Vec<(RelationKey, RelationColumnSpec, Vec<Row>)>) -> Result<Self> {
        let arena = MemoryAccounting::default();
        let mut current = Root::empty(&arena, Positions::default());
        let mut references = Vec::new();
        for (key, spec, rows) in relations {
            if current.relations.get(&key).is_some() {
                return Err(Error::Format("Relation is already loaded"));
            }
            let relation = arena.build::<false>(key, &spec, rows)?;
            for (field, _) in relation.ref_fields() {
                references.push((key, field));
            }
            current.relations.insert(&arena, key, relation);
        }
        for (key, field) in references {
            current.rebind_column(key, field);
        }
        Ok(Self {
            current,
            staged: None,
            arena,
        })
    }

    fn sequenced(&self) -> &Root {
        self.staged.as_ref().unwrap_or(&self.current)
    }

    /// Local sequence number, including any pending batch.
    pub fn batch(&self) -> u64 {
        self.sequenced().positions.batch
    }

    /// Borrows a relation with the pending batch applied.
    pub fn relation(&self, key: RelationKey) -> Option<&RelationImage> {
        self.sequenced().relation(key)
    }

    /// Stages the next local batch. The subscription owns the server positions.
    pub fn stage(&mut self, changes: Vec<RowChange>) -> Result<()> {
        if self.staged.is_some() {
            return Err(Error::Format("An unpublished batch is pending"));
        }
        let mut next = self.current.clone();
        let batch = next
            .positions
            .batch
            .checked_add(1)
            .ok_or(Error::Format("Batch counter exhausted"))?;
        next.apply_rows::<false>(changes)?;
        next.positions = self.arena.allocate(
            Positions {
                batch,
                ..Default::default()
            },
            0,
        );
        self.staged = Some(next);
        Ok(())
    }

    /// Publishes the pending root only if the whole frame succeeded.
    pub fn finish(&mut self, committed: bool) {
        if let Some(next) = self.staged.take()
            && committed
        {
            self.current = next;
        }
    }
}

/// Sequences batches and publishes the durable image of a single space.
pub type MemoryImage = Image<true>;

/// A memory image restricted to relations without ordered indexes.
pub type UnorderedImage = Image<false>;

/// Shares the same columns and publication rules across index configurations.
/// The install check lets clients omit the order maintenance code entirely.
pub struct Image<const ORDERED: bool> {
    reader: ImageReader,
    sequenced: Arc<Root>,
    staged_relations: Option<Arc<Allocation<Box<[RelationKey]>>>>,
    arena: MemoryAccounting,
}

impl<const ORDERED: bool> Image<ORDERED> {
    /// Creates an image with no loaded relations at the space's durable position.
    pub fn new(positions: Positions) -> Self {
        #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
        let arena = MemoryAccounting::bounded(DEFAULT_MEMORY_BUDGET);
        #[cfg(not(all(feature = "server", not(target_arch = "wasm32"))))]
        let arena = MemoryAccounting::default();
        Self::in_arena(positions, arena)
    }

    /// Creates a space with a byte limit covering its live and pinned images.
    #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
    pub fn with_budget(positions: Positions, bytes: usize) -> Result<Self> {
        let image = Self::in_arena(positions, MemoryAccounting::bounded(bytes));
        image.arena.check_room(0)?;
        Ok(image)
    }

    fn in_arena(positions: Positions, arena: MemoryAccounting) -> Self {
        #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
        arena.published(positions.batch);
        let positions = Positions {
            partitions: positions.partitions.in_arena(&arena),
            ..positions
        };
        let root = Arc::new(Root::empty(&arena, positions));
        Self {
            reader: ImageReader::new(&arena, root.clone()),
            sequenced: root,
            staged_relations: None,
            arena,
        }
    }

    /// An image of its own with the relations that this one has loaded. What
    /// either of them loads or changes later stays its own, and the memory of
    /// the copy does not count toward the limit of this image.
    pub fn reading_copy(&self) -> Self {
        let mut copy = Self::new(self.sequenced.positions().clone());
        copy.sequenced = self.sequenced.clone();
        copy.reader = ImageReader::new(&copy.arena, copy.sequenced.clone());
        copy
    }

    /// Returns a handle for use on reader threads.
    pub fn reader(&self) -> ImageReader {
        self.reader.clone()
    }

    /// Returns the space's arena handle for off-sequencer loading.
    #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
    pub fn accounting(&self) -> SpaceArena {
        SpaceArena(self.arena.clone())
    }

    /// Returns the space's arena handle.
    #[cfg(not(all(feature = "server", not(target_arch = "wasm32"))))]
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
        let changed = next.apply::<ORDERED>(&self.arena, batch)?;
        self.arena.check_room(0)?;
        if ORDERED && !changed.is_empty() {
            let buffers = size_of_val(&*changed);
            self.arena
                .check_room(buffers + arc_bytes::<Allocation<Box<[RelationKey]>>>())?;
            self.staged_relations = Some(self.arena.allocate(changed, buffers));
        }
        self.sequenced = Arc::new(next);
        Ok(())
    }

    /// Publishes the sequenced root after the matching store batch is durable.
    pub fn publish_durable(&mut self) {
        #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
        self.arena.published(self.sequenced.positions.batch);
        self.reader.publish(self.sequenced.clone());
        if ORDERED && let Some(changed) = self.staged_relations.take() {
            for key in changed.iter() {
                self.sequenced
                    .relations
                    .get(key)
                    .expect("Staged relation")
                    .inherit_orders();
            }
        }
    }

    /// Discards the unpublished root of a failed batch.
    pub fn abort_sequenced(&mut self) {
        self.staged_relations = None;
        self.sequenced = self.reader.durable();
    }

    /// Advances the monotonic time used to record relation accesses.
    pub fn advance_tick(&self, tick: u64) {
        self.arena.advance_tick(tick);
    }

    /// Installs materialized rows at their known base position, applying any
    /// intervening durable batches before publication.
    pub fn install_relation(
        &mut self,
        mut loaded: Arc<RelationImage>,
        base: &Positions,
        catch_up: &[DeltaBatch],
    ) -> Result<()> {
        self.require_durable()?;
        if !ORDERED && loaded.has_orders() {
            return Err(Error::Format(
                "Image requires a relation without ordered indexes",
            ));
        }
        if self.sequenced.relations.get(&loaded.key).is_some() {
            return Err(Error::Format("Relation is already loaded"));
        }
        if !self.arena.same_space(&loaded.arena) {
            return Err(Error::Format(
                "Relation was loaded in another space's arena",
            ));
        }
        let mut positions = base.clone();
        for batch in catch_up {
            positions = positions.advance(&batch.positions)?;
        }
        if &positions != self.sequenced.positions() {
            return Err(Error::Format(
                "Relation load does not reach the durable position",
            ));
        }
        if !catch_up.is_empty() {
            let before = loaded.clone();
            let key = before.key;
            Arc::make_mut(&mut loaded).apply_changes::<ORDERED>(
                &before,
                catch_up
                    .iter()
                    .flat_map(|batch| &batch.changes)
                    .filter(|change| change.relation() == key),
            )?;
            if ORDERED {
                loaded.inherit_orders();
            }
        }
        let mut next = (*self.sequenced).clone();
        next.insert_relation(loaded);
        self.arena.check_room(0)?;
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

impl UnorderedImage {
    /// Builds a relation in this image's arena, rejecting ordered layouts.
    pub fn build_relation(
        &self,
        relation: RelationKey,
        spec: &RelationColumnSpec,
        rows: impl IntoIterator<Item = Row>,
    ) -> Result<Arc<RelationImage>> {
        self.arena.build::<false>(relation, spec, rows)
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
        self.build::<true>(relation, spec, rows)
    }

    fn build<const ORDERED: bool>(
        &self,
        relation: RelationKey,
        spec: &RelationColumnSpec,
        rows: impl IntoIterator<Item = Row>,
    ) -> Result<Arc<RelationImage>> {
        let rows = rows.into_iter();
        self.check_room(spec.estimated_bytes(rows.size_hint().0))?;
        let mut image = RelationImage::new::<ORDERED>(self, relation, spec)?;
        self.check_room(0)?;
        for row in rows {
            if image.lookup_slot(&row.id).is_some() {
                return Err(Error::Format(
                    "Relation load contains a duplicate row identifier",
                ));
            }
            image.upsert::<ORDERED>(&row)?;
        }
        Ok(Arc::new(image))
    }
}

/// Equality postings in scan order. Positions belong to one ordering of a
/// snapshot. Replacing a row removes its old keys before publishing new ones.
#[cfg(not(target_arch = "wasm32"))]
pub struct SecondaryIndex<K> {
    postings: std::collections::BTreeMap<K, Vec<usize>>,
    position_capacity: usize,
}

#[cfg(not(target_arch = "wasm32"))]
impl<K: Ord> Default for SecondaryIndex<K> {
    fn default() -> Self {
        Self {
            postings: Default::default(),
            position_capacity: 0,
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl<K: Ord> SecondaryIndex<K> {
    /// Estimates the live buckets and their allocated position buffers.
    pub fn estimated_bytes(&self) -> usize {
        self.postings.len() * size_of::<(K, Vec<usize>)>()
            + self.position_capacity * size_of::<usize>()
    }

    /// Returns positions in encounter order, including ties on the indexed key.
    pub fn positions(&self, key: &K) -> &[usize] {
        self.postings.get(key).map_or(&[], Vec::as_slice)
    }

    /// Adds one source position, coalescing duplicate keys from the same row.
    pub fn insert(&mut self, key: K, position: usize) {
        let bucket = self.postings.entry(key).or_default();
        let before = bucket.capacity();
        if bucket.last().is_none_or(|last| *last < position) {
            bucket.push(position);
        } else if let Err(at) = bucket.binary_search(&position) {
            bucket.insert(at, position);
        }
        self.position_capacity += bucket.capacity() - before;
    }

    /// Retires a position and releases empty buckets.
    pub fn remove(&mut self, key: &K, position: usize) {
        if let Some(bucket) = self.postings.get_mut(key)
            && let Ok(at) = bucket.binary_search(&position)
        {
            bucket.remove(at);
            if bucket.is_empty() {
                self.position_capacity -= bucket.capacity();
                self.postings.remove(key);
            }
        }
    }
}
