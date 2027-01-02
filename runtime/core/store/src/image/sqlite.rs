//! Loads an image from the rows visible in one SQLite snapshot.

use std::sync::Arc;

use crate::{
    binding::{self, Database, Snapshot, Store},
    schema::{
        RelationKey, Schema,
        packed::{Layout, Slot as Packed},
    },
    tables::Tables,
};

use super::{
    DeltaBatch, Error, Map, MemoryAccounting, MemoryImage, Positions, ReferenceLabels,
    RelationColumnSpec, RelationImage, Row, RowId, RowLabels, Slot,
};

const PRINCIPAL: &str = "SELECT principal FROM partitions WHERE part = ?";

impl Store {
    /// Returns the durable owner of a user partition.
    pub(crate) fn partition_principal(&self, part: u32) -> binding::Result<Option<[u8; 32]>> {
        Ok(self.db().query(PRINCIPAL, [part], |row| row.get(0))?.pop())
    }
}

impl Snapshot<'_> {
    /// Reads the collection size from the projection's complete relation
    /// when available. The caller supplies the root for this snapshot.
    pub fn collection_len_in(
        &self,
        root: &super::Root,
        relation: RelationKey,
        owner: &RowId,
    ) -> binding::Result<usize> {
        if let Some(count) = root
            .relation(relation)
            .and_then(|rows| rows.collection_len(owner))
        {
            binding::check_wanted()?;
            return Ok(count);
        }
        self.collection_len(relation, crate::binding::RowScope::space(*owner))
    }

    /// Returns the durable owner of a user partition visible in this snapshot.
    pub fn partition_principal(&self, part: u32) -> binding::Result<Option<[u8; 32]>> {
        Ok(self.db().query(PRINCIPAL, [part], |row| row.get(0))?.pop())
    }

    /// Reads the full durable position visible to this read transaction.
    pub fn image_positions(&self) -> binding::Result<Positions> {
        positions(self.db(), self)
    }
}

/// As [`Snapshot::image_positions`], for the tables of a snapshot of `db`.
pub(crate) fn positions(db: &Database, tables: &Tables<'_>) -> binding::Result<Positions> {
    // The reader clears its metadata when either SQLite's data version
    // or the local writer epoch changes, including writes without a batch.
    let reusable = tables.reader_version().is_some() && tables.stable_epoch().is_some();
    if reusable && let Some(head) = db.positions.borrow().as_ref() {
        binding::check_wanted()?;
        return Ok(head.clone());
    }
    let sql = "SELECT (SELECT v FROM meta WHERE k='generation'),
                      (SELECT v FROM meta WHERE k='batch'),
                      (SELECT v FROM meta WHERE k='space_position')";
    let (generation, batch, space_position) = db.query(sql, [], |row| {
        Ok((
            binding::counter(row, 0)?,
            binding::counter(row, 1)?,
            binding::counter(row, 2)?,
        ))
    })?[0];
    let partitions = db.query("SELECT part, position FROM partitions", [], |row| {
        Ok((row.get::<_, u32>(0)?, row.get::<_, u64>(1)?))
    })?;
    if partitions.iter().any(|&(part, _)| part == 0) {
        return Err(binding::Error::Format(
            "Space partition position belongs in metadata",
        ));
    }
    let head = Positions {
        generation,
        batch,
        space_position,
        partitions: partitions.into_iter().collect(),
    };
    if reusable {
        db.positions.replace(Some(head.clone()));
    }
    Ok(head)
}

/// A space's ordinary image loader. The binding's observed bulk reader takes
/// the underlying meter directly because it also owes its caller decoded rows.
#[derive(Clone)]
pub struct SpaceArena(pub(super) MemoryAccounting);

