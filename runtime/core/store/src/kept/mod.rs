//! Durable materialization of kept query elements and their text projections.

use std::{cell::RefCell, collections::BTreeMap, fmt};

use commonfabric_core_ir::identity::Id;
use commonfabric_core_oplib::text::Text;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::{
    LabelClassId,
    binding::{Error, Result, Snapshot, Store, Writer},
    schema::{RelationKey, Value},
    search::{Document, Index, RowKey},
};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS kept_relations (
    lineage BLOB NOT NULL, relation INTEGER NOT NULL,
    indexes BLOB NOT NULL, ready INTEGER NOT NULL,
    PRIMARY KEY (lineage, relation)
) WITHOUT ROWID;
";
const OUT_OF_DATE: &str = "Kept collection needs a rebuild";
const MISSING_ELEMENT: &str = "Prior kept element is missing or differs";
const REBUILD_CHUNK: usize = 32;

/// One kept relation and its store-allocated, permanent text index IDs.
#[derive(Clone, Debug)]
pub struct Definition {
    pub key: RelationKey,
    pub indexes: BTreeMap<u32, usize>,
}

/// A row's contribution to a text index after its predicate and projection.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TextProjection {
    /// Class of the element's existence and every input observed by the
    /// search projection and predicate.
    pub contribution: LabelClassId,
    /// Canonical encoding of the index's equality-partition values.
    pub equality: Vec<u8>,
    /// Canonical text index keys in index field order.
    pub fields: Vec<Vec<u8>>,
}

/// One kept element, including the labels of its existence and columns.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Element {
    pub id: Id,
    pub position: u64,
    pub existence: LabelClassId,
    pub fields: BTreeMap<u32, Value>,
    pub field_labels: BTreeMap<u32, LabelClassId>,
    pub text: BTreeMap<u32, TextProjection>,
}

#[derive(Serialize, Deserialize)]
struct Payload<F, L, T> {
    position: u64,
    existence: LabelClassId,
    fields: F,
    field_labels: L,
    text: T,
}

impl Element {
    /// Returns this element's canonical payload bytes for rebuild comparisons.
    pub fn payload(&self) -> Result<Vec<u8>> {
        encode(&Payload {
            position: self.position,
            existence: self.existence,
            fields: &self.fields,
            field_labels: &self.field_labels,
            text: &self.text,
        })
    }

    pub(crate) fn decode(id: Id, bytes: &[u8]) -> Result<Self> {
        let payload: Payload<_, _, _> = decode(bytes)?;
        Ok(Self {
            id,
            position: payload.position,
            existence: payload.existence,
            fields: payload.fields,
            field_labels: payload.field_labels,
            text: payload.text,
        })
    }
}

impl Definition {
    fn table(&self) -> String {
        format!("kept_{}", crate::schema::table(self.key))
    }

    fn metadata(&self, db: &rusqlite::Connection) -> Result<Option<(Vec<u8>, bool)>> {
        let installed = db
            .prepare_cached("SELECT 1 FROM sqlite_schema WHERE name = 'kept_relations'")?
            .exists([])?;
        if !installed {
            return Ok(None);
        }
        Ok(db
            .prepare_cached(
                "SELECT indexes, ready FROM kept_relations WHERE lineage = ? AND relation = ?",
            )?
            .query_row(params![self.key.lineage.0, self.key.relation.0], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()?)
    }

    fn get(&self, db: &rusqlite::Connection, id: Id) -> Result<Option<Element>> {
        self.require(db, true)?;
        let table = self.table();
        db.prepare_cached(&format!("SELECT payload FROM {table} WHERE id = ?"))?
            .query_row([id.as_bytes()], |row| row.get::<_, Vec<u8>>(0))
            .optional()?
            .map(|bytes| Element::decode(id, &bytes))
            .transpose()
    }

    fn require(&self, db: &rusqlite::Connection, ready: bool) -> Result<()> {
        let expected = encode(&self.indexes)?;
        match self.metadata(db)? {
            Some((indexes, state)) if indexes == expected && state == ready => Ok(()),
            _ => Err(Error::Format(OUT_OF_DATE)),
        }
    }

    /// Returns the search key of an element in this relation.
    pub fn search_key(&self, id: Id) -> RowKey {
        let mut key = self.key.lineage.0.to_vec();
        key.extend_from_slice(id.as_bytes());
        RowKey {
            relation: self.key.relation.0,
            id: key,
        }
    }

    /// Resolves the element from a search hit in this relation.
    pub fn search_id(&self, key: &RowKey) -> Result<Id> {
        let id = key
            .id
            .strip_prefix(self.key.lineage.0.as_slice())
            .filter(|_| key.relation == self.key.relation.0)
            .and_then(|bytes| bytes.try_into().ok());
        id.map(Id::from_bytes)
            .ok_or(Error::Format("Text hit belongs to another kept relation"))
    }
}

/// One combined before/after transition for an element.
pub struct Change<'a> {
    pub before: Option<&'a Element>,
    pub after: Option<&'a Element>,
}

