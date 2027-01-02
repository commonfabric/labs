//! Records the old and new visibility-led keys reached by a row write.
//!
//! Each write has an entry under the owner of the row. That entry serves undo
//! and every reader that needs the rows of one collection. The keys of another
//! index are recorded only after a reader has named the index, because each
//! entry costs every later write of the relation.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use commonfabric_core_ir::plan::{LineageId, RelationId};

use rusqlite::params;

use crate::{
    LabelClassId,
    binding::{
        BLOB_THRESHOLD, BlobCache, Database, Error, Result, Row, Snapshot, Store, Writer,
        column_hash, column_key, external_hash, load_column, retain_blob, retire_blob,
    },
    log::{encode_index, meta, recent, sql_position},
    schema::{Access, Column, Index, RelationKey, Schema, Value, index_id, index_name, key},
};

use super::{
    RowId, SpacePositions,
    commit::{load_schema, read_positions},
};

/// Visiting this many entries costs about as much as one step in the log.
const ENTRIES_PER_STEP: u64 = 256;

/// An inclusive window of full keys in the index's declared order.
pub struct ChangeWindow<'a> {
    pub index: Index,
    pub partition: u32,
    pub visibility: LabelClassId,
    pub lower: &'a [Option<Value>],
    pub upper: &'a [Option<Value>],
    /// The last observed position in this partition, excluded from the window.
    pub after: u64,
}

/// A row's departure from or write into an indexed position. A row that moves
/// inside a window gives both from the index, and only the write from the log.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IndexedChange {
    pub id: RowId,
    pub position: u64,
    pub present: bool,
}

/// Seeks one visibility-led range and resolves ambiguous boundary keys.
/// Returns changes in unspecified order.
pub fn read_changes(
    snapshot: &Snapshot<'_>,
    relation: RelationKey,
    window: ChangeWindow<'_>,
) -> Result<Vec<IndexedChange>> {
    read_range(snapshot, relation, window, None, None)
}

/// Seeks a parked window. An empty lower or upper bound denotes the open
/// end of this lineage's index, including arrivals beyond a short page.
/// Without bounds, a few missed batches are read from the batch log instead
/// (VIEW-58).
pub fn read_change_range(
    snapshot: &Snapshot<'_>,
    relation: RelationKey,
    window: ChangeWindow<'_>,
) -> Result<Vec<IndexedChange>> {
    read_range(snapshot, relation, window, Some(&[]), None)
}

type Resume = (Vec<u8>, u64, RowId);

impl Snapshot<'_> {
    /// Continue after the last physical key, even when long-value
    /// disambiguation excluded every entry in this page. A page from the batch
    /// log holds every change, and none follows.
    pub fn change_page(
        &self,
        relation: RelationKey,
        window: ChangeWindow<'_>,
        prefix: &[Option<Value>],
        cursor: &mut Option<Resume>,
    ) -> Result<Vec<IndexedChange>> {
        read_range(self, relation, window, Some(prefix), Some(cursor))
    }
}

