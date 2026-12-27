//! Stores each column in independently shared chunks of 256 slots.

use std::sync::Arc;

use crate::{
    LabelClassId,
    schema::{RelationKey, Value, key::Kind},
};

use super::{
    CHUNK_ROWS, Error, FieldKind, ReferenceLabels, Result, Row, RowId, RowLabels, Slot,
    storage::{Allocation, Chunk, Directory, Map, MemoryAccounting},
};

type Chunks<T> = Directory<T>;

// A common leaf representation gives every browser column the same
// directory traversal and copy-on-write branches. The handle carries only
// a tag and the original allocation pointer, even for large chunks.
#[cfg(target_arch = "wasm32")]
macro_rules! chunks {
    ($($variant:ident: $chunk:ty),+ $(,)?) => {
        #[derive(Clone)]
        pub(super) enum Handle {
            $($variant(Arc<Allocation<$chunk>>)),+
        }
        $(impl Chunk for $chunk {
            type Handle = Handle;
            fn wrap(leaf: Arc<Allocation<Self>>) -> Handle { Handle::$variant(leaf) }
            fn get_leaf(handle: &Handle) -> &Arc<Allocation<Self>> {
                let Handle::$variant(leaf) = handle else { unreachable!("Typed directory") };
                leaf
            }
            fn edit_leaf(handle: &mut Handle) -> &mut Arc<Allocation<Self>> {
                let Handle::$variant(leaf) = handle else { unreachable!("Typed directory") };
                leaf
            }
        })+
    }
}

#[cfg(target_arch = "wasm32")]
chunks! {
    Fields: FieldColumns,
    Fixed: FixedChunk,
    Variable: VarChunk,
    Live: Bitmap,
    Id: [RowId; CHUNK_ROWS],
    Class: [u32; CHUNK_ROWS],
    Version: [i64; CHUNK_ROWS],
    Issuer: SparseChunk<RowId>,
    Expiry: SparseChunk<i64>,
    Label: SparseChunk<u32>,
    Reference: SparseChunk<Reference>,
    Labels: SparseChunk<ReferenceLabels>,
    Scalar: u32,
}

impl Slot {
    fn chunk(self) -> u32 {
        self.0 / CHUNK_ROWS as u32
    }