/// A source batch failed, or an inconsistent kept relation needed repair.
#[derive(Debug)]
pub enum CommitError {
    Store(Error),
    MissingElement {
        relation: RelationKey,
        repair: Result<()>,
    },
}

impl fmt::Display for CommitError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Store(error) => error.fmt(formatter),
            Self::MissingElement { relation, repair } => {
                write!(formatter, "{MISSING_ELEMENT} in {relation:?}")?;
                match repair {
                    Ok(()) => formatter.write_str(". Rebuilt from committed rows"),
                    Err(error) => write!(formatter, ". Rebuild failed: {error}"),
                }
            }
        }
    }
}

impl std::error::Error for CommitError {}

/// A write batch that can update kept elements alongside their source rows.
pub struct Batch<'writer, 'db> {
    writer: &'writer Writer<'db>,
    fault: RefCell<Option<Definition>>,
}

impl<'db> Batch<'_, 'db> {
    /// Returns the writer for source changes in this transaction.
    pub fn writer(&self) -> &Writer<'db> {
        self.writer
    }

    /// Applies the combined change for one kept relation.
    pub fn change(&self, definition: &Definition, changes: &[Change<'_>]) -> Result<()> {
        let result = apply(
            self.writer,
            definition,
            changes.iter().map(|change| (change.before, change.after)),
            true,
        );
        if matches!(result, Err(Error::Format(MISSING_ELEMENT))) {
            self.fault.replace(Some(definition.clone()));
        }
        result
    }
}