fn read_range(
    snapshot: &Snapshot<'_>,
    relation: RelationKey,
    window: ChangeWindow<'_>,
    prefix: Option<&[Option<Value>]>,
    mut cursor: Option<&mut Option<Resume>>,
) -> Result<Vec<IndexedChange>> {
    let db = snapshot.db();
    let floor = index_change_floor(snapshot, relation, window.index, window.partition)?;
    if window.after < floor {
        return Err(Error::BelowChangeFloor {
            partition: window.partition,
            floor,
        });
    }
    let schema = load_schema(db, relation)?;
    let access = schema
        .indexes
        .get(&index_name(window.index))
        .ok_or(Error::Format("Unknown change index"))?;
    let bound = |values: &[Option<Value>], end: u8| {
        let Some(prefix) = prefix else {
            return Bound::new(relation, &schema, access, values);
        };
        let mut edge = Bound::prefix(relation, &schema, access, prefix)?;
        if prefix.len() < access.keys.len() {
            // The next component starts with 0 for present or 1 for absent.
            if edge.seek_len == edge.full.len() {
                edge.seek_len += 1;
            }
            edge.full.push(end);
        }
        if !values.is_empty() {
            let explicit = Bound::new(relation, &schema, access, values)?;
            if (end == 0 && explicit.full > edge.full) || (end == 2 && explicit.full < edge.full) {
                return Ok(explicit);
            }
        }
        Ok(edge)
    };
    let lower = bound(window.lower, 0)?;
    let upper = bound(window.upper, 2)?;
    let resume = cursor.as_deref_mut().and_then(Option::take);
    if lower.full > upper.full {
        return Ok(Vec::new());
    }
    let mut upper_exclusive = upper.seek().to_vec();
    let last = upper_exclusive
        .iter()
        .rposition(|&byte| byte < u8::MAX)
        .ok_or(Error::Format("Change range has no exclusive upper bound"))?;
    upper_exclusive[last] += 1;
    upper_exclusive.truncate(last + 1);

    if prefix.is_some_and(<[_]>::is_empty)
        && window.lower.is_empty()
        && window.upper.is_empty()
        && resume.is_none()
        && let Some(changes) =
            read_log(snapshot, relation, &window, lower.seek(), &upper_exclusive)?
    {
        return Ok(changes);
    }

    let mut changes = Vec::new();
    let mut boundary = Vec::new();
    let mut remaining = if cursor.is_some() { 16 } else { usize::MAX };
    let start = match &resume {
        Some((key, pos, id)) if key.as_slice() >= lower.seek() => {
            (key.as_slice(), sql_position(*pos)?, *id)
        }
        _ => (lower.seek(), -1, [0; 32]),
    };
    db.scan(
        "SELECT key, position, id, op FROM change_index
         WHERE relation = ? AND idx = ? AND part = ? AND vis = ?
           AND (key,position,id) > (?,?,?) AND key < ? AND position > ?
         ORDER BY key,position,id",
        params![
            relation.relation.0,
            encode_index(window.index) as i64,
            window.partition,
            window.visibility,
            start.0,
            start.1,
            start.2,
            upper_exclusive,
            sql_position(window.after)?,
        ],
        |row| {
            let stored = row.get_ref(0)?.as_blob().map_err(rusqlite::Error::from)?;
            let change = IndexedChange {
                position: row.get(1)?,
                id: row.get(2)?,
                present: row.get::<_, i64>(3)? == 1,
            };
            if lower.ambiguous(stored) || upper.ambiguous(stored) {
                boundary.push((stored.to_vec(), change));
            } else {
                changes.push(change);
            }
            remaining -= 1;
            if remaining == 0
                && let Some(next) = cursor.as_deref_mut()
            {
                *next = Some((stored.to_vec(), change.position, change.id));
            }
            Ok(remaining != 0)
        },
    )?;
    let mut blobs = BlobCache::default();
    for (stored, change) in boundary {
        let full = full_key(db, &mut blobs, relation, access, &stored)?;
        if lower.full <= full && full <= upper.full {
            changes.push(change);
        }
    }
    Ok(changes)
}

/// Reads the changes of a window without key bounds from the batch log, if its
/// range holds so many entries that this is less work. The range grows with
/// every change that the store retains, and the missed batches do not.
fn read_log(
    snapshot: &Snapshot<'_>,
    relation: RelationKey,
    window: &ChangeWindow<'_>,
    lower: &[u8],
    upper: &[u8],
) -> Result<Option<Vec<IndexedChange>>> {
    let db = snapshot.db();
    let head = match window.partition {
        0 => meta(db, "space_position")?,
        part => db
            .query(
                "SELECT position FROM partitions WHERE part = ?",
                [part],
                |row| row.get(0),
            )?
            .pop()
            .unwrap_or(0),
    };
    let positions = head.saturating_sub(window.after);
    if positions == 0 {
        return Ok(Some(Vec::new()));
    }
    let worth = |steps: u64| {
        db.query(
            "SELECT 1 FROM change_index
             WHERE relation = ? AND idx = ? AND part = ? AND vis = ?
               AND key > ? AND key < ?
             LIMIT 1 OFFSET ?",
            params![
                relation.relation.0,
                encode_index(window.index) as i64,
                window.partition,
                window.visibility,
                lower,
                upper,
                sql_position(steps.saturating_mul(ENTRIES_PER_STEP))?,
            ],
            |_| Ok(()),
        )
        .map(|found| !found.is_empty())
    };
    // Every position is a batch of its own, so a short range ends here.
    if positions > recent::BATCHES || !worth(positions)? {
        return Ok(None);
    }
    // Asking costs up to as much as it saves, so ask once for the whole sum.
    let Some((batches, steps)) = recent::missed_batches(snapshot, window)? else {
        return Ok(None);
    };
    if !worth(steps)? {
        return Ok(None);
    }
    recent::recent_changes(snapshot, relation, window, batches).map(Some)
}

