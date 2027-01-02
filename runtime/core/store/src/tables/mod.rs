//! The tables of installed patterns: how they are made, and how their rows are
//! written, found through an index and read. This module has no file, log, lease
//! or thread of its own, so that the browser can use it as well as the server.

#![forbid(unsafe_code)]

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt, io,
};

use commonfabric_core_ir::plan::ExecutablePlan;

use crate::{
    image::Positions,
    schema::{Index, RelationKey, Schema, index_id, packed::Layout},
};

pub mod aggregate;
mod connection;
pub mod groups;
mod memory;
pub(crate) mod rows;
pub(crate) mod unwanted;

pub use connection::Work;
pub(crate) use connection::{Connection, Probe};
pub use memory::Memory;
pub(crate) use rows::*;
pub use rows::{ReferenceLabels, Row, RowLabels, RowScope, ScanBatch, ScanHeader, Window};

/// Errors from the store's schema, codec, or SQLite binding.
#[derive(Debug)]
pub enum Error {
    Sqlite(rusqlite::Error),
    Io(io::Error),
    Plan(commonfabric_core_ir::plan::CodecError),
    Packed(crate::schema::packed::InvalidPacked),
    Key(crate::schema::key::InvalidKey),
    Format(&'static str),

    /// A failed check and zero-based byte offset for a stored BLOB field.
    BlobDecode {
        offset: usize,
        check: &'static str,
    },

    MissingContribution(RelationKey),
    WritePoisoned,
    WalBudgetExceeded,
    TextIndexRetired,

    /// A failed commit may be recovered because WAL cleanup was unconfirmed.
    CommitOutcomeIndeterminate,

    /// Another store holds the space writer lock.
    SpaceLocked,

    /// A complete WAL header or frame failed validation.
    WalCorrupt {
        offset: u64,
    },

    /// Catch-up requires a fresh snapshot of this partition.
    BelowChangeFloor {
        partition: u32,
        floor: u64,
    },

    CheckpointBusy,
    CheckpointClosed,

    /// A commit needed the room in the log that this read kept from being
    /// reused. The same read can start again.
    ReadEnded,
    ReadersOpen,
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
            Self::BlobDecode { offset, check } => write!(formatter, "{check} at byte {offset}"),
            Self::MissingContribution(key) => write!(formatter, "Missing contribution in {key:?}"),
            Self::WritePoisoned => {
                formatter.write_str("A failed row operation aborted the write batch")
            }
            Self::WalBudgetExceeded => {
                formatter.write_str("A write transaction exceeded its WAL frame budget")
            }
            Self::TextIndexRetired => {
                formatter.write_str("Text search index retired during rebuild")
            }
            Self::CommitOutcomeIndeterminate => {
                formatter.write_str("The commit outcome is indeterminate until the store reopens")
            }
            Self::SpaceLocked => formatter.write_str("The space is locked by another writer"),
            Self::WalCorrupt { offset } => write!(formatter, "Corrupt SQLite WAL at byte {offset}"),
            Self::BelowChangeFloor { partition, floor } => write!(
                formatter,
                "Partition {partition} requires a fresh snapshot below position {floor}"
            ),
            Self::CheckpointBusy => {
                formatter.write_str("A read snapshot is holding back the WAL checkpoint")
            }
            Self::ReadEnded => formatter.write_str("The read ended to make room in the log"),
            Self::CheckpointClosed => formatter.write_str("The checkpoint connection has closed"),
            Self::ReadersOpen => formatter.write_str("Read connections are still open"),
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

#[derive(Clone, Default)]
pub(crate) struct Catalog {
    pub(crate) collaborative: bool,
    pub(crate) aggregates: BTreeMap<RelationKey, Vec<aggregate::Definition>>,
    pub(crate) schemas: BTreeMap<RelationKey, Schema>,
    pub(crate) layouts: BTreeMap<u32, (String, Layout)>,
}

impl Catalog {
    pub(crate) fn schema(&self, key: RelationKey) -> Result<&Schema> {
        self.schemas.get(&key).ok_or(Error::Format(
            "Relation is absent from the installed catalog",
        ))
    }

    pub(crate) fn layout(&self, relation: &str, id: u32) -> Result<&Layout> {
        self.layouts
            .get(&id)
            .filter(|(owner, _)| owner == relation)
            .map(|(_, layout)| layout)
            .ok_or(Error::Format("Unknown layout for this relation"))
    }
}

/// The tables that one reader sees, with the catalog that describes them.
pub struct Tables<'a> {
    pub(crate) shared: Option<Shared<'a>>,
    pub(crate) log: Option<&'a dyn Log>,
    pub(crate) observe: Option<Observer<'a>>,
    pub(crate) db: &'a Connection,
    pub(crate) catalog: &'a Catalog,
}

/// What a store says about the changes of its space. Tables in memory have no log.
pub(crate) trait Log {
    fn positions(&self, tables: &Tables<'_>) -> Result<Positions>;

    /// As [`Tables::changed_since`].
    fn changed_since(
        &self,
        tables: &Tables<'_>,
        relation: RelationKey,
        owner: &[u8; 32],
        position: u64,
    ) -> Result<Option<BTreeSet<[u8; 32]>>>;
}

/// What the readers of one open store share, as one of their snapshots sees it.
#[derive(Clone, Copy)]
pub(crate) struct Shared<'a> {
    pub(crate) reads: &'a aggregate::Combined,
    pub(crate) epoch: u64,
    pub(crate) reader: u64,
    /// SQLite's data version at an even epoch of a store with a file.
    pub(crate) data: Option<i64>,
}

impl<'a> Tables<'a> {
    pub(crate) fn new(db: &'a Connection, catalog: &'a Catalog) -> Self {
        Self {
            shared: None,
            log: None,
            observe: None,
            db,
            catalog,
        }
    }