impl Store {
    /// Writes source rows and their kept changes in one transaction. On a
    /// missing removal, rolls back the batch, rebuilds from the committed
    /// snapshot, and reports the original fault and the repair result.
    pub fn write_kept<T>(
        &mut self,
        write: impl FnOnce(&Batch<'_, '_>) -> Result<T>,
        source: impl FnOnce(&Snapshot<'_>, &Definition) -> Result<Vec<Element>>,
    ) -> std::result::Result<T, CommitError> {
        let mut fault = None;
        let result = self.write(|writer| {
            let batch = Batch {
                writer,
                fault: RefCell::new(None),
            };
            let result = write(&batch);
            fault = batch.fault.into_inner();
            result
        });
        if let Some(definition) = fault {
            let repair = (|| {
                self.write(|writer| writer.begin_kept_rebuild(&definition))?;
                let rows = self
                    .reader()?
                    .read(|snapshot| source(snapshot, &definition))?;
                self.fill_kept(&definition, &rows)
            })();
            return Err(CommitError::MissingElement {
                relation: definition.key,
                repair,
            });
        }
        result.map_err(CommitError::Store)
    }

    /// Rebuilds a relation and its text indexes in bounded write batches.
    /// The source rows must come from the committed snapshot at rebuild start.
    pub fn rebuild_kept(&mut self, definition: &Definition, rows: &[Element]) -> Result<()> {
        self.write(|writer| writer.begin_kept_rebuild(definition))?;
        self.fill_kept(definition, rows)
    }

    fn fill_kept(&mut self, definition: &Definition, rows: &[Element]) -> Result<()> {
        for chunk in rows.chunks(REBUILD_CHUNK) {
            self.backfill_kept_chunk(definition, chunk)?;
        }
        self.write(|writer| writer.finish_kept_rebuild(definition))
    }

    fn backfill_kept_chunk(&mut self, definition: &Definition, rows: &[Element]) -> Result<()> {
        match self.write(|writer| writer.backfill_kept(definition, rows)) {
            Err(Error::WalBudgetExceeded) if rows.len() > 1 => {
                let (left, right) = rows.split_at(rows.len() / 2);
                self.backfill_kept_chunk(definition, left)?;
                self.backfill_kept_chunk(definition, right)
            }
            result => result,
        }
    }
}

/// The reserved save index records one receipt per batch. Both source
/// installations and guard refusals carry this entry in their own log.
#[derive(Clone, Serialize, Deserialize)]
pub struct SaveReceipt {
    id: [u8; 32],
    #[serde(with = "serde_bytes")]
    payload: Vec<u8>,
}

impl SaveReceipt {
    pub fn new(row: &Element) -> Result<Self> {
        Ok(Self {
            id: *row.id.as_bytes(),
            payload: row.payload()?,
        })
    }

    pub fn append(&self, writer: &Writer<'_>) -> Result<()> {
        let definition = Definition {
            key: RelationKey {
                lineage: commonfabric_core_ir::plan::LineageId(
                    *b"commonfabric-space-instance-v001",
                ),
                relation: commonfabric_core_ir::plan::RelationId(1),
            },
            indexes: Default::default(),
        };
        let row = Element::decode(Id::from_bytes(self.id), &self.payload)?;
        writer.record_space_change(|| crate::space::replay::Mutation::Save(self.clone()));
        if writer.db().run(|db| definition.metadata(db))?.is_none() {
            writer.begin_kept_rebuild(&definition)?;
            writer.finish_kept_rebuild(&definition)?;
        }
        apply(writer, &definition, [(None, Some(&row))], true)
    }
}

impl Writer<'_> {
    /// Reads one published element inside the installing transaction.
    pub fn kept_get(&self, definition: &Definition, id: Id) -> Result<Option<Element>> {
        self.write_op(|db| db.run(|db| definition.get(db, id)))
    }

    /// Replaces a reserved projection in one settlement, including its
    /// complete labeled image for later batch replay.
    pub fn publish_projection(&self, definition: &Definition, rows: &[Element]) -> Result<()> {
        if self.space_changes.borrow().is_some() {
            let image = rows
                .iter()
                .map(|row| Ok((*row.id.as_bytes(), row.payload()?)))
                .collect::<Result<Vec<_>>>()?;
            self.record_space_change(|| {
                crate::space::replay::Mutation::Projection(
                    definition.key.lineage.0,
                    definition.key.relation.0,
                    definition.indexes.clone(),
                    image,
                )
            });
        }
        self.begin_kept_rebuild(definition)?;
        self.backfill_kept(definition, rows)?;
        self.finish_kept_rebuild(definition)
    }

