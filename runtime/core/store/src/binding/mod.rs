//! Opens a space, applies plan schemas atomically, and reads durable snapshots.

mod checkpoint;
mod connection;
mod probe;
mod read_gate;
mod rows;

use std::{
    collections::BTreeMap,
    ffi::OsString,
    fmt, io,
    path::{Path, PathBuf},
    sync::Arc,
};

use commonfabric_core_ir::plan::{
    ExecutablePlan, LineageId, RelationId, encode_executable, executable_hash,
};
use rusqlite::{OpenFlags, Transaction, TransactionBehavior, params};

use crate::schema::{Index, METADATA, RelationKey, Schema, index_id, packed::Layout, table};

use self::{
    checkpoint::{BACKPRESSURE_PAGES, CHECKPOINT_PAGES, Checkpointer},
    connection::Database,
    read_gate::ReadGate,
};

pub use connection::Work;
pub use rows::{ReferenceLabels, Row, RowLabels, Window};

const WAL_HEADER: u64 = 32;
const WAL_FRAME_HEADER: u64 = 24;
const FORMAT: &[u8] = b"1";

/// Maximum WAL pages for request-length readers and batches of up to 512 WAL
/// frames. The writer applies backpressure before beginning at 512 frames.
pub const WAL_PAGE_BOUND: u64 = 1024;

/// Errors from the store's schema, codec, or SQLite binding.
#[derive(Debug)]
pub enum Error {
    Sqlite(rusqlite::Error),
    Io(io::Error),
    Plan(commonfabric_core_ir::plan::CodecError),
    Packed(crate::schema::packed::InvalidPacked),
    Key(crate::schema::key::InvalidKey),
    Format(&'static str),
    CheckpointBusy,
    CheckpointClosed,
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sqlite(error) => error.fmt(formatter),
            Self::Io(error) => error.fmt(formatter),
            Self::Plan(error) => error.fmt(formatter),
            Self::Packed(error) => error.fmt(formatter),
            Self::Key(error) => error.fmt(formatter),
            Self::Format(message) => formatter.write_str(message),
            Self::CheckpointBusy => {
                formatter.write_str("A read snapshot is holding back the WAL checkpoint")
            }
            Self::CheckpointClosed => formatter.write_str("The checkpoint connection has closed"),
        }
    }
}

impl std::error::Error for Error {}

macro_rules! conversions {
    ($($variant:ident: $ty:ty),+ $(,)?) => {
        $(impl From<$ty> for Error {
            fn from(error: $ty) -> Self {
                Self::$variant(error)
            }
        })+
    };
}

conversions! {
    Sqlite: rusqlite::Error,
    Io: io::Error,
    Plan: commonfabric_core_ir::plan::CodecError,
    Packed: crate::schema::packed::InvalidPacked,
    Key: crate::schema::key::InvalidKey,
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Default)]
struct Catalog {
    schemas: BTreeMap<RelationKey, Schema>,
    layouts: BTreeMap<u32, (String, Layout)>,
}

impl Catalog {
    fn load(db: &Database) -> Result<Self> {
        let mut catalog = Self::default();
        for (lineage, relation, schema) in db.query(
            "SELECT lineage, relation, schema FROM relation_schema",
            [],
            |row| {
                Ok((
                    row.get::<_, [u8; 32]>(0)?,
                    row.get(1)?,
                    row.get::<_, Vec<u8>>(2)?,
                ))
            },
        )? {
            let key = RelationKey {
                lineage: LineageId(lineage),
                relation: RelationId(relation),
            };
            catalog.schemas.insert(key, from_bytes(&schema)?);
        }
        for (id, relation, fields) in
            db.query("SELECT layout, relation, fields FROM layouts", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get::<_, Vec<u8>>(2)?))
            })?
        {
            let layout: Layout = from_bytes(&fields)?;
            if layout.id() != id {
                return Err(Error::Format(
                    "Packed layout ID differs from its catalog key",
                ));
            }
            catalog.layouts.insert(id, (relation, layout));
        }
        Ok(catalog)
    }

    fn schema(&self, key: RelationKey) -> Result<&Schema> {
        self.schemas.get(&key).ok_or(Error::Format(
            "Relation is absent from the installed catalog",
        ))
    }

    fn layout(&self, relation: &str, id: u32) -> Result<&Layout> {
        self.layouts
            .get(&id)
            .filter(|(owner, _)| owner == relation)
            .map(|(_, layout)| layout)
            .ok_or(Error::Format("Unknown layout for this relation"))
    }
}

/// A space's single sequencer connection and its checkpoint worker.
pub struct Store {
    db: Database,
    checkpointer: Checkpointer,
    catalog: Catalog,
    path: PathBuf,
    page_size: u64,
    readers: Arc<ReadGate>,
}