    /// Identifies a file-backed reader and its SQLite data version within
    /// one open store. Pair this with the stable epoch to detect both
    /// external commits and local transactions across read marks.
    pub fn reader_version(&self) -> Option<(u64, i64)> {
        let shared = self.shared?;
        Some((shared.reader, shared.data?))
    }

    /// A local write without a sequencer entry can also invalidate a view.
    /// Never reuse an order across a racing commit at the same log position.
    pub fn stable_epoch(&self) -> Option<u64> {
        let Shared { reads, epoch, .. } = self.shared?;
        (epoch % 2 == 0 && reads.epoch() == epoch).then_some(epoch)
    }

    /// The generation of the store and the position of its space, if these tables
    /// have a log.
    pub fn position(&self) -> Result<Option<(u64, u64)>> {
        let head = self.log.map(|log| log.positions(self)).transpose()?;
        Ok(head.map(|head| (head.generation, head.space_position)))
    }

    /// The rows of one owner that changed after a position of the space, in any
    /// visibility class. Returns nothing if the log no longer has all of them.
    pub fn changed_since(
        &self,
        relation: RelationKey,
        owner: &[u8; 32],
        position: u64,
    ) -> Result<Option<BTreeSet<[u8; 32]>>> {
        self.log.map_or(Ok(None), |log| {
            log.changed_since(self, relation, owner, position)
        })
    }

    /// Accounts for one demand-built ordering, independently of decoded rows.
    pub fn record_combined_build(&self) {
        self.db.record_build();
    }

    /// The fields of the table, if they are not the ones that `def` declares.
    /// A later plan of the lineage can have added or removed some.
    pub fn other_fields(
        &self,
        key: RelationKey,
        def: &commonfabric_core_ir::plan::RelationDef,
    ) -> Option<BTreeSet<u32>> {
        let fields = &self.catalog.schemas.get(&key)?.fields;
        (!fields.keys().eq(def.fields.keys().map(|id| &id.0)))
            .then(|| fields.keys().copied().collect())
    }

    /// Whether a reader can use the indexes that `def` declares. A table has
    /// the indexes of the installed plan. An earlier plan can declare one that
    /// the table no longer has, or whose number now stands for another key. A
    /// relation without a table has no rows to find.
    pub fn has_indexes(
        &self,
        key: RelationKey,
        def: &commonfabric_core_ir::plan::RelationDef,
    ) -> bool {
        let Some(schema) = self.catalog.schemas.get(&key) else {
            return true;
        };
        def.indexes.iter().all(|(id, index)| {
            crate::schema::Access::declared(def, index).is_none_or(|access| {
                let name = crate::schema::index_name(Index::Declared(id.0));
                schema.indexes.get(&name) == Some(&access)
            })
        })
    }

    /// Whether the table has the fields and the indexes that `def` declares, and
    /// no others. The writer of a row gives each index of the table a class.
    pub fn follows(&self, key: RelationKey, def: &commonfabric_core_ir::plan::RelationDef) -> bool {
        let Some(schema) = self.catalog.schemas.get(&key) else {
            return true;
        };
        let stored = schema.indexes.keys();
        let stored = stored.filter(|name| matches!(index_id(name), Index::Declared(_)));
        let declared = def.indexes.values();
        let declared = declared.filter(|i| crate::schema::Access::declared(def, i).is_some());
        self.other_fields(key, def).is_none()
            && stored.count() == declared.count()
            && self.has_indexes(key, def)
    }

    /// Changes whenever a table or an index is added or removed. An index that
    /// comes back lacks the changes from the time without it.
    pub fn layout_version(&self) -> Result<u32> {
        let sql = "SELECT schema_version FROM pragma_schema_version";
        let version = self.db.query(sql, [], |row| row.get(0))?.pop();
        version.ok_or(Error::Format("Missing schema version"))
    }

    /// The physical indexes whose classes an event must supply.
    pub fn indexes(&self, key: RelationKey) -> Result<Vec<Index>> {
        Ok(self
            .catalog
            .schema(key)?
            .indexes
            .keys()
            .map(|name| index_id(name))
            .collect())
    }

    /// Returns all relation keys currently installed in the catalog.
    pub fn relations(&self) -> Vec<RelationKey> {
        self.catalog.schemas.keys().copied().collect()
    }
}

/// Returns the indexes of a table that a creation will install in this batch.
pub fn creation_indexes(
    plan: &ExecutablePlan,
    relation: commonfabric_core_ir::plan::RelationId,
) -> Result<Vec<Index>> {
    let schemas = Schema::derive(plan).map_err(Error::Format)?;
    let schema = schemas
        .get(&relation)
        .ok_or(Error::Format("Missing creation table"))?;
    Ok(schema.indexes.keys().map(|name| index_id(name)).collect())
}