impl Snapshot<'_> {
    /// The rows of one owner that changed after a position in the space
    /// partition, in any visibility class.
    pub fn changed_rows(
        &self,
        relation: RelationKey,
        owner: &RowId,
        after: u64,
    ) -> Result<BTreeSet<RowId>> {
        changed_rows(
            self.db(),
            self.change_schema(relation)?,
            relation,
            owner,
            after,
        )
    }

    /// Apply the same key ordering to a current or transient row that a
    /// durable change-index seek applies to a stored entry.
    pub fn in_change_window(
        &self,
        relation: RelationKey,
        row: &Row,
        prefix: &[Option<Value>],
        window: ChangeWindow<'_>,
    ) -> Result<bool> {
        if row.partition != window.partition
            || row.visibility.get(&window.index) != Some(&window.visibility)
        {
            return Ok(false);
        }
        if prefix.is_empty() && window.lower.is_empty() && window.upper.is_empty() {
            return Ok(true);
        }
        let schema = self.change_schema(relation)?;
        let access = schema
            .indexes
            .get(&index_name(window.index))
            .ok_or(Error::Format("Unknown change index"))?;
        let values: Vec<_> = access
            .keys
            .iter()
            .map(|&(column, _)| match column {
                Column::Field(field) => row.fields.get(&field).cloned(),
                Column::Owner => Some(Value::Ref(row.owner)),
                Column::Id => Some(Value::Ref(row.id)),
                Column::Occurrence => row.occurrence.clone().map(Value::Bytes),
            })
            .collect();
        if !values.starts_with(prefix) {
            return Ok(false);
        }
        let key = |v: &[Option<Value>]| Bound::new(relation, schema, access, v).map(|b| b.full);
        let current = key(&values)?;
        Ok((window.lower.is_empty() || current >= key(window.lower)?)
            && (window.upper.is_empty() || current <= key(window.upper)?))
    }
}

struct Bound {
    full: Vec<u8>,
    seek_len: usize,
}

impl Bound {
    fn new(
        relation: RelationKey,
        schema: &Schema,
        access: &Access,
        values: &[Option<Value>],
    ) -> Result<Self> {
        if values.len() != access.keys.len() {
            return Err(Error::Format(
                "Change range needs one value per index component",
            ));
        }
        Self::prefix(relation, schema, access, values)
    }

    fn prefix(
        relation: RelationKey,
        schema: &Schema,
        access: &Access,
        values: &[Option<Value>],
    ) -> Result<Self> {
        if values.len() > access.keys.len() {
            return Err(Error::Format("Too many change prefix components"));
        }
        let mut full = relation.lineage.0.to_vec();
        let mut seek_len = None;
        for (&(column, descending), value) in access.keys.iter().zip(values) {
            let (_, _, kind) = schema.column(column);
            let stored = value.as_ref().map(|value| kind.store(value)).transpose()?;
            let ordered = stored.as_deref().map(|bytes| kind.order_bytes(bytes));
            if ordered.is_some_and(|bytes| bytes.len() > BLOB_THRESHOLD) {
                // All long values sharing this prefix occupy one seek range.
                seek_len.get_or_insert(full.len() + 1 + 2 * BLOB_THRESHOLD);
            }
            key::append_ordered(&mut full, ordered, descending);
        }
        Ok(Self {
            seek_len: seek_len.unwrap_or(full.len()),
            full,
        })
    }