    fn offset(self) -> usize {
        self.0 as usize % CHUNK_ROWS
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Bitmap([u64; CHUNK_ROWS / 64]);

impl Bitmap {
    fn get(&self, offset: usize) -> bool {
        self.0[offset / 64] & (1 << (offset % 64)) != 0
    }

    fn set(&mut self, offset: usize, present: bool) {
        let bit = 1 << (offset % 64);
        if present {
            self.0[offset / 64] |= bit;
        } else {
            self.0[offset / 64] &= !bit;
        }
    }
}

#[derive(Clone)]
struct Dense<T>(Chunks<[T; CHUNK_ROWS]>)
where
    [T; CHUNK_ROWS]: Chunk;

impl<T> Default for Dense<T>
where
    [T; CHUNK_ROWS]: Chunk,
{
    fn default() -> Self {
        Self(Chunks::default())
    }
}

impl<T: Copy + Default + Eq> Dense<T>
where
    [T; CHUNK_ROWS]: Chunk,
{
    fn get(&self, slot: Slot) -> T {
        self.0
            .get(slot.chunk())
            .map_or_else(T::default, |chunk| chunk[slot.offset()])
    }

    fn set(&mut self, arena: &MemoryAccounting, slot: Slot, value: T) {
        if self.get(slot) != value {
            self.0
                .edit(slot.chunk(), arena, || ([T::default(); CHUNK_ROWS], 0))[slot.offset()] =
                value;
        }
    }

    fn bytes(&self) -> usize {
        self.0.bytes(|_| 0)
    }
}

#[derive(Clone)]
pub(super) struct SparseChunk<T> {
    present: Bitmap,
    values: [T; CHUNK_ROWS],
}

#[derive(Clone)]
pub(super) struct Sparse<T>(Chunks<SparseChunk<T>>)
where
    SparseChunk<T>: Chunk;

impl<T> Default for Sparse<T>
where
    SparseChunk<T>: Chunk,
{
    fn default() -> Self {
        Self(Chunks::default())
    }
}

impl<T: Copy + Default + Eq> Sparse<T>
where
    SparseChunk<T>: Chunk,
{
    pub(super) fn get(&self, slot: Slot) -> Option<T> {
        let chunk = self.0.get(slot.chunk())?;
        let offset = slot.offset();
        chunk.present.get(offset).then(|| chunk.values[offset])
    }

    pub(super) fn set(&mut self, arena: &MemoryAccounting, slot: Slot, value: Option<T>) {
        if self.get(slot) == value {
            return;
        }
        let chunk = self.0.edit(slot.chunk(), arena, || {
            (
                SparseChunk {
                    present: Bitmap::default(),
                    values: [T::default(); CHUNK_ROWS],
                },
                0,
            )
        });
        let offset = slot.offset();
        chunk.present.set(offset, value.is_some());
        chunk.values[offset] = value.unwrap_or_default();
    }

    pub(super) fn bytes(&self) -> usize {
        self.0.bytes(|_| 0)
    }
}

/// A chunk of fixed-width values and their presence bits.
#[derive(Clone)]
pub struct FixedChunk {
    present: Bitmap,
    bytes: Box<[u8]>,
}

#[derive(Clone)]
pub(super) struct FixedColumn {
    kind: Kind,
    width: usize,
    chunks: Chunks<FixedChunk>,
}

impl FixedColumn {
    fn get(&self, slot: Slot) -> Option<&[u8]> {
        let chunk = self.chunks.get(slot.chunk())?;
        let offset = slot.offset();
        chunk.present.get(offset).then(|| {
            let bytes = &chunk.bytes[offset * self.width..(offset + 1) * self.width];
            if self.kind == Kind::Number && bytes[8] == 0 {
                &bytes[..8]
            } else {
                bytes
            }
        })
    }

    fn set(&mut self, arena: &MemoryAccounting, slot: Slot, bytes: Option<&[u8]>) {
        if self.get(slot) == bytes {
            return;
        }
        let chunk = self.chunks.edit(slot.chunk(), arena, || {
            let size = CHUNK_ROWS * self.width;
            (
                FixedChunk {
                    present: Bitmap::default(),
                    bytes: vec![0; size].into_boxed_slice(),
                },
                size,
            )
        });
        let offset = slot.offset();
        chunk.present.set(offset, bytes.is_some());
        if let Some(bytes) = bytes {
            let start = offset * self.width;
            chunk.bytes[start..start + bytes.len()].copy_from_slice(bytes);
            chunk.bytes[start + bytes.len()..start + self.width].fill(0);
        }
    }
}

pub(super) struct VarChunk {
    #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
    external: Bitmap,
    present: Bitmap,
    ends: [usize; CHUNK_ROWS],
    bytes: Vec<u8>,
}

#[derive(Clone, Default)]
pub(super) struct VarColumn(Chunks<VarChunk>);

impl VarColumn {
    fn get(&self, slot: Slot) -> Option<&[u8]> {
        let chunk = self.0.get(slot.chunk())?;
        let offset = slot.offset();
        chunk
            .present
            .get(offset)
            .then(|| &chunk.bytes[chunk.start(offset)..chunk.ends[offset]])
    }

    #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
    fn external(&self, slot: Slot) -> bool {
        self.0
            .get(slot.chunk())
            .is_some_and(|chunk| chunk.external.get(slot.offset()))
    }

    fn set(&mut self, arena: &MemoryAccounting, slot: Slot, bytes: Option<&[u8]>) -> Result<()> {
        self.store(arena, slot, bytes, false)
    }

    fn store(
        &mut self,
        arena: &MemoryAccounting,
        slot: Slot,
        bytes: Option<&[u8]>,
        external: bool,
    ) -> Result<()> {
        #[cfg(not(all(feature = "server", not(target_arch = "wasm32"))))]
        let same = !external;
        #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
        let same = self.external(slot) == external;
        if same && self.get(slot) == bytes {
            return Ok(());
        }
        #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
        if let Some(bytes) = bytes {
            let (len, capacity) = self
                .0
                .get(slot.chunk())
                .map_or((0, 0), |chunk| (chunk.bytes.len(), chunk.bytes.capacity()));
            let required = len - self.get(slot).map_or(0, <[u8]>::len) + bytes.len();
            if required > capacity {
                let growth = required.max(capacity.saturating_mul(2)).max(8) - capacity;
                arena.check_room(growth)?;
            }
        }
        let chunk = self.0.edit(slot.chunk(), arena, || {
            (
                VarChunk {
                    #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
                    external: Bitmap::default(),
                    present: Bitmap::default(),
                    ends: [0; CHUNK_ROWS],
                    bytes: Vec::new(),
                },
                0,
            )
        });
        let offset = slot.offset();
        #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
        chunk.external.set(offset, external);
        let start = chunk.start(offset);
        let end = chunk.ends[offset];
        let replacement = bytes.unwrap_or_default();
        if start == chunk.bytes.len() {
            chunk.bytes.extend_from_slice(replacement);
        } else {
            chunk.bytes.splice(start..end, replacement.iter().copied());
        }
        for end_offset in &mut chunk.ends[offset..] {
            *end_offset = *end_offset - (end - start) + replacement.len();
        }
        chunk.present.set(offset, bytes.is_some());
        if replacement.len() < end - start
            && chunk.bytes.capacity() > chunk.bytes.len().saturating_mul(2)
        {
            chunk.bytes.shrink_to_fit();
        }
        let capacity = chunk.bytes.capacity();
        chunk.resize(capacity)
    }

    fn bytes(&self) -> usize {
        self.0.bytes(|_| 0)
    }
}

impl Clone for VarChunk {
    fn clone(&self) -> Self {
        let mut bytes = Vec::with_capacity(self.bytes.capacity());
        bytes.extend_from_slice(&self.bytes);
        Self {
            #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
            external: self.external,
            present: self.present,
            ends: self.ends,
            bytes,
        }
    }
}

impl VarChunk {
    fn start(&self, offset: usize) -> usize {
        if offset == 0 {
            0
        } else {
            self.ends[offset - 1]
        }
    }
}

/// What a reference names in this image.
#[derive(Clone, Copy, Default, Eq, PartialEq)]
enum Target {
    /// The image does not have the row.
    #[default]
    Missing,
    At(Slot),
    /// The sender marked the reference, because its row was removed.
    Gone,
}

#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub(super) struct Reference {
    pub(super) id: RowId,
    target: Target,
}

impl Reference {
    pub(super) fn slot(self) -> Option<Slot> {
        match self.target {
            Target::At(slot) => Some(slot),
            Target::Missing | Target::Gone => None,
        }
    }