impl Store {
    /// Opens a file-backed space and initializes the format if it is new.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_owned();
        let db = Database::open(
            &path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
        )?;
        let mode = db.query("PRAGMA journal_mode = WAL", [], |row| {
            row.get::<_, String>(0)
        })?;
        if mode.as_slice() != ["wal"] {
            return Err(Error::Format(
                "A file-backed SQLite database in WAL mode is required",
            ));
        }
        let sizes = db.query("PRAGMA page_size", [], |row| row.get(0))?;
        let [page_size] = sizes.as_slice() else {
            return Err(Error::Format("Missing SQLite page size"));
        };
        let page_size = *page_size;
        db.db.pragma_update(None, "cache_spill", false)?;
        db.db
            .pragma_update(None, "journal_size_limit", wal_bound_bytes(page_size))?;
        probe::watch_wal(&db.db);
        transaction(&db, |db| {
            db.batch(METADATA)?;
            db.execute(
                "INSERT OR IGNORE INTO meta (k, v) VALUES ('format', ?)",
                [FORMAT],
            )?;
            let versions = db.query("SELECT v FROM meta WHERE k = 'format'", [], |row| {
                row.get::<_, Vec<u8>>(0)
            })?;
            if versions.as_slice() != [FORMAT] {
                return Err(Error::Format("Unsupported store format"));
            }
            Ok(())
        })?;
        let catalog = Catalog::load(&db)?;
        let checkpointer = Checkpointer::start(&path)?;
        let store = Self {
            db,
            checkpointer,
            catalog,
            path,
            page_size,
            readers: Arc::default(),
        };
        if store.wal_bytes()? >= wal_bound_bytes(page_size) {
            store.reset_wal()?;
        }
        store.db.take_work();
        Ok(store)
    }

    /// Installs a plan. Existing keys retain their visibility classes.
    pub fn install_plan(&mut self, plan: &ExecutablePlan) -> Result<()> {
        self.install_plan_with_visibility(plan, |_, _, _| {
            Err(Error::Format(
                "A new index on existing rows needs visibility classes",
            ))
        })
    }

    /// Installs a plan, computing visibility for changed indexes on existing rows.
    /// The callback runs inside the schema transaction.
    pub fn install_plan_with_visibility(
        &mut self,
        plan: &ExecutablePlan,
        mut visibility: impl FnMut(RelationKey, Index, &Row) -> Result<crate::LabelClassId>,
    ) -> Result<()> {
        let schemas = Schema::derive(plan).map_err(Error::Format)?;
        let executable = encode_executable(plan)?;
        let hash = executable_hash(plan)?;
        let catalog = self.transact(|db, old| {
            let mut catalog = Catalog {
                schemas: old.schemas.clone(),
                layouts: old.layouts.clone(),
            };
            for (relation, mut schema) in schemas {
                let key = RelationKey { lineage: plan.header.lineage, relation };
                let table = table(key);
                let prior = old.schemas.get(&key);
                let packed = schema.fields.iter()
                    .filter_map(|(&field, def)| (!def.column).then_some((field, def.kind)))
                    .collect();
                if let Some(previous) = prior
                    && old.layout(&table, previous.layout)?.fields() == &packed
                {
                    schema.layout = previous.layout;
                } else {
                    schema.layout = catalog.layouts.last_key_value().map_or(Some(1), |(&id, _)| id.checked_add(1))
                        .ok_or(Error::Format("Packed layout ID exhausted"))?;
                    let layout = Layout::new(schema.layout, packed);
                    db.execute("INSERT INTO layouts VALUES (?, ?, ?)", params![schema.layout, table, to_bytes(&layout)?])?;
                    catalog.layouts.insert(schema.layout, (table.clone(), layout));
                }
                if prior == Some(&schema) {
                    continue;
                }
                match prior {
                    None => {
                        db.batch(&schema.create_table(&table))?;
                        for ddl in schema.create_indexes(&table) {
                            db.batch(&ddl)?;
                        }
                    }
                    Some(previous) => migrate(db, &catalog, &table, key, previous, &schema, &mut visibility)?,
                }
                db.execute(
                    "INSERT INTO relation_schema VALUES (?, ?, ?) ON CONFLICT DO UPDATE SET schema = excluded.schema",
                    params![key.lineage.0, key.relation.0, to_bytes(&schema)?],
                )?;
                catalog.schemas.insert(key, schema);
            }
            db.execute("INSERT OR IGNORE INTO plans VALUES (?, ?)", params![hash.0, executable])?;
            Ok(catalog)
        })?;
        self.catalog = catalog;
        Ok(())
    }

    /// Commits a batch of relation writes atomically.
    pub fn write<T>(&mut self, write: impl FnOnce(&Writer<'_>) -> Result<T>) -> Result<T> {
        self.transact(|db, catalog| write(&Writer { db, catalog }))
    }

    /// Opens a separate read-only connection to the same space.
    pub fn reader(&self) -> Result<Reader> {
        Reader::open(&self.path, self.readers.clone())
    }

    /// Returns work observed on the writer connection and resets its counters.
    pub fn take_work(&self) -> Work {
        self.db.take_work()
    }

    /// Returns observed work from the dedicated checkpoint connection and resets its counters.
    pub fn take_checkpoint_work(&self) -> Result<Work> {
        self.checkpointer.take_work()
    }

    /// Returns the current allocated WAL file length.
    pub fn wal_bytes(&self) -> Result<u64> {
        let mut wal = OsString::from(self.path.as_os_str());
        wal.push("-wal");
        match std::fs::metadata(wal) {
            Ok(metadata) => Ok(metadata.len()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(0),
            Err(error) => Err(error.into()),
        }
    }

    /// Returns the WAL test bound in bytes for this file's SQLite page size.
    pub fn wal_bound_bytes(&self) -> u64 {
        wal_bound_bytes(self.page_size)
    }

    /// Parks the space after checkpointing its WAL on the checkpoint connection.
    pub fn park(self) -> Result<()> {
        let _pause = self.readers.pause()?;
        self.checkpointer.truncate()?;
        self.readers.close();
        Ok(())
    }

    fn reset_wal(&self) -> Result<()> {
        let _pause = self.readers.pause()?;
        self.checkpointer.truncate()
    }

    fn transact<T>(&mut self, f: impl FnOnce(&Database, &Catalog) -> Result<T>) -> Result<T> {
        let high_water =
            WAL_HEADER + u64::from(BACKPRESSURE_PAGES) * (self.page_size + WAL_FRAME_HEADER);
        if self.wal_bytes()? >= high_water {
            self.reset_wal()?;
        }
        probe::take_wal_frames();
        let result = transaction(&self.db, |db| f(db, &self.catalog));
        if probe::take_wal_frames() >= CHECKPOINT_PAGES {
            self.checkpointer.passive();
        }
        result
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        self.readers.close();
    }
}

fn wal_bound_bytes(page_size: u64) -> u64 {
    WAL_HEADER + WAL_PAGE_BOUND * (page_size + WAL_FRAME_HEADER)
}

/// A batch in progress. Dropping or returning an error rolls the whole batch back.
pub struct Writer<'a> {
    db: &'a Database,
    catalog: &'a Catalog,
}