    fn seek(&self) -> &[u8] {
        &self.full[..self.seek_len]
    }

    fn ambiguous(&self, stored: &[u8]) -> bool {
        self.seek_len < self.full.len() && stored.starts_with(self.seek())
    }
}

fn full_key(
    db: &Database,
    blobs: &mut BlobCache,
    relation: RelationKey,
    access: &Access,
    stored: &[u8],
) -> Result<Vec<u8>> {
    let mut full = relation.lineage.0.to_vec();
    let mut remaining = stored
        .strip_prefix(full.as_slice())
        .ok_or(Error::Format("Change key has the wrong lineage"))?;
    for &(_, descending) in &access.keys {
        let component = key::take_ordered(&mut remaining, descending)?;
        if let Some(bytes) = component
            .as_deref()
            .filter(|bytes| bytes.len() > BLOB_THRESHOLD)
        {
            let column = column_key(bytes, None);
            key::append_ordered(
                &mut full,
                Some(load_column(db, blobs, &column)?),
                descending,
            );
        } else {
            key::append_ordered(&mut full, component.as_deref(), descending);
        }
    }
    if !remaining.is_empty() {
        return Err(Error::Format("Change key has extra components"));
    }
    Ok(full)
}

#[derive(Eq, Ord, PartialEq, PartialOrd)]
struct Entry {
    index: i64,
    partition: u32,
    visibility: LabelClassId,
    key: Vec<u8>,
}

#[derive(Default)]
pub(super) struct Keys(BTreeMap<Entry, BTreeMap<[u8; 32], Vec<u8>>>);

/// Registrations of the indexes whose changes readers follow.
pub(super) struct NamedIndexes(BTreeSet<String>);

/// The key in `meta` of an index that a reader has named.
fn named(relation: RelationKey, name: &str) -> String {
    let mut key = String::from("changes/");
    for byte in relation.lineage.0 {
        write!(key, "{byte:02x}").expect("writing to a String");
    }
    write!(key, "/{}/{}", relation.relation.0, name).expect("writing to a String");
    key
}

/// Ends the record of any index whose keys changed at publication.
pub(crate) fn forget_redefined_indexes(
    db: &Database,
    relation: RelationKey,
    prior: &Schema,
    next: &Schema,
) -> Result<()> {
    for (name, access) in &prior.indexes {
        if next.indexes.get(name) != Some(access) {
            db.execute("DELETE FROM meta WHERE k = ?", [named(relation, name)])?;
        }
    }
    Ok(())
}

impl NamedIndexes {
    pub(super) fn load(db: &Database) -> Result<Self> {
        let names = db.query("SELECT k FROM meta WHERE k GLOB 'changes/*'", [], |row| {
            row.get::<_, String>(0)
        })?;
        Ok(Self(names.into_iter().collect()))
    }

    fn contains(&self, relation: RelationKey, index: Index) -> bool {
        index == Index::Owner
            || !self.0.is_empty() && self.0.contains(&named(relation, &index_name(index)))
    }
}

impl Store {
    /// Records the changes of an index from now on, for a reader that catches
    /// up by its keys. The entries under the owner need no such call. This is a
    /// transaction of its own: within a commit, the position would say that the
    /// commit's own changes are recorded, and they are not.
    pub fn name_index(&mut self, relation: RelationKey, index: Index) -> Result<()> {
        self.write(|writer| {
            let db = writer.db();
            if NamedIndexes::load(db)?.contains(relation, index) {
                return Ok(());
            }
            let schema = load_schema(db, relation)?;
            if !schema.indexes.contains_key(&index_name(index)) {
                return Err(Error::Format("Unknown change index"));
            }
            let (head, _) = read_positions(db)?;
            let mut positions = head.partition_positions;
            positions.insert(0, head.space_position);
            let bytes = rmp_serde::to_vec(&positions)
                .map_err(|_| Error::Format("Invalid positions of a named index"))?;
            db.execute(
                "INSERT INTO meta VALUES (?, ?)",
                params![named(relation, &index_name(index)), bytes],
            )?;
            Ok(())
        })
    }
}