    pub(super) fn gone(self) -> bool {
        self.target == Target::Gone
    }

    fn value(self) -> Value {
        match self.target {
            Target::Gone => Value::Opaque(self.id.to_vec()),
            Target::Missing | Target::At(_) => Value::Ref(self.id),
        }
    }
}

/// Reads the value of a reference. A mark that its row was removed is an opaque
/// value with the identifier.
fn reference(value: &Value) -> Result<Reference> {
    match value {
        Value::Ref(id) => Ok(Reference {
            id: *id,
            target: Target::Missing,
        }),
        Value::Opaque(id) => Ok(Reference {
            id: id.as_slice().try_into().map_err(|_| Error::InvalidValue)?,
            target: Target::Gone,
        }),
        _ => Err(Error::InvalidValue),
    }
}

#[derive(Clone)]
pub(super) struct RefColumn {
    pub(super) target: RelationKey,
    values: Sparse<Reference>,
    by_target: Map<(RowId, Slot), ()>,
}

impl RefColumn {
    pub(super) fn get(&self, slot: Slot) -> Option<Reference> {
        self.values.get(slot)
    }

    fn set(
        &mut self,
        arena: &MemoryAccounting,
        slot: Slot,
        value: Option<Reference>,
        was_live: bool,
    ) {
        let previous = was_live.then(|| self.get(slot)).flatten();
        if previous.map(Reference::value) == value.map(Reference::value) {
            return;
        }
        if let Some(previous) = previous {
            self.by_target.remove(&(previous.id, slot));
        }
        if let Some(value) = value {
            self.by_target.insert(arena, (value.id, slot), ());
        }
        self.values.set(arena, slot, value);
    }