impl std::ops::Deref for SpaceArena {
    type Target = MemoryAccounting;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

fn convert(error: Error) -> binding::Error {
    crate::sequencer::image_error(error)
}

type Loaded = (Positions, Arc<RelationImage>);

/// A snapshot's physical table can change with the installed generation.
struct Scan {
    schema: Schema,
    table: String,
    estimate: usize,
}

impl Scan {
    /// Estimates a slot map node, dense header, visibility and field widths
    /// per row. A variable slot contributes an end offset and a hash. The
    /// builder checks actual capacities as sparse and inline values arrive.
    fn plan(
        snapshot: &Snapshot<'_>,
        key: RelationKey,
        spec: &RelationColumnSpec,
    ) -> binding::Result<Self> {
        let db = snapshot.db();
        let bytes = db
            .query(
                "SELECT schema FROM relation_schema WHERE lineage = ? AND relation = ?",
                rusqlite::params![key.lineage.0, key.relation.0],
                |row| row.get::<_, Vec<u8>>(0),
            )?
            .pop()
            .ok_or(binding::Error::Format("Missing relation schema"))?;
        let schema: Schema = rmp_serde::from_slice(&bytes)
            .map_err(|_| binding::Error::Format("Invalid relation schema"))?;
        let table = schema.table(key);
        let count = db.query(&format!("SELECT count(*) FROM {table}"), [], |row| {
            row.get::<_, usize>(0)
        })?[0];
        let estimate = spec.estimated_bytes(count);
        Ok(Self {
            schema,
            table,
            estimate,
        })
    }

    fn load(
        &self,
        arena: &MemoryAccounting,
        snapshot: &Snapshot<'_>,
        key: RelationKey,
        spec: &RelationColumnSpec,
        observed: Option<&dyn Fn(&Row) -> bool>,
    ) -> binding::Result<Loaded> {
        arena.check_room(self.estimate).map_err(convert)?;
        let positions = snapshot.image_positions()?;
        let path = snapshot
            .db()
            .run(|conn| Ok(conn.path().unwrap_or_default().to_owned()))?;
        let mut loaded = RelationImage::new::<true>(arena, key, spec).map_err(convert)?;
        // A superseded transaction can hold the last copy of a retired blob.
        // A private memory database has no path for an independent reader.
        let detached = path.is_empty() || positions.batch < arena.batch();
        if !detached {
            loaded
                .attach_blobs(&path, &self.schema, snapshot.db())
                .map_err(convert)?;
        }
        arena.check_room(0).map_err(convert)?;
        let blobs = loaded.blobs.clone();
        let mut ids = Vec::new();
        let mut append = |row, hashes: Vec<(u32, [u8; 32])>| -> binding::Result<()> {
            loaded.append_sorted(&mut ids, &[row]).map_err(convert)?;
            let slot = ids.last().expect("Appended row").1;
            for (field, hash) in hashes {
                loaded.set_hash(slot, field, &hash).map_err(convert)?;
            }
            arena
                .check_room(ids.len() * Map::<RowId, Slot>::node_bytes())
                .map_err(convert)
        };

        if observed.is_some() || detached {
            let schema = &self.schema;
            snapshot.scan_batches(key, |batch| {
                for row in batch {
                    let mut row = Row::from(row);
                    let mut hashes = Vec::new();
                    if !detached {
                        let cache = blobs
                            .as_ref()
                            .filter(|_| observed.is_some_and(|reuse| reuse(&row)));
                        for (&id, value) in &row.fields {
                            let def = &schema.fields[&id];
                            if (def.column && !def.kind.external_column())
                                || def.kind.fixed_width().is_some()
                            {
                                continue;
                            }
                            let bytes = def.kind.store(value)?;
                            if let Some(hash) = binding::external_hash(&bytes) {
                                hashes.push((id, hash));
                                if let Some(cache) = cache {
                                    cache.remember(arena, hash, bytes);
                                }
                            }
                        }
                        for (id, _) in &hashes {
                            row.fields.remove(id);
                        }
                    }
                    append(row, hashes)?;
                }
                Ok(())
            })?;
        } else {
            self.stream(snapshot, append)?;
        }
        loaded.finish_sorted(&ids).map_err(convert)?;
        arena.check_room(0).map_err(convert)?;
        Ok((positions, Arc::new(loaded)))
    }