    /// Starts an offline rebuild. Readers use recomputation until publication.
    pub fn begin_kept_rebuild(&self, definition: &Definition) -> Result<()> {
        let previous = self.write_op(|db| db.run(|db| {
            db.pragma_update(None, "secure_delete", true)?;
            db.execute_batch(SCHEMA)?;
            let previous = definition.metadata(db)?
                .map(|(indexes, _)| decode::<BTreeMap<u32, usize>>(&indexes))
                .transpose()?.unwrap_or_default();
            let table = definition.table();
            db.execute_batch(&format!(
                "DROP TABLE IF EXISTS {table};
                 CREATE TABLE {table} (id BLOB PRIMARY KEY, payload BLOB NOT NULL) WITHOUT ROWID;"
            ))?;
            db.execute(
                "INSERT INTO kept_relations VALUES (?, ?, ?, 0)
                 ON CONFLICT (lineage, relation) DO UPDATE SET indexes = excluded.indexes, ready = 0",
                params![definition.key.lineage.0, definition.key.relation.0, encode(&definition.indexes)?],
            )?;
            Ok(previous)
        }))?;

        for (&id, &fields) in &previous {
            if !definition.indexes.contains_key(&id) {
                self.begin_text_rebuild(Index { id, fields })?;
            }
        }
        for (&id, &fields) in &definition.indexes {
            let index = Index { id, fields };
            if !previous.contains_key(&id) {
                self.create_text_index(index)?;
            }
            self.begin_text_rebuild(index)?;
        }
        Ok(())
    }

    /// Inserts a chunk of source-derived elements while the relation is offline.
    pub fn backfill_kept(&self, definition: &Definition, rows: &[Element]) -> Result<()> {
        apply(
            self,
            definition,
            rows.iter().map(|row| (None, Some(row))),
            false,
        )
    }

    /// Replays a combined source batch after its prior image has been backfilled.
    pub fn catch_up_kept_rebuild(
        &self,
        definition: &Definition,
        changes: &[Change<'_>],
    ) -> Result<()> {
        apply(
            self,
            definition,
            changes.iter().map(|change| (change.before, change.after)),
            false,
        )
    }

    /// Publishes the relation and its indexes after backfill has caught up.
    pub fn finish_kept_rebuild(&self, definition: &Definition) -> Result<()> {
        self.write_op(|db| {
            db.run(|db| {
                definition.require(db, false)?;
                db.execute(
                    "UPDATE kept_relations SET ready = 1 WHERE lineage = ? AND relation = ?",
                    params![definition.key.lineage.0, definition.key.relation.0],
                )?;
                Ok(())
            })
        })?;
        for (&id, &fields) in &definition.indexes {
            self.finish_text_rebuild(Index { id, fields })?;
        }
        Ok(())
    }
}

impl Snapshot<'_> {
    /// Reports whether this definition is published at this snapshot.
    pub fn kept_ready(&self, definition: &Definition) -> Result<bool> {
        let indexes = encode(&definition.indexes)?;
        self.db().run(|db| {
            Ok(definition
                .metadata(db)?
                .is_some_and(|(stored, ready)| ready && stored == indexes))
        })
    }

    /// Reads one kept element by identity in this snapshot.
    pub fn kept_get(&self, definition: &Definition, id: Id) -> Result<Option<Element>> {
        self.db().run(|db| definition.get(db, id))
    }

    /// Loads a kept search hit's original text from the ranking snapshot.
    pub fn kept_text_fields(
        &self,
        definition: &Definition,
        index: Index,
        hit: &RowKey,
    ) -> Result<Vec<Text>> {
        if definition.indexes.get(&index.id) != Some(&index.fields) {
            return Err(Error::Format("Text index belongs to another kept relation"));
        }
        let id = definition.search_id(hit)?;
        let element = self
            .kept_get(definition, id)?
            .ok_or(Error::Format(MISSING_ELEMENT))?;
        Projected::new(&element, index.id)
            .ok_or(Error::Format(
                "Kept element has no matching text projection",
            ))?
            .texts()
    }

    /// Reads a canonical rebuild comparison in identity order.
    pub fn kept_contents(&self, definition: &Definition) -> Result<Vec<([u8; 32], Vec<u8>)>> {
        self.db().run(|db| {
            definition.require(db, true)?;
            let table = definition.table();
            let mut statement =
                db.prepare(&format!("SELECT id, payload FROM {table} ORDER BY id"))?;
            Ok(statement
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?)
        })
    }
}