    pub(super) fn unlist(&mut self, slot: Slot) {
        if let Some(reference) = self.get(slot) {
            self.by_target.remove(&(reference.id, slot));
        }
    }

    pub(super) fn resolve(&mut self, arena: &MemoryAccounting, source: Slot, target: Option<Slot>) {
        if let Some(reference) = self.get(source)
            && !reference.gone()
        {
            let target = target.map_or(Target::Missing, Target::At);
            let id = reference.id;
            self.values
                .set(arena, source, Some(Reference { id, target }));
        }
    }

    pub(super) fn references(&self) -> impl Iterator<Item = (RowId, Slot)> + '_ {
        self.by_target.iter().map(|(key, ())| *key)
    }

    /// The slots whose reference names the row.
    pub(super) fn sources(&self, target: RowId) -> impl Iterator<Item = Slot> + '_ {
        let from = self.by_target.range_from(&(target, Slot(0)));
        from.map(|(key, ())| *key)
            .take_while(move |(id, _)| *id == target)
            .map(|(_, slot)| slot)
    }

    fn bytes(&self) -> usize {
        self.values.bytes() + self.by_target.iter().count() * Map::<(RowId, Slot), ()>::node_bytes()
    }
}

#[derive(Clone)]
pub(super) enum Column {
    Fixed(FixedColumn),
    Var(Kind, VarColumn),
    Ref(RefColumn),
}

impl Column {
    pub(super) fn new(kind: FieldKind) -> Self {
        match kind {
            FieldKind::Ref(target) => Self::Ref(RefColumn {
                target,
                values: Sparse::default(),
                by_target: Map::default(),
            }),
            FieldKind::Handle => Self::new(FieldKind::Value(Kind::Ref)),
            FieldKind::Value(kind) => {
                // Each has one byte more, for the sign of a zero and for the
                // mark that the row was removed.
                let width = match kind {
                    Kind::Number => Some(9),
                    Kind::Ref => Some(33),
                    _ => kind.fixed_width(),
                };
                match width {
                    Some(width) => Self::Fixed(FixedColumn {
                        kind,
                        width,
                        chunks: Chunks::default(),
                    }),
                    None => Self::Var(kind, VarColumn::default()),
                }
            }
        }
    }

    pub(super) fn set(
        &mut self,
        arena: &MemoryAccounting,
        slot: Slot,
        value: Option<&Value>,
        was_live: bool,
    ) -> Result<()> {
        let kind = match self {
            Self::Fixed(column) => column.kind,
            Self::Var(kind, column) => {
                // Valid UTF-8 already has its canonical text encoding.
                if let (Kind::Text, Some(Value::Text(bytes))) = (*kind, value)
                    && std::str::from_utf8(bytes).is_ok()
                {
                    return column.set(arena, slot, Some(bytes));
                }
                *kind
            }
            Self::Ref(column) => {
                column.set(arena, slot, value.map(reference).transpose()?, was_live);
                return Ok(());
            }
        };
        let bytes = match value {
            Some(value) if kind == Kind::Ref => {
                let reference = reference(value)?;
                let mark = u8::from(reference.gone());
                Some([&reference.id[..], &[mark]].concat())
            }
            _ => value.map(|v| kind.store(v)).transpose()?,
        };
        match self {
            Self::Fixed(column) => column.set(arena, slot, bytes.as_deref()),
            Self::Var(_, column) => column.set(arena, slot, bytes.as_deref())?,
            Self::Ref(_) => unreachable!("Reference stored by identifier"),
        }
        Ok(())
    }