    /// Streams the stored fields directly so a pass never decodes the blob
    /// payloads or collects the complete set of raw rows.
    fn stream(
        &self,
        snapshot: &Snapshot<'_>,
        mut append: impl FnMut(Row, Vec<(u32, [u8; 32])>) -> binding::Result<()>,
    ) -> binding::Result<()> {
        let Self { schema, table, .. } = self;
        let mut layouts = std::collections::BTreeMap::new();
        for (id, bytes) in snapshot.db().query(
            "SELECT layout, fields FROM layouts WHERE relation = ?",
            [table],
            |r| Ok((r.get::<_, u32>(0)?, r.get::<_, Vec<u8>>(1)?)),
        )? {
            let layout: Layout = rmp_serde::from_slice(&bytes)
                .map_err(|_| binding::Error::Format("Invalid packed layout"))?;
            layouts.insert(id, layout);
        }
        let sql = format!(
            "SELECT {} FROM {table} ORDER BY id",
            schema.value_columns().join(", ")
        );
        snapshot.db().scan(&sql, [], |raw| {
            let mut row = Row {
                id: raw.get(0)?,
                partition: raw.get(1)?,
                owner: raw.get(2)?,
                issuer: raw.get(3)?,
                labels: RowLabels {
                    declared: raw.get(4)?,
                    derived: raw.get(5)?,
                    integrity: raw.get(6)?,
                    existence: raw.get(7)?,
                    link: raw.get(8)?,
                },
                expiry: raw.get(9)?,
                version: raw.get(10)?,
                occurrence: raw.get(11)?,
                ..Default::default()
            };
            let payload: Vec<u8> = raw.get(12)?;
            let layout = layouts
                .get(&Layout::payload_layout(&payload)?)
                .ok_or(binding::Error::Format("Unknown packed layout"))?;
            let mut hashes = Vec::new();
            let mut decoded = Ok(());
            layout.slots(&payload, |field, kind, offset, value| match value {
                Packed::External(hash) => hashes.push((field, *hash)),
                Packed::Inline(bytes) => match kind.load(bytes) {
                    Ok(value) => {
                        row.fields.insert(field, value);
                    }
                    Err(_) => {
                        decoded = Err(binding::Error::BlobDecode {
                            offset,
                            check: "Invalid inline value",
                        })
                    }
                },
            })?;
            decoded?;
            let mut at = crate::schema::HEADER.len();
            for (&field, def) in &schema.fields {
                if def.column {
                    if let Some(bytes) = raw.get::<_, Option<Vec<u8>>>(at)? {
                        if def.kind.external_column() && bytes.len() > binding::BLOB_THRESHOLD + 1 {
                            let hash = binding::column_hash(&bytes[1..])?;
                            if binding::column_key(&bytes[1..], Some(hash)) != bytes {
                                return Err(binding::Error::Format("Invalid external column"));
                            }
                            hashes.push((field, hash));
                        } else {
                            let data = if def.kind.external_column() {
                                binding::load_column(
                                    snapshot.db(),
                                    &mut binding::BlobCache::default(),
                                    &bytes,
                                )?
                                .to_vec()
                            } else {
                                bytes
                            };
                            row.fields.insert(field, def.kind.load(&data)?);
                        }
                    }
                    at += 1;
                }
                if let Some(label) = raw.get(at)? {
                    row.field_labels.insert(field, label);
                }
                at += 1;
                if def.reference {
                    if let Some(bytes) = raw.get::<_, Option<[u8; 12]>>(at)? {
                        let word = |n: usize| {
                            u32::from_be_bytes(bytes[n..n + 4].try_into().expect("Label width"))
                        };
                        row.reference_labels.insert(
                            field,
                            ReferenceLabels {
                                link: word(0),
                                supplier: word(4),
                                requirement: word(8),
                            },
                        );
                    }
                    at += 1;
                }
            }
            for name in schema.indexes.keys() {
                row.visibility
                    .insert(crate::schema::index_id(name), raw.get(at)?);
                at += 1;
            }
            append(row, hashes)?;
            Ok(true)
        })
    }
}

impl SpaceArena {
    /// Streams the image at the snapshot's durable position.
    pub fn load_relation_from_snapshot(
        &self,
        snapshot: &Snapshot<'_>,
        key: RelationKey,
        spec: &RelationColumnSpec,
    ) -> binding::Result<Loaded> {
        Scan::plan(snapshot, key, spec)?.load(self, snapshot, key, spec, None)
    }