/// Builds bounded keys for change tracking. A lineage prefix distinguishes
/// independently allocated relation IDs in the same space.
pub(super) fn keys(
    relation: RelationKey,
    schema: &Schema,
    row: Option<&Row>,
    read: &NamedIndexes,
) -> Result<Keys> {
    let Some(row) = row else {
        return Ok(Keys::default());
    };
    schema
        .indexes
        .iter()
        .map(|(name, access)| (index_id(name), access))
        .filter(|&(index, _)| read.contains(relation, index))
        .map(|(index, access)| {
            let visibility = row
                .visibility
                .get(&index)
                .copied()
                .ok_or(Error::Format("A row is missing an index visibility class"))?;
            let mut encoded = relation.lineage.0.to_vec();
            let mut blobs = BTreeMap::new();
            for &(column, descending) in &access.keys {
                let (_, _, kind) = schema.column(column);
                let stored = match column {
                    Column::Field(field) => row
                        .fields
                        .get(&field)
                        .map(|value| kind.store(value))
                        .transpose()?,
                    Column::Owner => Some(row.owner.to_vec()),
                    Column::Id => Some(row.id.to_vec()),
                    Column::Occurrence => row.occurrence.clone(),
                };
                let ordered = stored.as_deref().map(|bytes| kind.order_bytes(bytes));
                if let Some(bytes) = ordered
                    && let Some(hash) = external_hash(bytes)
                {
                    let bounded = column_key(bytes, Some(hash));
                    // Component framing supplies the column's presence tag.
                    key::append_ordered(&mut encoded, Some(&bounded[1..]), descending);
                    blobs.entry(hash).or_insert_with(|| bytes.to_vec());
                } else {
                    key::append_ordered(&mut encoded, ordered, descending);
                }
            }
            Ok((
                Entry {
                    index: encode_index(index) as i64,
                    partition: row.partition,
                    visibility,
                    key: encoded,
                },
                blobs,
            ))
        })
        .collect::<Result<_>>()
        .map(Keys)
}

/// Records departures and arrivals. A row that retains its key still updates
/// the registered range, since a projected field can have changed.
pub(super) fn write(
    writer: &Writer<'_>,
    relation: RelationKey,
    id: &RowId,
    before: &Keys,
    after: &Keys,
    positions: &SpacePositions,
) -> Result<usize> {
    writer.write_op(|db| {
        let mut count = 0;
        for ((entry, blobs), op) in before
            .0
            .iter()
            .filter(|(entry, _)| !after.0.contains_key(entry))
            .map(|entry| (entry, -1))
            .chain(after.0.iter().map(|entry| (entry, 1)))
        {
            let position = if entry.partition == 0 {
                positions.space_position
            } else {
                positions
                    .partition_positions
                    .get(&entry.partition)
                    .copied()
                    .ok_or(Error::Format("No position for change-index partition"))?
            };
            // Retention can outlive this index's definition and sort directions.
            let hashes: Vec<u8> = blobs.keys().flatten().copied().collect();
            count += db.execute(
                "INSERT INTO change_index (relation, idx, part, vis, key, position, id, op, hashes)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
                params![
                    relation.relation.0,
                    entry.index,
                    entry.partition,
                    entry.visibility,
                    entry.key,
                    sql_position(position)?,
                    id,
                    op,
                    hashes,
                ],
            )?;
            for (hash, bytes) in blobs {
                let refs = db.query(
                    "INSERT INTO change_index_blobs (hash, refs) VALUES (?, 1)
                     ON CONFLICT(hash) DO UPDATE SET refs = refs + 1
                     WHERE refs < 9223372036854775807 RETURNING refs",
                    [hash],
                    |row| row.get::<_, u64>(0),
                )?;
                match refs.as_slice() {
                    [1] => retain_blob(db, hash, bytes)?,
                    [_] => {}
                    _ => return Err(Error::Format("Change index blob reference count overflow")),
                }
            }
        }
        Ok(count)
    })
}