    #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
    pub(super) fn set_hash(
        &mut self,
        arena: &MemoryAccounting,
        slot: Slot,
        hash: &[u8; 32],
    ) -> Result<()> {
        let Self::Var(_, column) = self else {
            return Err(Error::Format("External value in fixed column"));
        };
        column.store(arena, slot, Some(hash), true)
    }

    #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
    pub(super) fn address(&self, slot: Slot) -> Option<(Kind, [u8; 32])> {
        if let Self::Var(kind, column) = self
            && column.external(slot)
        {
            return Some((*kind, column.get(slot)?.try_into().expect("Blob address")));
        }
        None
    }

    pub(super) fn value(&self, slot: Slot) -> Option<Value> {
        let (kind, bytes) = match self {
            Self::Fixed(column) if column.kind == Kind::Ref => {
                let (id, mark) = column.get(slot)?.split_at(32);
                let id = id.try_into().expect("Validated column bytes");
                let target = if mark == [0] {
                    Target::Missing
                } else {
                    Target::Gone
                };
                return Some(Reference { id, target }.value());
            }
            Self::Fixed(column) => (column.kind, column.get(slot)?),
            // Writes validate canonical text with Kind::store. VarColumn
            // preserves those exact bytes, including unpaired surrogates.
            Self::Var(Kind::Text, column) => {
                return column.get(slot).map(|bytes| Value::Text(bytes.to_vec()));
            }
            // The image contains only canonical MessagePack produced by the
            // column writer. No second validation by re-encoding is needed.
            #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
            Self::Var(Kind::Compound, column) => {
                return column.get(slot).map(|bytes| {
                    rmp_serde::from_slice(bytes).expect("Validated compound column bytes")
                });
            }
            Self::Var(kind, column) => (*kind, column.get(slot)?),
            Self::Ref(column) => return column.get(slot).map(Reference::value),
        };
        Some(kind.load(bytes).expect("Validated column bytes"))
    }

    pub(super) fn delete(&mut self, arena: &MemoryAccounting, slot: Slot) -> Result<()> {
        match self {
            Self::Var(_, column) => column.set(arena, slot, None)?,
            Self::Ref(column) => column.unlist(slot),
            Self::Fixed(_) => {}
        }
        Ok(())
    }

    pub(super) fn bytes(&self) -> usize {
        match self {
            Self::Fixed(column) => column.chunks.bytes(|_| 0),
            Self::Var(_, column) => column.bytes(),
            Self::Ref(column) => column.bytes(),
        }
    }

    pub(super) fn fixed_chunk(&self, chunk: u32) -> Option<&Arc<Allocation<FixedChunk>>> {
        match self {
            Self::Fixed(column) => column.chunks.get(chunk),
            _ => None,
        }
    }
}

#[derive(Clone)]
pub(super) struct FieldColumns {
    #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
    pub(super) external: bool,
    pub(super) value: Column,
    pub(super) label: Sparse<LabelClassId>,
    pub(super) reference_labels: Sparse<ReferenceLabels>,
}

impl FieldColumns {
    pub(super) fn new(kind: FieldKind) -> Self {
        Self {
            #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
            external: false,
            value: Column::new(kind),
            label: Sparse::default(),
            reference_labels: Sparse::default(),
        }
    }

    pub(super) fn set(
        &mut self,
        arena: &MemoryAccounting,
        slot: Slot,
        row: &Row,
        id: u32,
        was_live: bool,
    ) -> Result<()> {
        self.value.set(arena, slot, row.fields.get(&id), was_live)?;
        self.label
            .set(arena, slot, row.field_labels.get(&id).copied());
        self.reference_labels
            .set(arena, slot, row.reference_labels.get(&id).copied());
        Ok(())
    }

    pub(super) fn bytes(&self) -> usize {
        self.value.bytes() + self.label.bytes() + self.reference_labels.bytes()
    }
}