    /// Returns a meter that can outlive this image.
    pub fn meter(&self) -> MemoryAccounting {
        self.0.clone()
    }
}

impl MemoryAccounting {
    /// The binding's scan observer requests each fully decoded row as well.
    pub(crate) fn load_relation_from_snapshot(
        &self,
        snapshot: &Snapshot<'_>,
        key: RelationKey,
        spec: &RelationColumnSpec,
        cache_blobs: &dyn Fn(&Row) -> bool,
    ) -> binding::Result<Loaded> {
        Scan::plan(snapshot, key, spec)?.load(self, snapshot, key, spec, Some(cache_blobs))
    }
}

impl MemoryImage {
    /// Makes room in the next root before starting a synchronous pass.
    /// Accesses since the last load protect a relation for this turn.
    pub fn load_relation(
        &mut self,
        snapshot: &Snapshot<'_>,
        key: RelationKey,
        spec: &RelationColumnSpec,
    ) -> binding::Result<()> {
        self.require_durable().map_err(convert)?;
        if self.sequenced().relation(key).is_some() {
            return Ok(());
        }
        let scan = Scan::plan(snapshot, key, spec)?;
        let tick = self.arena.tick();
        if self.arena.check_room(scan.estimate).is_err() {
            self.drop_unused_relations(tick, 1).map_err(convert)?;
        }
        let load = |image: &mut Self| {
            let loaded = scan.load(&image.arena, snapshot, key, spec, None)?;
            image.install_loaded_relation(loaded, &[]).map_err(convert)
        };
        match load(self) {
            // Inline values and sparse chunks can exceed the estimate.
            Err(binding::Error::Format("budget"))
                if !self
                    .drop_unused_relations(tick, 1)
                    .map_err(convert)?
                    .is_empty() =>
            {
                load(self)?
            }
            result => result?,
        }
        self.advance_tick(tick.saturating_add(1));
        Ok(())
    }

    /// Installs a SQLite load after checking its observed position against the durable deltas.
    pub fn install_loaded_relation(
        &mut self,
        (base, loaded): (Positions, Arc<RelationImage>),
        catch_up: &[DeltaBatch],
    ) -> super::Result<()> {
        self.install_relation(loaded, &base, catch_up)
    }
}

impl From<binding::Row> for Row {
    fn from(row: binding::Row) -> Self {
        Self {
            id: row.id,
            partition: row.partition,
            owner: row.owner,
            issuer: row.issuer,
            labels: RowLabels {
                declared: row.labels.declared,
                derived: row.labels.derived,
                integrity: row.labels.integrity,
                existence: row.labels.existence,
                link: row.labels.link,
            },
            expiry: row.expiry.map(|t| t.0),
            version: row.version,
            occurrence: row.occurrence,
            fields: row.fields,
            field_labels: row.field_labels,
            reference_labels: row
                .reference_labels
                .into_iter()
                .map(|(id, labels)| {
                    (
                        id,
                        ReferenceLabels {
                            link: labels.link,
                            supplier: labels.supplier,
                            requirement: labels.requirement,
                        },
                    )
                })
                .collect(),
            visibility: row.visibility,
        }
    }
}