/// As [`Snapshot::changed_rows`], for a table with `schema`.
pub(crate) fn changed_rows(
    db: &Database,
    schema: &Schema,
    relation: RelationKey,
    owner: &RowId,
    after: u64,
) -> Result<BTreeSet<RowId>> {
    let floor = oldest(db, 0)?;
    if after < floor {
        return Err(Error::BelowChangeFloor {
            partition: 0,
            floor,
        });
    }
    let access = schema
        .indexes
        .get(&index_name(Index::Owner))
        .ok_or(Error::Format("Unknown change index"))?;
    let key = Bound::new(relation, schema, access, &[Some(Value::Ref(*owner))])?.full;
    let index = encode_index(Index::Owner) as i64;
    let after = sql_position(after)?;
    let mut changed = BTreeSet::new();
    let mut last = -1i64;
    while let Some(class) = db
        .query(
            "SELECT vis FROM change_index WHERE relation = ? AND idx = ? AND part = 0
             AND vis > ? ORDER BY vis LIMIT 1",
            params![relation.relation.0, index, last],
            |row| row.get::<_, i64>(0),
        )?
        .pop()
    {
        crate::binding::check_wanted()?;
        changed.extend(db.query(
            "SELECT id FROM change_index WHERE relation = ? AND idx = ? AND part = 0
             AND vis = ? AND key = ? AND position > ?",
            params![relation.relation.0, index, class, key, after],
            |row| row.get::<_, RowId>(0),
        )?);
        last = class;
    }
    Ok(changed)
}

/// Returns the oldest cursor from which a partition can still catch up.
pub fn change_floor(snapshot: &Snapshot<'_>, partition: u32) -> Result<u64> {
    oldest(snapshot.db(), partition)
}

fn oldest(db: &Database, partition: u32) -> Result<u64> {
    let sql = "SELECT position FROM change_floors WHERE part = ?";
    let found = db.query(sql, [partition], |row| row.get(0))?.pop();
    Ok(found.unwrap_or(0))
}

/// Returns the oldest cursor from which a reader of this index can catch up.
/// No cursor reaches back to a change that was not recorded.
pub fn index_change_floor(
    snapshot: &Snapshot<'_>,
    relation: RelationKey,
    index: Index,
    partition: u32,
) -> Result<u64> {
    let floor = change_floor(snapshot, partition)?;
    if index == Index::Owner {
        return Ok(floor);
    }
    let record = snapshot.db().query(
        "SELECT v FROM meta WHERE k = ?",
        [named(relation, &index_name(index))],
        |row| row.get::<_, Vec<u8>>(0),
    )?;
    let Some(bytes) = record.first() else {
        return Ok(u64::MAX);
    };
    let positions: BTreeMap<u32, u64> = rmp_serde::from_slice(bytes)
        .map_err(|_| Error::Format("Invalid positions of a named index"))?;
    Ok(floor.max(positions.get(&partition).copied().unwrap_or(0)))
}

/// The last discarded batch supplies the exclusive catch-up cursor. A
/// partition can stay at the same position through many later batches.
pub(crate) fn advance_floors(db: &Database, mut header: crate::log::Header) -> Result<()> {
    header.partition_positions.insert(0, header.space_position);
    for (part, position) in header.partition_positions {
        if position != 0 {
            db.execute(
                "INSERT INTO change_floors VALUES (?, ?)
                 ON CONFLICT(part) DO UPDATE SET position = excluded.position
                 WHERE position < excluded.position",
                params![part, sql_position(position)?],
            )?;
        }
    }
    Ok(())
}