#[derive(Clone, Default)]
pub(super) struct HeaderColumns {
    live: Chunks<Bitmap>,
    id: Dense<RowId>,
    partition: Dense<u32>,
    owner: Dense<RowId>,
    issuer: Sparse<RowId>,
    declared: Dense<LabelClassId>,
    derived: Dense<LabelClassId>,
    integrity: Dense<LabelClassId>,
    existence: Dense<LabelClassId>,
    link: Dense<LabelClassId>,
    expiry: Sparse<i64>,
    version: Dense<i64>,
    occurrence: VarColumn,
}

impl HeaderColumns {
    pub(super) fn live(&self, slot: Slot) -> bool {
        self.live
            .get(slot.chunk())
            .is_some_and(|bitmap| bitmap.get(slot.offset()))
    }

    pub(super) fn set_live(&mut self, arena: &MemoryAccounting, slot: Slot, live: bool) {
        if self.live(slot) != live {
            self.live
                .edit(slot.chunk(), arena, || (Bitmap::default(), 0))
                .set(slot.offset(), live);
        }
    }

    pub(super) fn id(&self, slot: Slot) -> RowId {
        self.id.get(slot)
    }

    pub(super) fn labels(&self, slot: Slot) -> RowLabels {
        RowLabels {
            declared: self.declared.get(slot),
            derived: self.derived.get(slot),
            integrity: self.integrity.get(slot),
            existence: self.existence.get(slot),
            link: self.link.get(slot),
        }
    }

    pub(super) fn set(&mut self, arena: &MemoryAccounting, slot: Slot, row: &Row) -> Result<()> {
        self.set_live(arena, slot, true);
        self.id.set(arena, slot, row.id);
        self.partition.set(arena, slot, row.partition);
        self.owner.set(arena, slot, row.owner);
        self.issuer.set(arena, slot, row.issuer);
        self.declared.set(arena, slot, row.labels.declared);
        self.derived.set(arena, slot, row.labels.derived);
        self.integrity.set(arena, slot, row.labels.integrity);
        self.existence.set(arena, slot, row.labels.existence);
        self.link.set(arena, slot, row.labels.link);
        self.expiry.set(arena, slot, row.expiry);
        self.version.set(arena, slot, row.version);
        self.occurrence.set(arena, slot, row.occurrence.as_deref())
    }

    pub(super) fn row(&self, slot: Slot) -> Row {
        Row {
            id: self.id(slot),
            partition: self.partition.get(slot),
            owner: self.owner.get(slot),
            issuer: self.issuer.get(slot),
            labels: self.labels(slot),
            expiry: self.expiry.get(slot),
            version: self.version.get(slot),
            occurrence: self.occurrence.get(slot).map(<[u8]>::to_vec),
            ..Row::default()
        }
    }

    pub(super) fn delete(&mut self, arena: &MemoryAccounting, slot: Slot) -> Result<()> {
        self.set_live(arena, slot, false);
        self.occurrence.set(arena, slot, None)
    }

    pub(super) fn bytes(&self) -> usize {
        self.live.bytes(|_| 0)
            + self.id.bytes()
            + self.partition.bytes()
            + self.owner.bytes()
            + self.issuer.bytes()
            + self.declared.bytes()
            + self.derived.bytes()
            + self.integrity.bytes()
            + self.existence.bytes()
            + self.link.bytes()
            + self.expiry.bytes()
            + self.version.bytes()
            + self.occurrence.bytes()
    }
}

#[test]
fn compound_image_slots_hold_the_canonical_messagepack_bytes() {
    let arena = MemoryAccounting::default();
    let mut column = Column::new(FieldKind::Value(Kind::Compound));
    let value = Value::Array(vec![None, Some(Value::Unit), Some(Value::number(-0.0))]);
    let slot = Slot(CHUNK_ROWS as u32);
    column.set(&arena, slot, Some(&value), false).unwrap();
    let Column::Var(_, data) = &column else {
        panic!("Expected a variable-width column");
    };
    assert_eq!(data.get(slot).unwrap(), rmp_serde::to_vec(&value).unwrap());
    assert_eq!(column.value(slot), Some(value));
}
