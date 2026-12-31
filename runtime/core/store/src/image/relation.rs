//! Stores the columns, slot identities, and ordered indexes of one relation.

use std::{
    mem::size_of_val,
    sync::{
        Arc, Mutex, OnceLock, PoisonError, TryLockError, Weak,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
};

use crate::{
    LabelClassId,
    schema::{Index, RelationKey, Value, key::Kind},
};

use super::{
    Error, FieldKind, ReferenceLabels, RelationColumnSpec, Result, Row, RowChange, RowId,
    RowLabels, Slot, Window,
    columns::{Column, FieldColumns, FixedChunk, HeaderColumns, RefColumn, Sparse},
    order::{KeyColumn, OrderColumn, OrderedIndex, keys, prefix},
    storage::{Allocation, Charge, Directory, Map, MemoryAccounting, arc_bytes},
};

struct Layout {
    fields: Box<[(u32, FieldKind)]>,
    indexes: Box<[IndexLayout]>,
}

struct IndexLayout {
    index: Index,
    columns: Box<[KeyColumn]>,
}

impl Layout {
    fn checked<const ORDERED: bool>(spec: &RelationColumnSpec) -> Result<Self> {
        if spec
            .fields
            .values()
            .any(|kind| *kind == FieldKind::Value(Kind::Ref))
        {
            return Err(Error::Format(
                "A reference field requires its target relation",
            ));
        }
        let fields = spec.fields.iter().map(|(&id, &kind)| (id, kind)).collect();
        if !ORDERED {
            if !spec.indexes.is_empty() {
                return Err(Error::Format(
                    "Image requires a relation without ordered indexes",
                ));
            }
            return Ok(Self {
                fields,
                indexes: Box::default(),
            });
        }
        let mut indexes = Vec::with_capacity(spec.indexes.len());
        for (&index, keys) in &spec.indexes {
            let mut columns = Vec::with_capacity(keys.len());
            for &key in keys {
                let kind = match key.column {
                    OrderColumn::Id | OrderColumn::Owner => Kind::Ref,
                    OrderColumn::Occurrence => Kind::Bytes,
                    OrderColumn::Field(field) => spec
                        .fields
                        .get(&field)
                        .ok_or(Error::Format("An ordered key names an unknown field"))?
                        .kind(),
                };
                columns.push(KeyColumn { key, kind });
            }
            indexes.push(IndexLayout {
                index,
                columns: columns.into_boxed_slice(),
            });
        }
        Ok(Self {
            fields,
            indexes: indexes.into_boxed_slice(),
        })
    }

    fn buffers(&self) -> usize {
        size_of_val(&*self.fields)
            + size_of_val(&*self.indexes)
            + self
                .indexes
                .iter()
                .map(|index| size_of_val(&*index.columns))
                .sum::<usize>()
    }
}

#[derive(Clone)]
struct IndexState {
    visibility: Sparse<LabelClassId>,
    order: Arc<Allocation<OrderState>>,
}

type IndexKeys = [Vec<u8>; 2];
type IndexEdit = (Slot, Option<IndexKeys>, Option<IndexKeys>);

/// Holds the predecessor's cache and the edits needed to reuse it.
struct OrderPatch {
    base: Option<Arc<Allocation<OrderState>>>,
    edits: Box<[IndexEdit]>,
}

impl OrderPatch {
    fn buffers(&self) -> usize {
        size_of_val(&*self.edits)
            + self
                .edits
                .iter()
                .flat_map(|(_, before, after)| {
                    before.iter().chain(after).flatten().map(Vec::capacity)
                })
                .sum::<usize>()
    }

    fn apply(&self, arena: &MemoryAccounting, order: &mut OrderedIndex) {
        for (slot, before, after) in &self.edits {
            order.replace(arena, *slot, before.clone(), after.clone());
        }
    }
}

impl Drop for OrderPatch {
    fn drop(&mut self) {
        // A paused builder can leave an arbitrarily long chain of edits.
        let mut base = self.base.take();
        while let Some(mut state) = base.and_then(Arc::into_inner) {
            let pending = state
                .patch
                .get_mut()
                .unwrap_or_else(PoisonError::into_inner);
            let Some(mut patch) = pending
                .take()
                .and_then(|pending| Arc::into_inner(pending.patch))
            else {
                break;
            };
            base = patch.base.take();
        }
    }
}

struct PendingOrder {
    patch: Arc<Allocation<OrderPatch>>,
    blocked_on: Option<Weak<Allocation<OrderState>>>,
}

/// Coordinates lazy construction among readers independently of publication.
struct OrderState {
    index: OnceLock<OrderedIndex>,
    patch: Mutex<Option<PendingOrder>>,
}

impl OrderState {
    fn new(arena: &MemoryAccounting, patch: Option<OrderPatch>) -> Arc<Allocation<Self>> {
        let patch = patch.map(|patch| {
            let buffers = patch.buffers();
            PendingOrder {
                patch: arena.allocate(patch, buffers),
                blocked_on: None,
            }
        });
        arena.allocate(
            Self {
                index: OnceLock::new(),
                patch: Mutex::new(patch),
            },
            0,
        )
    }

    fn get_or_build(
        &self,
        arena: &MemoryAccounting,
        build: impl FnOnce() -> Result<OrderedIndex>,
    ) -> Result<&OrderedIndex> {
        match self.index.get() {
            Some(index) => Ok(index),
            None => self.build_alone(arena, build),
        }
    }

    /// Builds the index unless it was built while this reader waited for the lock.
    fn build_alone(
        &self,
        arena: &MemoryAccounting,
        build: impl FnOnce() -> Result<OrderedIndex>,
    ) -> Result<&OrderedIndex> {
        let mut pending = self.patch.lock().expect("Ordered index state is available");
        if let Some(index) = self.index.get() {
            return Ok(index);
        }
        let inherited = pending.as_ref().and_then(|pending| {
            Self::apply_patches(arena, &pending.patch, true)
                .expect("Waits for predecessor builders")
        });
        let index = match inherited {
            Some(index) => index,
            None => build()?,
        };
        arena.check_room(0)?;
        *pending = None;
        Ok(self.index.get_or_init(|| index))
    }

    fn inherit(&self, arena: &MemoryAccounting) {
        if self.index.get().is_some() {
            return;
        }
        let Ok(mut pending) = self.patch.try_lock() else {
            return;
        };
        let Some(edits) = pending.as_mut() else {
            return;
        };
        match Self::apply_patches(arena, &edits.patch, false) {
            Ok(index) => {
                if let Some(index) = index
                    && arena.check_room(0).is_ok()
                {
                    self.index.get_or_init(|| index);
                }
                // When every predecessor is still cold, the next window builds this root.
                *pending = None;
            }
            Err(builder) => edits.blocked_on = Some(builder),
        }
    }

    /// Applies pending edits in commit order from the nearest initialized index.
    /// Returns the busy predecessor when publication encounters a reader.
    fn apply_patches(
        arena: &MemoryAccounting,
        patch: &Arc<Allocation<OrderPatch>>,
        wait: bool,
    ) -> std::result::Result<Option<OrderedIndex>, Weak<Allocation<Self>>> {
        let mut newer = Vec::new();
        let mut patch = patch.clone();
        let mut order = loop {
            let base = patch.base.as_ref().expect("Patch base");
            if let Some(order) = base.index.get() {
                break order.clone();
            }
            let guard = if wait {
                base.patch.lock().expect("Ordered index state is available")
            } else if let Ok(guard) = base.patch.try_lock() {
                guard
            } else {
                return Err(Arc::downgrade(base));
            };
            if let Some(order) = base.index.get() {
                break order.clone();
            }
            let Some(pending) = guard.as_ref() else {
                return Ok(None);
            };
            // A chain can grow while a reader is paused. Check that builder
            // directly so each publication does constant work during the pause.
            if !wait
                && let Some(blocked_on) = &pending.blocked_on
                && let Some(builder) = blocked_on.upgrade()
                && matches!(builder.patch.try_lock(), Err(TryLockError::WouldBlock))
            {
                return Err(blocked_on.clone());
            }
            let next = pending.patch.clone();
            drop(guard);
            newer.push(patch);
            patch = next;
        };
        patch.apply(arena, &mut order);
        for patch in newer.iter().rev() {
            patch.apply(arena, &mut order);
        }
        Ok(Some(order))
    }

    fn bytes(&self) -> usize {
        let patch = self
            .patch
            .lock()
            .expect("Ordered index state is available")
            .as_ref()
            .map(|pending| pending.patch.clone());
        let mut bytes = self.index.get().map_or(0, OrderedIndex::bytes);
        let mut pending = patch;
        while let Some(patch) = pending {
            let base = patch.base.as_ref().expect("Patch base");
            let state = base.patch.lock().expect("Ordered index state is available");
            bytes += patch.bytes() + base.bytes() + base.index.get().map_or(0, OrderedIndex::bytes);
            pending = state.as_ref().map(|pending| pending.patch.clone());
        }
        bytes
    }
}

type Orders = Box<[IndexState]>;

#[derive(Default)]
struct Lifetime {
    access: AtomicU64,
    next_slot: AtomicU64,
}

/// A snapshot of a loaded relation. Slots belong to one load of this relation.
#[derive(Clone)]
pub struct RelationImage {
    pub(super) key: RelationKey,
    pub(super) arena: MemoryAccounting,
    _charge: Charge,
    layout: Arc<Allocation<Layout>>,
    lifetime: Arc<Allocation<Lifetime>>,
    by_id: Map<RowId, Slot>,
    header: HeaderColumns,
    fields: Directory<FieldColumns>,
    indexes: Arc<Allocation<Orders>>,
    #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
    pub(super) blobs: Option<Arc<super::blobs::Blobs>>,
    #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
    pending: Option<Arc<Allocation<Mutex<PendingValues>>>>,
}

/// Values for a staged batch remain readable before the SQLite commit.
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
type PendingValues = Map<[u8; 32], Arc<Allocation<Vec<u8>>>>;

impl RelationImage {
    pub(super) fn new<const ORDERED: bool>(
        arena: &MemoryAccounting,
        key: RelationKey,
        spec: &RelationColumnSpec,
    ) -> Result<Self> {
        let layout = Layout::checked::<ORDERED>(spec)?;
        let mut fields = Directory::default();
        for &(id, kind) in &layout.fields {
            fields.edit(id, arena, || (FieldColumns::new(kind), 0));
        }
        let indexes: Orders = if ORDERED {
            layout
                .indexes
                .iter()
                .map(|_| IndexState {
                    visibility: Sparse::default(),
                    order: OrderState::new(arena, None),
                })
                .collect()
        } else {
            Box::default()
        };
        let layout_bytes = layout.buffers();
        let index_bytes = size_of_val(&*indexes);
        Ok(Self {
            key,
            arena: arena.clone(),
            _charge: Charge::new(arena, arc_bytes::<Self>()),
            layout: arena.allocate(layout, layout_bytes),
            lifetime: arena.allocate(Lifetime::default(), 0),
            by_id: Map::default(),
            header: HeaderColumns::default(),
            fields,
            indexes: arena.allocate(indexes, index_bytes),
            #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
            blobs: None,
            #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
            pending: None,
        })
    }

    /// Returns the current slot of a live row.
    pub fn slot(&self, id: &RowId) -> Option<Slot> {
        self.touch();
        self.lookup_slot(id)
    }

    pub(super) fn lookup_slot(&self, id: &RowId) -> Option<Slot> {
        self.by_id.get(id).copied()
    }

    /// Visits the live slots in row identifier order.
    pub fn slots(&self) -> impl Iterator<Item = Slot> + '_ {
        self.touch();
        self.by_id.iter().map(|(_, slot)| *slot)
    }

    /// Returns the physical count for the owner tracked by this image.
    /// Expired and hidden rows still contribute to the scan bound.
    #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
    pub fn collection_len(&self, owner: &RowId) -> Option<usize> {
        self.touch();
        let (tracked, count) = self.header.collection?;
        (tracked == *owner).then_some(count)
    }

    /// Reads the live header without allocating field or index maps.
    #[inline]
    pub fn row_header(&self, slot: Slot) -> Option<Row> {
        self.touch();
        self.header.live(slot).then(|| self.header.row(slot))
    }

    /// Materializes the portable fields and labels without index visibility.
    #[inline]
    pub fn unindexed_row(&self, slot: Slot) -> Option<Row> {
        self.read_unindexed(slot).ok().flatten()
    }

    fn read_unindexed(&self, slot: Slot) -> Result<Option<Row>> {
        let Some(mut row) = self.row_header(slot) else {
            return Ok(None);
        };
        for &(id, _) in &self.layout.fields {
            let field = self.fields.get(id).expect("Declared field");
            if let Some(value) = self.read_column(&field.value, slot)? {
                row.fields.insert(id, value);
            }
            if let Some(label) = field.label.get(slot) {
                row.field_labels.insert(id, label);
            }
            if let Some(labels) = field.reference_labels.get(slot) {
                row.reference_labels.insert(id, labels);
            }
        }
        Ok(Some(row))
    }

    /// Materializes a live row, including its columnar labels and index classes.
    pub fn row(&self, slot: Slot) -> Option<Row> {
        self.try_row(slot).ok().flatten()
    }

    /// Returns an error if an external value fails verification.
    pub fn try_row(&self, slot: Slot) -> Result<Option<Row>> {
        let Some(mut row) = self.read_unindexed(slot)? else {
            return Ok(None);
        };
        for (layout, state) in self.layout.indexes.iter().zip(self.indexes.iter()) {
            let class = state
                .visibility
                .get(slot)
                .expect("Live rows carry visibility");
            row.visibility.insert(layout.index, class);
        }
        Ok(Some(row))
    }

    /// Reads one field from a live row.
    pub fn field(&self, slot: Slot, field: u32) -> Option<Value> {
        self.try_field(slot, field).ok().flatten()
    }

    /// Reads just the named field and reports a failed external read.
    pub fn try_field(&self, slot: Slot, field: u32) -> Result<Option<Value>> {
        self.touch();
        if self.header.live(slot)
            && let Some(field) = self.fields.get(field)
        {
            return self.read_column(&field.value, slot);
        }
        Ok(None)
    }

    fn read_column(&self, column: &Column, slot: Slot) -> Result<Option<Value>> {
        #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
        if let Some((kind, hash)) = column.address(slot) {
            if let Some(pending) = &self.pending
                && let Some(bytes) = pending.lock().expect("Staged values").get(&hash)
            {
                return Ok(Some(kind.load(bytes)?));
            }
            let blobs = self.blobs.as_ref().expect("External column source");
            return blobs.read(&self.arena, hash, kind).map(Some);
        }
        Ok(column.value(slot))
    }

    /// Reads the labels on a live row header.
    pub fn row_labels(&self, slot: Slot) -> Option<RowLabels> {
        self.touch();
        self.header.live(slot).then(|| self.header.labels(slot))
    }

    /// Reads a field's explicit label, when present.
    pub fn field_label(&self, slot: Slot, field: u32) -> Option<LabelClassId> {
        self.touch();
        self.header.live(slot).then_some(())?;
        self.fields.get(field)?.label.get(slot)
    }

    /// Reads the explicit label and integrity overrides for a reference.
    pub fn reference_labels(&self, slot: Slot, field: u32) -> Option<ReferenceLabels> {
        self.touch();
        self.header.live(slot).then_some(())?;
        self.fields.get(field)?.reference_labels.get(slot)
    }

    /// Returns the slot hint on a live row's reference. Resolve it through the root.
    pub fn cached_ref_slot(&self, slot: Slot, field: u32) -> Option<Slot> {
        self.touch();
        self.header.live(slot).then_some(())?;
        self.reference(field)?.get(slot)?.slot
    }

    /// Returns slots in a kernel-approved visibility class and key range.
    pub fn window(&self, window: Window<'_>) -> Result<Vec<Slot>> {
        self.window_with_scan(window, || {})
    }

    pub(super) fn window_with_scan(
        &self,
        window: Window<'_>,
        on_scan: impl FnOnce(),
    ) -> Result<Vec<Slot>> {
        self.touch();
        let position = self.index_position(window.index)?;
        let layout = &self.layout.indexes[position];
        let prefix = prefix(&layout.columns, &window)?;
        if window.limit == 0 {
            return Ok(Vec::new());
        }
        let state = &self.indexes[position];
        let order = state.order.get_or_build(&self.arena, || {
            on_scan();
            let mut order = OrderedIndex::default();
            for slot in self.slots() {
                let key = self.slot_keys(slot, layout, state)?;
                self.arena.check_room(key.iter().map(Vec::capacity).sum())?;
                order.replace(&self.arena, slot, None, Some(key));
                self.arena.check_room(0)?;
            }
            Ok(order)
        })?;
        Ok(order.seek(&prefix, window.reverse, window.limit))
    }

    /// Returns the index if a window has initialized it.
    pub fn ordered_index(&self, index: Index) -> Option<&OrderedIndex> {
        self.indexes[self.index_position(index).ok()?]
            .order
            .index
            .get()
    }

    /// Bytes reachable from this relation version, counting shared data once.
    pub fn bytes(&self) -> usize {
        let mut bytes = arc_bytes::<Self>();
        #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
        if let Some(pending) = &self.pending {
            bytes += pending.bytes()
                + pending
                    .lock()
                    .expect("Staged values")
                    .iter()
                    .map(|(_, value)| PendingValues::node_bytes() + value.bytes())
                    .sum::<usize>();
        }
        bytes += self.lifetime.bytes();
        bytes
            + self.layout.bytes()
            + self.indexes.bytes()
            + self.by_id.iter().count() * Map::<RowId, Slot>::node_bytes()
            + self.header.bytes()
            + self.fields.bytes(FieldColumns::bytes)
            + self
                .indexes
                .iter()
                .map(|state| {
                    state.visibility.bytes() + state.order.bytes() + OrderState::bytes(&state.order)
                })
                .sum::<usize>()
    }

    /// Exposes a fixed column's chunks for structural-sharing assertions.
    #[doc(hidden)]
    pub fn fixed_chunk_for_testing_only(
        &self,
        field: u32,
        chunk: u32,
    ) -> Option<&Arc<Allocation<FixedChunk>>> {
        self.fields.get(field)?.value.fixed_chunk(chunk)
    }

    pub(super) fn touch(&self) {
        let tick = self.arena.tick();
        if self.lifetime.access.load(Relaxed) < tick {
            self.lifetime.access.fetch_max(tick, Relaxed);
        }
    }

    pub(super) fn last_access(&self) -> u64 {
        self.lifetime.access.load(Relaxed)
    }

    pub(super) fn live_id(&self, slot: Slot) -> Option<RowId> {
        self.header.live(slot).then(|| self.header.id(slot))
    }

    pub(super) fn ref_fields(&self) -> impl Iterator<Item = (u32, RelationKey)> + '_ {
        self.layout
            .fields
            .iter()
            .filter_map(|&(field, kind)| match kind {
                FieldKind::Ref(target) => Some((field, target)),
                FieldKind::Value(_) | FieldKind::Handle => None,
            })
    }

    pub(super) fn reference(&self, field: u32) -> Option<&RefColumn> {
        match &self.fields.get(field)?.value {
            Column::Ref(column) => Some(column),
            _ => None,
        }
    }

    pub(super) fn resolve_reference(&mut self, field: u32, source: Slot, target: Option<Slot>) {
        let Column::Ref(column) = &mut self
            .fields
            .edit(field, &self.arena, || {
                unreachable!("Declared reference field")
            })
            .value
        else {
            unreachable!("Declared reference column")
        };
        column.resolve(&self.arena, source, target);
    }

    pub(super) fn has_orders(&self) -> bool {
        !self.indexes.is_empty()
    }

    /// Applies a relation's changes and prepares index edits from its prior version.
    pub(super) fn apply_changes<'a, const ORDERED: bool>(
        &mut self,
        before: &Self,
        changes: impl IntoIterator<Item = &'a RowChange>,
    ) -> Result<()> {
        #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
        {
            self.pending = None;
        }
        let mut slots = Vec::new();
        for change in changes {
            let id = change.id();
            match change {
                RowChange::Upsert { row, .. } => self.upsert::<ORDERED>(row)?,
                RowChange::Delete { .. } => self.delete::<ORDERED>(&id)?,
            }
            if ORDERED && self.has_orders() {
                slots.extend(before.lookup_slot(&id));
                slots.extend(self.lookup_slot(&id));
            }
        }
        if !ORDERED || slots.is_empty() {
            return Ok(());
        }
        let slots = slots
            .into_iter()
            .collect::<commonfabric_core_ir::plan::PlanSet<_>>();
        for (position, layout) in self.layout.indexes.iter().enumerate() {
            let previous = &before.indexes[position];
            let current = &self.indexes[position];
            #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
            if layout.columns.iter().any(|column| {
                let OrderColumn::Field(field) = column.key.column else {
                    return false;
                };
                slots.iter().any(|&slot| {
                    [before, &*self].iter().any(|relation| {
                        relation
                            .fields
                            .get(field)
                            .is_some_and(|f| f.value.address(slot).is_some())
                    })
                })
            }) {
                // Defer reading changed external order keys to the next window.
                Arc::make_mut(&mut self.indexes)[position].order =
                    OrderState::new(&self.arena, None);
                continue;
            }
            let mut edits = Vec::new();
            for &slot in &slots {
                let old = before
                    .live_id(slot)
                    .map(|_| before.slot_keys(slot, layout, previous))
                    .transpose()?;
                let new = self
                    .live_id(slot)
                    .map(|_| self.slot_keys(slot, layout, current))
                    .transpose()?;
                if old != new {
                    edits.push((slot, old, new));
                }
            }
            let state = &mut Arc::make_mut(&mut self.indexes)[position];
            if !edits.is_empty() {
                state.order = OrderState::new(
                    &self.arena,
                    Some(OrderPatch {
                        base: Some(previous.order.clone()),
                        edits: edits.into_boxed_slice(),
                    }),
                );
            }
        }
        Ok(())
    }

    /// Reuses indexes completed on the predecessor through the instant of publication.
    pub(super) fn inherit_orders(&self) {
        #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
        if let Some(pending) = &self.pending {
            *pending.lock().expect("Staged values") = Map::default();
        }
        for state in self.indexes.iter() {
            state.order.inherit(&self.arena);
        }
    }

    /// Populates one range in column order, sharing the mutable path
    /// through the field directory across consecutive writes.
    #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
    pub(super) fn append_sorted(
        &mut self,
        ids: &mut Vec<(RowId, Slot)>,
        rows: &[Row],
    ) -> Result<()> {
        let start = ids.len();
        for row in rows {
            if ids.last().is_some_and(|(id, _)| *id >= row.id) {
                return Err(Error::Format(
                    "Expected strictly increasing row identifiers",
                ));
            }
            self.validate(row)?;
            let slot = Slot(
                u32::try_from(ids.len()).map_err(|_| Error::Format("Relation slots exhausted"))?,
            );
            ids.push((row.id, slot));
            self.update_visibility(slot, Some(row));
            self.header.set(&self.arena, slot, row)?;
        }
        for &(id, kind) in &self.layout.fields {
            let column = self
                .fields
                .edit(id, &self.arena, || (FieldColumns::new(kind), 0));
            for (row, &(_, slot)) in rows.iter().zip(&ids[start..]) {
                column.set(&self.arena, slot, row, id, false)?;
            }
        }
        Ok(())
    }

    #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
    pub(super) fn attach_blobs(
        &mut self,
        path: &str,
        schema: &crate::schema::Schema,
        db: &crate::binding::Database,
    ) -> Result<()> {
        for (&id, def) in &schema.fields {
            if def.kind.external_column()
                || (!def.column && matches!(def.kind, Kind::Opaque | Kind::Compound))
            {
                if !self.fields.get(id).is_some_and(
                    |field| matches!(field.value, Column::Var(kind, _) if kind == def.kind),
                ) {
                    return Err(Error::Format("Incompatible external field"));
                }
                self.fields
                    .edit(id, &self.arena, || unreachable!())
                    .external = true;
                if self.blobs.is_none() {
                    self.blobs = Some(self.arena.blob_source(path, db)?);
                }
            }
        }
        Ok(())
    }

    #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
    pub(super) fn set_hash(&mut self, slot: Slot, field: u32, hash: &[u8; 32]) -> Result<()> {
        if !self.fields.get(field).is_some_and(|field| field.external) {
            return Err(Error::Format("Unknown external field"));
        }
        self.fields
            .edit(field, &self.arena, || unreachable!())
            .value
            .set_hash(&self.arena, slot, hash)
    }

    /// Publishes the slot directory only after all ranges have passed validation.
    #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
    pub(super) fn finish_sorted(&mut self, ids: &[(RowId, Slot)]) -> Result<()> {
        self.by_id = Map::from_sorted(&self.arena, ids)?;
        self.lifetime.next_slot.store(ids.len() as u64, Relaxed);
        Ok(())
    }

    pub(super) fn upsert<const ORDERED: bool>(&mut self, row: &Row) -> Result<()> {
        self.validate(row)?;
        let (slot, was_live) = if let Some(slot) = self.lookup_slot(&row.id) {
            (slot, true)
        } else {
            // Keep slot allocation monotonic across every version of this load,
            // including abandoned versions built by the sequencer.
            let allocated = self
                .lifetime
                .next_slot
                .try_update(Relaxed, Relaxed, |next| {
                    u32::try_from(next).ok().map(|slot| u64::from(slot) + 1)
                })
                .map_err(|_| Error::Format("Relation slots exhausted"))?;
            let slot = Slot(u32::try_from(allocated).expect("Allocated slot fits"));
            self.by_id.insert(&self.arena, row.id, slot);
            (slot, false)
        };
        if ORDERED {
            self.update_visibility(slot, Some(row));
        }
        self.header.set(&self.arena, slot, row)?;
        for &(id, kind) in &self.layout.fields {
            let field = self
                .fields
                .edit(id, &self.arena, || (FieldColumns::new(kind), 0));
            #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
            if field.external
                && let Some(value) = row.fields.get(&id)
                && let Column::Var(kind, _) = &field.value
            {
                let bytes = kind.store(value)?;
                if let Some(hash) = crate::binding::external_hash(&bytes) {
                    if field.value.address(slot) != Some((*kind, hash)) {
                        self.arena.check_room(bytes.capacity())?;
                        let pending = self.pending.get_or_insert_with(|| {
                            self.arena.allocate(Mutex::new(Map::default()), 0)
                        });
                        let len = bytes.capacity();
                        pending.lock().expect("Staged values").insert(
                            &self.arena,
                            hash,
                            self.arena.allocate(bytes, len),
                        );
                    }
                    field.value.set_hash(&self.arena, slot, &hash)?;
                    field
                        .label
                        .set(&self.arena, slot, row.field_labels.get(&id).copied());
                    continue;
                }
            }
            field.set(&self.arena, slot, row, id, was_live)?;
        }
        self.arena.check_room(0)
    }

    fn delete<const ORDERED: bool>(&mut self, id: &RowId) -> Result<()> {
        let Some(slot) = self.lookup_slot(id) else {
            return Ok(());
        };
        if ORDERED {
            self.update_visibility(slot, None);
        }
        for &(id, kind) in &self.layout.fields {
            if !matches!(
                self.fields.get(id).expect("Declared field").value,
                Column::Fixed(_)
            ) {
                self.fields
                    .edit(id, &self.arena, || (FieldColumns::new(kind), 0))
                    .value
                    .delete(&self.arena, slot)?;
            }
        }
        self.header.delete(&self.arena, slot)?;
        self.by_id.remove(id);
        self.arena.check_room(0)
    }

    fn validate(&self, row: &Row) -> Result<()> {
        if row
            .fields
            .keys()
            .chain(row.field_labels.keys())
            .any(|&id| self.fields.get(id).is_none())
            || row
                .reference_labels
                .keys()
                .any(|&id| self.reference(id).is_none() || !row.fields.contains_key(&id))
        {
            return Err(Error::Format(
                "Row contains a value or label outside its relation schema",
            ));
        }
        if !row
            .visibility
            .keys()
            .copied()
            .eq(self.layout.indexes.iter().map(|layout| layout.index))
        {
            return Err(Error::Format(
                "A row must carry exactly one visibility class per index",
            ));
        }
        Ok(())
    }

    fn index_position(&self, index: Index) -> Result<usize> {
        self.layout
            .indexes
            .binary_search_by_key(&index, |layout| layout.index)
            .map_err(|_| Error::Format("Index is absent from the loaded relation"))
    }

    fn slot_keys(&self, slot: Slot, layout: &IndexLayout, state: &IndexState) -> Result<IndexKeys> {
        let header = self.header.row(slot);
        let values = layout
            .columns
            .iter()
            .map(|column| match column.key.column {
                OrderColumn::Field(field) => self.try_field(slot, field),
                other => Ok(self.order_value(&header, other, |_| unreachable!())),
            })
            .collect::<Result<Vec<_>>>()?;
        keys(
            state
                .visibility
                .get(slot)
                .expect("Live rows carry visibility"),
            &layout.columns,
            &values,
            header.id,
        )
    }

    fn order_value(
        &self,
        row: &Row,
        column: OrderColumn,
        field_value: impl FnOnce(u32) -> Option<Value>,
    ) -> Option<Value> {
        match column {
            OrderColumn::Id => Some(Value::Ref(row.id)),
            OrderColumn::Owner => Some(Value::Ref(row.owner)),
            OrderColumn::Occurrence => row.occurrence.clone().map(Value::Bytes),
            OrderColumn::Field(field) => field_value(field),
        }
    }

    fn update_visibility(&mut self, slot: Slot, row: Option<&Row>) {
        if self.layout.indexes.is_empty() {
            return;
        }
        for (layout, state) in self
            .layout
            .indexes
            .iter()
            .zip(Arc::make_mut(&mut self.indexes).iter_mut())
        {
            let class = row.map(|row| row.visibility[&layout.index]);
            state.visibility.set(&self.arena, slot, class);
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[test]
fn store_39_concurrent_readers_build_one_index() {
    use std::{
        sync::{Barrier, atomic::AtomicUsize},
        thread,
    };

    let arena = MemoryAccounting::default();
    let order = OrderState::new(&arena, None);
    let builds = AtomicUsize::new(0);
    let ready = Barrier::new(16);
    thread::scope(|scope| {
        for _ in 0..16 {
            scope.spawn(|| {
                ready.wait();
                order
                    .get_or_build(&arena, || {
                        builds.fetch_add(1, Relaxed);
                        Ok(OrderedIndex::default())
                    })
                    .unwrap();
            });
        }
    });
    assert_eq!(builds.load(Relaxed), 1);
    // A reader that saw no index takes the lock after the build has ended.
    let late = order.build_alone(&arena, || panic!("The index exists"));
    assert!(std::ptr::eq(late.unwrap(), order.index.get().unwrap()));
}

impl RelationImage {
    /// Seeks a class stream after a stable cursor for a cross-class merge.
    pub fn ordered_page(
        &self,
        window: Window<'_>,
        after: Option<&super::Cursor>,
    ) -> Result<Vec<(Vec<u8>, super::Cursor, Row)>> {
        self.window(Window { limit: 1, ..window })?;
        let layout = &self.layout.indexes[self.index_position(window.index)?];
        let start = after
            .map(|cursor| {
                cursor.encode(
                    layout
                        .columns
                        .iter()
                        .map(|c| (c.kind, c.key.descending ^ window.reverse)),
                )
            })
            .transpose()?;
        let order = self
            .ordered_index(window.index)
            .ok_or(Error::Format("Missing ordered index"))?;
        let prefix = prefix(&layout.columns, &window)?;
        if start.as_ref().is_some_and(|s| !s.starts_with(&prefix[4..])) {
            return Err(Error::Format("Cursor outside index prefix"));
        }
        order
            .page(&prefix, start.as_deref(), window.reverse, window.limit)
            .into_iter()
            .map(|(key, slot)| {
                let row = self
                    .try_row(slot)?
                    .ok_or(Error::Format("Index names an absent row"))?;
                let values = layout
                    .columns
                    .iter()
                    .map(|c| self.order_value(&row, c.key.column, |f| row.fields.get(&f).cloned()))
                    .collect();
                Ok((key, super::Cursor { values, id: row.id }, row))
            })
            .collect()
    }
}

impl RelationImage {
    /// Identifies the source relation of an authenticated image read.
    pub fn relation_key(&self) -> RelationKey {
        self.key
    }
}

impl RelationImage {
    /// Jumps by class on the full index, skipping expired headers.
    pub fn live_classes(&self, index: Index, now: i64) -> Result<Vec<u32>> {
        self.window(Window {
            index,
            class: 0,
            prefix: &[],
            limit: 1,
            reverse: false,
        })?;
        let order = self
            .ordered_index(index)
            .ok_or(Error::Format("Unknown index"))?;
        Ok(order.live_classes(|slot| self.header.row(slot).expiry.is_none_or(|t| t >= now)))
    }
}