/// Walks a bounded page of the primary key. A secondary position index on
/// this WITHOUT ROWID table would duplicate every long key on each write.
/// If floors advance mid-scan, another pass covers the prefix already read.
pub(crate) fn trim_changes(db: &Database, floor: u64) -> Result<bool> {
    const LIMIT: usize = 32;
    let prior = db
        .query("SELECT floor FROM change_cursor", [], |row| {
            row.get::<_, u64>(0)
        })?
        .pop();
    let start = prior.unwrap_or(floor);
    let seek = if prior.is_some() {
        "WHERE (relation, idx, part, vis, key, position, id) >
               (SELECT relation, idx, part, vis, key, position, id FROM change_cursor)"
    } else {
        ""
    };
    let entries = db.query(
        &format!(
            "SELECT relation, idx, part, vis, key, position, id, hashes,
                   (SELECT position FROM change_floors WHERE part = change_index.part)
                  FROM change_index {seek}
                  ORDER BY relation, idx, part, vis, key, position, id LIMIT ?"
        ),
        [LIMIT],
        |row| {
            Ok((
                row.get::<_, u32>(0)?,
                row.get::<_, u64>(1)?,
                row.get::<_, u32>(2)?,
                row.get::<_, u32>(3)?,
                row.get::<_, Vec<u8>>(4)?,
                row.get::<_, i64>(5)?,
                row.get::<_, RowId>(6)?,
                row.get::<_, Option<Vec<u8>>>(7)?,
                row.get::<_, Option<i64>>(8)?,
            ))
        },
    )?;
    db.execute("DELETE FROM change_cursor", [])?;
    if entries.len() == LIMIT {
        let (relation, idx, part, vis, key, position, id, ..) = entries.last().unwrap();
        db.execute(
            "INSERT INTO change_cursor VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            params![relation, idx, part, vis, key, position, id, start],
        )?;
    } else if start == floor {
        db.execute(
            "INSERT OR REPLACE INTO meta VALUES ('changes_trimmed', ?)",
            [floor.to_le_bytes()],
        )?;
    }
    let more = entries.len() == LIMIT || start != floor;
    for (relation, idx, part, vis, key, position, id, hashes, through) in entries {
        if through.is_none_or(|through| position > through) {
            continue;
        }
        let hashes = match hashes {
            Some(hashes) => hashes,
            None => legacy_hashes(db, relation, idx, &key)?,
        };
        let (hashes, tail) = hashes.as_chunks::<32>();
        if !tail.is_empty() {
            return Err(Error::Format("Invalid change index blob hashes"));
        }
        for hash in hashes {
            if db.execute(
                "DELETE FROM change_index_blobs WHERE hash = ? AND refs = 1",
                [hash],
            )? == 1
            {
                retire_blob(db, hash)?;
            } else if db.execute(
                "UPDATE change_index_blobs SET refs = refs - 1 WHERE hash = ?",
                [hash],
            )? != 1
            {
                return Err(Error::Format("Missing change index blob reference"));
            }
        }
        db.execute(
            "DELETE FROM change_index WHERE relation = ? AND idx = ? AND part = ?
             AND vis = ? AND key = ? AND position = ? AND id = ?",
            params![relation, idx, part, vis, key, position, id],
        )?;
    }
    Ok(more)
}

fn legacy_hashes(db: &Database, relation: u32, idx: u64, key: &[u8]) -> Result<Vec<u8>> {
    let Some((lineage, mut remaining)) = key.split_first_chunk::<32>() else {
        return Err(Error::Format("Missing change key lineage"));
    };
    if remaining.len() < 2 * BLOB_THRESHOLD {
        return Ok(Vec::new());
    }
    let schema = load_schema(
        db,
        RelationKey {
            lineage: LineageId(*lineage),
            relation: RelationId(relation),
        },
    )?;
    let access = schema
        .indexes
        .iter()
        .find(|(name, _)| encode_index(index_id(name)) == idx)
        .ok_or(Error::Format("Missing legacy change index definition"))?
        .1;
    let mut hashes = BTreeSet::new();
    for &(_, descending) in &access.keys {
        if let Some(bytes) = key::take_ordered(&mut remaining, descending)?
            && bytes.len() > BLOB_THRESHOLD
        {
            hashes.insert(column_hash(&bytes)?);
        }
    }
    if !remaining.is_empty() {
        return Err(Error::Format("Change key has extra components"));
    }
    Ok(hashes.into_iter().flatten().collect())
}
