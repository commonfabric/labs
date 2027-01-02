//! STORE-90 pins a parked snapshot in a read-only SQLite transaction.

use super::*;
use crate::sequencer::{BatchLimits, SequencerState};

/// Whether no batch has moved the positions of the store at `path`. This also
/// holds for a database without tables. Fails for a file that is no database,
/// and for a WAL that lacks a synced commit, since that commit can have moved
/// them. Unlike [`Store::open`], this changes neither the database nor its WAL.
pub fn is_unused(path: impl AsRef<Path>) -> Result<bool> {
    let path = path.as_ref();
    wal::inspect(path)?;
    let db = Database::connect(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.keep_wal_on_close()?;
    let any = |sql| Ok::<_, Error>(!db.query(sql, [], |_| Ok(()))?.is_empty());
    Ok(!any("SELECT 1 FROM sqlite_schema LIMIT 1")?
        || !any("SELECT 1 FROM partitions
             UNION ALL
             SELECT 1 FROM meta
             WHERE k IN ('generation', 'batch', 'space_position') AND v <> zeroblob(8)
             LIMIT 1")?)
}

pub struct ParkedRead {
    db: Database,
    catalog: Catalog,
    path: PathBuf,
    head: SpacePositions,
}

impl ParkedRead {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().canonicalize()?;
        // An empty WAL holds nothing to recover. A connection that parks the
        // space empties the WAL before it deletes the index, and one that
        // opens the space creates the index before it writes to the WAL.
        let index = lock::sidecar(&path, "-shm");
        let has_content = || match std::fs::metadata(lock::sidecar(&path, "-wal")) {
            Ok(wal) => Ok(wal.len() != 0),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        };
        if !index.try_exists()? && has_content()? && !index.try_exists()? {
            return Err(Error::Format("WAL requires recovery before a parked read"));
        }
        // SQLite pins the WAL read mark across checkpoints. An immutable
        // connection would miss a concurrent writer replacing main-file pages.
        let mut db = Database::open(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.keep_wal_on_close()?;
        db.batch("BEGIN DEFERRED")?;
        if !current_metadata(&db, true)? {
            return Err(Error::Format("Parked space requires migration"));
        }
        db.partial_projections = !projection_indexes_ready(&db)?;
        // Pin the SQLite read mark before inspecting committed WAL frames.
        db.record_wal_validation(wal::inspect(&path)?);
        let head = crate::sequencer::check_positions(&db)?;
        let catalog = Catalog::load(&db)?;
        db.let_reads_end()?;
        Ok(Self {
            db,
            catalog,
            path,
            head,
        })
    }

    pub fn snapshot(&self) -> Snapshot<'_> {
        Snapshot {
            combined: None,
            observe: None,
            db: &self.db,
            catalog: &self.catalog,
        }
    }

    pub fn head(&self) -> &SpacePositions {
        &self.head
    }
    pub fn take_work(&self) -> Work {
        self.db.take_with_blobs()
    }

    /// Identify the file and the last writer that claimed it. A maintenance
    /// commit advances the epoch even when the sequencer positions stay put.
    pub fn writer_version(&self) -> Result<([u8; 32], u64)> {
        Ok((
            self.db.identity()?.instance_id,
            crate::log::meta(&self.db, "writer_epoch")?,
        ))
    }

    /// Recheck identity and positions under the exclusive lock before claiming
    /// the epoch. A concurrent change forces a retry.
    fn upgrade(self) -> Result<Store> {
        let identity = self.db.identity()?;
        let head = self.head.clone();
        let epoch = crate::log::meta(&self.db, "writer_epoch")?;
        let path = self.path.clone();
        drop(self);
        let store = Store::open_locked(&path, Some(head.generation), true)?;
        if epoch != crate::log::meta(&store.db, "writer_epoch")?
            || identity != store.db.identity()?
            || crate::sequencer::check_positions(&store.db)? != head
        {
            return Err(Error::Format("Parked head changed during promotion"));
        }
        Ok(store)
    }

    pub fn promote(self, limits: BatchLimits) -> Result<(Store, SequencerState)> {
        let mut store = self.upgrade()?;
        // RESTART waits for readers of existing frames. Promotion can
        // append the epoch to that WAL while their snapshots remain pinned.
        let state = SequencerState::open(&mut store, limits)?;
        Ok((store, state))
    }

    /// A single maintenance turn can claim its epoch in the transaction
    /// that writes the derived projection and its watermarks.
    pub fn catch_up(self, write: impl FnOnce(&Writer<'_>) -> Result<()>) -> Result<Work> {
        let mut store = self.upgrade()?;
        store.write(|writer| {
            writer.write_op(|db| {
                let epoch = crate::log::meta(db, "writer_epoch")?
                    .checked_add(1)
                    .ok_or(Error::Format("Writer epoch exhausted"))?;
                db.execute(
                    "INSERT OR REPLACE INTO meta VALUES('writer_epoch',?)",
                    [epoch.to_le_bytes()],
                )?;
                Ok(())
            })?;
            write(writer)
        })?;
        Ok(store.take_work())
    }
}

impl Snapshot<'_> {
    pub(crate) fn change_schema(&self, relation: RelationKey) -> Result<&Schema> {
        self.catalog.schema(relation)
    }

    pub fn expired_between(
        &self,
        relation: RelationKey,
        start_ms: u64,
        end_ms: u64,
    ) -> Result<Vec<[u8; 32]>> {
        let table = self.catalog.schema(relation)?.table(relation);
        self.db.query(&format!("SELECT id FROM {table} INDEXED BY {table}_exp WHERE expiry BETWEEN ? AND ? ORDER BY expiry,id"),
         params![start_ms.div_ceil(1000),end_ms/1000],|r| r.get(0))
    }
}