/// A connection that can hold a stable read snapshot for one request.
pub struct Reader {
    db: Database,
    catalog: Option<(i64, Catalog)>,
    gate: Arc<ReadGate>,
}

impl Reader {
    fn open(path: &Path, gate: Arc<ReadGate>) -> Result<Self> {
        Ok(Self {
            db: Database::open(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?,
            catalog: None,
            gate,
        })
    }

    /// Runs one request inside a read transaction.
    pub fn read<T>(&mut self, f: impl FnOnce(&Snapshot<'_>) -> Result<T>) -> Result<T> {
        let _request = self.gate.enter()?;
        let tx = Transaction::new_unchecked(&self.db.db, TransactionBehavior::Deferred)?;
        let versions = self
            .db
            .query("PRAGMA schema_version", [], |row| row.get(0))?;
        let [version] = versions.as_slice() else {
            return Err(Error::Format("Missing SQLite schema version"));
        };
        if self
            .catalog
            .as_ref()
            .is_none_or(|(previous, _)| previous != version)
        {
            self.catalog = Some((*version, Catalog::load(&self.db)?));
        }
        let (_, catalog) = self.catalog.as_ref().expect("loaded snapshot catalog");
        let result = f(&Snapshot {
            db: &self.db,
            catalog,
        });
        tx.rollback()?;
        result
    }

    /// Returns work observed on this reader connection and resets its counters.
    pub fn take_work(&self) -> Work {
        self.db.take_work()
    }
}

/// The catalog and rows visible inside one read transaction.
pub struct Snapshot<'a> {
    db: &'a Database,
    catalog: &'a Catalog,
}

fn transaction<T>(db: &Database, f: impl FnOnce(&Database) -> Result<T>) -> Result<T> {
    let tx = db.run(|connection| {
        Ok(Transaction::new_unchecked(
            connection,
            TransactionBehavior::Immediate,
        )?)
    })?;
    match f(db) {
        Ok(output) => {
            db.run(|_| Ok(tx.commit()?))?;
            db.record_commit();
            Ok(output)
        }
        Err(error) => {
            db.run(|_| Ok(tx.rollback()?))?;
            Err(error)
        }
    }
}

fn migrate(
    db: &Database,
    catalog: &Catalog,
    table: &str,
    key: RelationKey,
    previous: &Schema,
    schema: &Schema,
    visibility: &mut impl FnMut(RelationKey, Index, &Row) -> Result<crate::LabelClassId>,
) -> Result<()> {
    if previous.fields.iter().any(|(id, field)| {
        schema
            .fields
            .get(id)
            .is_none_or(|next| next.kind != field.kind)
    }) {
        return Err(Error::Format(
            "Removing fields or changing their encoding requires a lifecycle migration",
        ));
    }
    let add_only = previous
        .fields
        .iter()
        .all(|(field, def)| schema.fields.get(field) == Some(def))
        && previous.indexes == schema.indexes
        && schema
            .fields
            .iter()
            .all(|(id, field)| field.path.is_none() || previous.fields.contains_key(id));
    if add_only {
        for (&field, def) in &schema.fields {
            if previous.fields.contains_key(&field) {
                continue;
            }
            db.batch(&format!("ALTER TABLE {table} ADD COLUMN l_{field} INTEGER"))?;
            if def.column {
                db.batch(&format!("ALTER TABLE {table} ADD COLUMN f_{field} BLOB"))?;
            }
            if def.reference {
                db.batch(&format!("ALTER TABLE {table} ADD COLUMN k_{field} BLOB"))?;
            }
        }
        return Ok(());
    }
    let staged = format!("{table}_migration");
    db.batch(&schema.create_table(&staged))?;
    let select = format!(
        "SELECT {} FROM {table}",
        previous.value_columns().join(", ")
    );
    for raw in rows::select_rows(db, &select, [], previous)? {
        let mut row = raw.decode(db, catalog, table, previous)?;
        row.fields
            .retain(|field, _| schema.fields.contains_key(field));
        row.field_labels
            .retain(|field, _| schema.fields.contains_key(field));
        row.reference_labels
            .retain(|field, _| schema.fields.get(field).is_some_and(|def| def.reference));
        schema
            .separate_nested(&mut row.fields)
            .map_err(Error::Format)?;
        for (name, index) in &schema.indexes {
            if previous.indexes.get(name) != Some(index) {
                row.visibility
                    .insert(index_id(name), visibility(key, index_id(name), &row)?);
            }
        }
        row.visibility.retain(|index, _| {
            schema
                .indexes
                .contains_key(&crate::schema::index_name(*index))
        });
        rows::upsert(db, catalog, table, &staged, schema, &row)?;
        rows::release_payload(db, catalog, table, &raw.payload)?;
    }
    db.batch(&format!(
        "DROP TABLE {table}; ALTER TABLE {staged} RENAME TO {table}"
    ))?;
    for ddl in schema.create_indexes(table) {
        db.batch(&ddl)?;
    }
    Ok(())
}

fn from_bytes<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    rmp_serde::from_slice(bytes).map_err(|_| Error::Format("Invalid catalog bytes"))
}