fn apply<'a>(
    writer: &Writer<'_>,
    definition: &Definition,
    changes: impl IntoIterator<Item = (Option<&'a Element>, Option<&'a Element>)>,
    ready: bool,
) -> Result<()> {
    let table = definition.table();
    writer.write_op(|db| {
        db.run(|db| {
            definition.require(db, ready)?;
            db.pragma_update(None, "secure_delete", true)?;
            Ok(())
        })
    })?;
    for (before, after) in changes {
        let Some(element) = before.or(after) else {
            continue;
        };
        writer.write_op(|db| {
            db.run(|db| {
                if before.into_iter().chain(after).any(|row| {
                    row.id != element.id
                        || row
                            .text
                            .keys()
                            .any(|id| !definition.indexes.contains_key(id))
                }) {
                    return Err(Error::Format(
                        "Kept change has a mismatched identity or index",
                    ));
                }
                let id = element.id.as_bytes();
                if let Some(old) = before {
                    let removed = db
                        .prepare_cached(&format!(
                            "DELETE FROM {table} WHERE id = ? AND payload = ?"
                        ))?
                        .execute(params![id, old.payload()?])?;
                    if removed != 1 {
                        return Err(Error::Format(MISSING_ELEMENT));
                    }
                }
                if let Some(new) = after {
                    db.prepare_cached(&format!("INSERT INTO {table} VALUES (?, ?)"))?
                        .execute(params![id, new.payload()?])?;
                }
                Ok(())
            })
        })?;
        let key = definition.search_key(element.id);
        for (&id, &fields) in &definition.indexes {
            let index = Index { id, fields };
            let before = before.and_then(|row| Projected::new(row, id));
            let after = after.and_then(|row| Projected::new(row, id));
            let docs = writer.write_op(|_| {
                Ok([
                    before.as_ref().map(|p| p.texts()).transpose()?,
                    after.as_ref().map(|p| p.texts()).transpose()?,
                ])
            })?;
            writer.change_text_index(
                index,
                before
                    .zip(docs[0].as_deref())
                    .map(|(p, fields)| p.document(&key, fields))
                    .as_ref(),
                after
                    .zip(docs[1].as_deref())
                    .map(|(p, fields)| p.document(&key, fields))
                    .as_ref(),
            )?;
        }
    }
    Ok(())
}

struct Projected<'a> {
    row: &'a Element,
    text: &'a TextProjection,
}

impl<'a> Projected<'a> {
    fn new(row: &'a Element, id: u32) -> Option<Self> {
        Some(Self {
            row,
            text: row.text.get(&id)?,
        })
    }

    fn texts(&self) -> Result<Vec<Text>> {
        self.text
            .fields
            .iter()
            .map(|bytes| {
                Text::from_index_key(bytes).map_err(|_| Error::Format("Invalid kept index text"))
            })
            .collect()
    }

    fn document(self, key: &'a RowKey, fields: &'a [Text]) -> Document<'a> {
        Document {
            key,
            fields,
            position: self.row.position,
            existence: self.row.existence,
            contribution: self.text.contribution,
            equality: &self.text.equality,
            tested: &[],
        }
    }
}

fn encode(value: &impl Serialize) -> Result<Vec<u8>> {
    rmp_serde::to_vec(value).map_err(|_| Error::Format("Kept encoding failed"))
}

fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    rmp_serde::from_slice(bytes).map_err(|_| Error::Format("Invalid kept payload"))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering::Relaxed;

    use commonfabric_core_ir::plan::{LineageId, RelationId};

    use super::*;

    #[test]
    fn a_read_of_a_kept_row_prepares_no_statement_again() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(SCHEMA).unwrap();
        let definition = Definition {
            key: RelationKey {
                lineage: LineageId([1; 32]),
                relation: RelationId(2),
            },
            indexes: BTreeMap::new(),
        };
        let prepared = crate::binding::count_prepared(&db);
        assert!(definition.metadata(&db).unwrap().is_none());
        assert!(prepared.swap(0, Relaxed) > 0);
        assert!(definition.metadata(&db).unwrap().is_none());
        assert_eq!(prepared.load(Relaxed), 0);
    }
}
