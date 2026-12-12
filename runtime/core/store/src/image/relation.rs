//! Stores the columns, slot identities, and ordered indexes of one relation.

use std::{
    mem::size_of_val,
    sync::{
        Arc, OnceLock,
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
    fn checked(spec: &RelationColumnSpec) -> Result<Self> {
        if spec
            .fields
            .values()
            .any(|kind| *kind == FieldKind::Value(Kind::Ref))
        {
            return Err(Error::Format(
                "A reference field requires its target relation",
            ));
        }
        let indexes = spec
            .indexes
            .iter()
            .map(|(&index, keys)| {
                let columns = keys
                    .iter()
                    .map(|&key| {
                        let kind = match key.column {
                            OrderColumn::Id | OrderColumn::Owner => Kind::Ref,
                            OrderColumn::Occurrence => Kind::Bytes,
                            OrderColumn::Field(field) => spec
                                .fields
                                .get(&field)
                                .ok_or(Error::Format("An ordered key names an unknown field"))?
                                .kind(),
                        };
                        Ok(KeyColumn { key, kind })
                    })
                    .collect::<Result<_>>()?;
                Ok(IndexLayout { index, columns })
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            fields: spec.fields.iter().map(|(&id, &kind)| (id, kind)).collect(),
            indexes,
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
    order: Arc<Allocation<OnceLock<OrderedIndex>>>,
}

impl IndexState {
    fn fork_order(&mut self, arena: &MemoryAccounting) {
        let order = self
            .order
            .get()
            .cloned()
            .map_or_else(OnceLock::new, OnceLock::from);
        self.order = arena.allocate(order, 0);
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
    fields: Directory<FieldColumns, 8>,
    indexes: Arc<Allocation<Orders>>,
}

impl RelationImage {
    pub(super) fn new(
        arena: &MemoryAccounting,
        key: RelationKey,
        spec: &RelationColumnSpec,
    ) -> Result<Self> {
        let layout = Layout::checked(spec)?;
        let mut fields = Directory::default();
        for &(id, kind) in &layout.fields {
            fields.edit(id, arena, || (FieldColumns::new(kind), 0));
        }
        let indexes: Orders = layout
            .indexes
            .iter()
            .map(|_| IndexState {
                visibility: Sparse::default(),
                order: arena.allocate(OnceLock::new(), 0),
            })
            .collect();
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

    /// Materializes a live row, including its columnar labels.
    pub fn row(&self, slot: Slot) -> Option<Row> {
        self.touch();
        if !self.header.live(slot) {
            return None;
        }
        let mut row = self.header.row(slot);
        for &(id, _) in &self.layout.fields {
            let field = self.fields.get(id).expect("Declared field");
            if let Some(value) = field.value.value(slot) {
                row.fields.insert(id, value);
            }
            if let Some(label) = field.label.get(slot) {
                row.field_labels.insert(id, label);
            }
            if let Some(labels) = field.reference_labels.get(slot) {
                row.reference_labels.insert(id, labels);
            }
        }
        for (layout, state) in self.layout.indexes.iter().zip(self.indexes.iter()) {
            let class = state
                .visibility
                .get(slot)
                .expect("Live rows carry visibility");
            row.visibility.insert(layout.index, class);
        }
        Some(row)
    }

    /// Reads one field from a live row.
    pub fn field(&self, slot: Slot, field: u32) -> Option<Value> {
        self.touch();
        self.header.live(slot).then_some(())?;
        self.fields.get(field)?.value.value(slot)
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

    /// Returns the cached target slot of a live row's reference.
    pub fn cached_ref_slot(&self, slot: Slot, field: u32) -> Option<Slot> {
        self.touch();
        self.header.live(slot).then_some(())?;
        self.reference(field)?.get(slot)?.slot
    }

    /// Returns slots in a kernel-approved visibility class and key range.
    pub fn window(&self, window: Window<'_>) -> Result<Vec<Slot>> {
        self.touch();
        let position = self.index_position(window.index)?;
        let layout = &self.layout.indexes[position];
        let prefix = prefix(&layout.columns, &window)?;
        if window.limit == 0 {
            return Ok(Vec::new());
        }
        let state = &self.indexes[position];
        if state.order.get().is_none() {
            // Build outside the publication cell so concurrent readers can
            // proceed independently and the sequencer only sees a complete index.
            let mut order = OrderedIndex::default();
            for slot in self.slots() {
                let key = self.slot_keys(slot, layout, state);
                order.replace(&self.arena, slot, None, Some(key));
            }
            let _ = state.order.set(order);
        }
        Ok(state
            .order
            .get()
            .expect("Published order")
            .seek(&prefix, window.reverse, window.limit))
    }

    /// Returns the index if a window has initialized it.
    pub fn ordered_index(&self, index: Index) -> Option<&OrderedIndex> {
        self.indexes[self.index_position(index).ok()?].order.get()
    }

    /// Bytes reachable from this relation version, counting shared data once.
    pub fn bytes(&self) -> usize {
        arc_bytes::<Self>()
            + self.lifetime.bytes()
            + self.layout.bytes()
            + self.indexes.bytes()
            + self.by_id.iter().count() * Map::<RowId, Slot>::node_bytes()
            + self.header.bytes()
            + self.fields.bytes(FieldColumns::bytes)
            + self
                .indexes
                .iter()
                .map(|state| {
                    state.visibility.bytes()
                        + state.order.bytes()
                        + state.order.get().map_or(0, OrderedIndex::bytes)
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
                FieldKind::Value(_) => None,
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

    /// Gives changed rows their own lazy index state for this version.
    pub(super) fn fork_orders(&mut self) {
        for state in Arc::make_mut(&mut self.indexes).iter_mut() {
            state.fork_order(&self.arena);
        }
    }

    pub(super) fn apply(&mut self, change: &RowChange) -> Result<()> {
        match change {
            RowChange::Upsert { row, .. } => self.upsert(row),
            RowChange::Delete { id, .. } => {
                self.delete(id);
                Ok(())
            }
        }
    }

    pub(super) fn upsert(&mut self, row: &Row) -> Result<()> {
        self.validate(row)?;
        let (slot, was_live) = if let Some(slot) = self.lookup_slot(&row.id) {
            (slot, true)
        } else {
            // Keep slot allocation monotonic across every version of this load,
            // including abandoned versions built by the sequencer.
            let allocated = self
                .lifetime
                .next_slot
                .fetch_update(Relaxed, Relaxed, |next| {
                    u32::try_from(next).ok().map(|slot| u64::from(slot) + 1)
                })
                .map_err(|_| Error::Format("Relation slots exhausted"))?;
            let slot = Slot(u32::try_from(allocated).expect("Allocated slot fits"));
            self.by_id.insert(&self.arena, row.id, slot);
            (slot, false)
        };
        self.update_indexes(slot, was_live, Some(row))?;
        self.header.set(&self.arena, slot, row);
        for &(id, kind) in &self.layout.fields {
            let field = self
                .fields
                .edit(id, &self.arena, || (FieldColumns::new(kind), 0));
            field
                .value
                .set(&self.arena, slot, row.fields.get(&id), was_live)?;
            field
                .label
                .set(&self.arena, slot, row.field_labels.get(&id).copied());
            field
                .reference_labels
                .set(&self.arena, slot, row.reference_labels.get(&id).copied());
        }
        Ok(())
    }

    fn delete(&mut self, id: &RowId) {
        let Some(slot) = self.lookup_slot(id) else {
            return;
        };
        self.update_indexes(slot, true, None)
            .expect("Stored index keys are valid");
        for &(id, kind) in &self.layout.fields {
            if !matches!(
                self.fields.get(id).expect("Declared field").value,
                Column::Fixed(_)
            ) {
                self.fields
                    .edit(id, &self.arena, || (FieldColumns::new(kind), 0))
                    .value
                    .delete(&self.arena, slot);
            }
        }
        self.header.delete(&self.arena, slot);
        self.by_id.remove(id);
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

    fn slot_keys(&self, slot: Slot, layout: &IndexLayout, state: &IndexState) -> [Vec<u8>; 2] {
        let header = self.header.row(slot);
        let values = layout
            .columns
            .iter()
            .map(|column| {
                self.order_value(&header, column.key.column, |field| {
                    self.fields.get(field)?.value.value(slot)
                })
            })
            .collect::<Vec<_>>();
        keys(
            state
                .visibility
                .get(slot)
                .expect("Live rows carry visibility"),
            &layout.columns,
            &values,
            header.id,
        )
        .expect("Stored index keys are valid")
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

    fn update_indexes(&mut self, slot: Slot, was_live: bool, row: Option<&Row>) -> Result<()> {
        for (position, layout) in self.layout.indexes.iter().enumerate() {
            let prior = &self.indexes[position];
            let change = if prior.order.get().is_some() {
                let before = was_live.then(|| self.slot_keys(slot, layout, prior));
                let after = row
                    .map(|row| {
                        let values = layout
                            .columns
                            .iter()
                            .map(|column| {
                                self.order_value(row, column.key.column, |field| {
                                    row.fields.get(&field).cloned()
                                })
                            })
                            .collect::<Vec<_>>();
                        keys(
                            row.visibility[&layout.index],
                            &layout.columns,
                            &values,
                            row.id,
                        )
                    })
                    .transpose()?;
                Some((before, after))
            } else {
                None
            };
            let state = &mut Arc::make_mut(&mut self.indexes)[position];
            if let Some((before, after)) = change {
                let order = Arc::get_mut(&mut state.order)
                    .expect("Edited rows own their index state")
                    .get_mut()
                    .expect("Previously built index");
                order.replace(&self.arena, slot, before, after);
            }
            let class = row.map(|row| row.visibility[&layout.index]);
            state.visibility.set(&self.arena, slot, class);
        }
        Ok(())
    }
}