fn to_bytes<T: serde::Serialize>(value: &T) -> Result<Vec<u8>> {
    rmp_serde::to_vec(value).map_err(|_| Error::Format("Catalog encoding failed"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn t_store_7_configures_every_connection_after_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings");
        for _ in 0..2 {
            let mut store = Store::open(&path).unwrap();
            let reader = store.reader().unwrap();
            // Open another connection through exactly the same path as the worker.
            let checkpoint = Database::open(&path, OpenFlags::SQLITE_OPEN_READ_WRITE).unwrap();
            for db in [&store.db, &reader.db, &checkpoint] {
                let mode = db
                    .query("PRAGMA journal_mode", [], |row| row.get::<_, String>(0))
                    .unwrap();
                assert_eq!(mode, ["wal"]);
                for (pragma, expected) in [
                    ("synchronous", 2),
                    ("busy_timeout", 2_000),
                    ("wal_autocheckpoint", 0),
                    #[cfg(target_os = "macos")]
                    ("fullfsync", 1),
                    #[cfg(target_os = "macos")]
                    ("checkpoint_fullfsync", 1),
                ] {
                    assert_eq!(
                        db.query(&format!("PRAGMA {pragma}"), [], |row| row.get::<_, i64>(0))
                            .unwrap(),
                        [expected],
                        "{pragma}",
                    );
                }
            }
            drop(reader);
            drop(checkpoint);
            store
                .transact(|db, _| {
                    db.execute(
                        "INSERT OR REPLACE INTO meta VALUES ('durability', ?)",
                        [b"confirmed"],
                    )?;
                    Ok(())
                })
                .unwrap();
            store.park().unwrap();
        }
    }
}
