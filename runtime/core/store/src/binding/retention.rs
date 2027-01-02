//! Configures space reclamation and runs maintenance under the writer lock.

use commonfabric_core_ir::plan::ExecutablePlan;
use rusqlite::{Transaction, TransactionBehavior};

use super::{
    COMMIT_PAGES, Database, Error, FORMAT, METADATA, Result, Store, bounded_transaction,
    rows::release_references, stored_rows::remove_unheld,
};
use crate::{log, sequencer};

/// Policy for one maintenance turn. The host supplies the oldest batch
/// pinned by history and active consumers, and the admission window including
/// any allowed client clock lead. Times are in server milliseconds.
#[derive(Clone, Copy, Debug)]
pub struct Retention {
    pub keep_from: u64,
    pub now_ms: i64,
    pub retry_window_ms: u64,
    /// Maximum free pages to reclaim in this turn, from 1 through 64.
    pub vacuum_pages: u32,
}

/// Durable progress after a successful truncating checkpoint.
#[derive(Clone, Copy, Debug)]
pub struct RetentionProgress {
    pub history_floor: u64,
    /// A later server time is needed to expire a retained receipt.
    pub retry_pending: bool,
    /// Another turn can advance history or continue physical cleanup.
    pub cleanup_pending: bool,
    pub pages_reclaimed: u64,
    pub free_pages: u64,
}

impl Store {
    /// Advances history by at most one batch, drains a bounded change-index
    /// chunk and vacuums free pages. Repeat while cleanup is pending or free
    /// pages remain. A retry pin needs a later clock before history can move.
    /// A checkpoint failure after commit is safe to retry.
    pub fn retain_and_reclaim(&mut self, policy: Retention) -> Result<RetentionProgress> {
        if !(1..=64).contains(&policy.vacuum_pages) {
            return Err(Error::Format(
                "Vacuum budget must be between 1 and 64 pages",
            ));
        }
        self.ensure_writable_connection()?;
        self.readers.require_no_long_read()?;
        self.merge_pending_text_indexes(false)?;
        let _pause = self.readers.pause_briefly()?;
        let (history_floor, retry_pending, mut cleanup_pending) = self.maintenance(|db| {
            let cutoff = i128::from(policy.now_ms) - i128::from(policy.retry_window_ms);
            let (floor, retry_pending) =
                log::trim_one(db, policy.keep_from, Some((policy.now_ms, cutoff)))?;
            let (receipts, deferred) = log::purge_deferred(db, floor, policy.now_ms, cutoff)?;
            let changes = floor > 1
                && floor > log::meta(db, "changes_trimmed")?
                && sequencer::trim_changes(db, floor)?;
            Ok((
                floor,
                retry_pending || deferred,
                receipts || changes || (!retry_pending && floor < policy.keep_from),
            ))
        })?;

        // Even a reference count update can rewrite the overflow pages
        // when the encoded integer changes size. Bound work by one hash.
        let hashes = self
            .db
            .query("SELECT hash, refs FROM retiring_blobs LIMIT 2", [], |row| {
                Ok((row.get::<_, [u8; 32]>(0)?, row.get::<_, u64>(1)?))
            })?;
        if let Some((hash, refs)) = hashes.first() {
            self.maintenance(|db| {
                release_references(db, hash, *refs)?;
                db.execute("DELETE FROM retiring_blobs WHERE hash = ?", [hash])?;
                Ok(())
            })?;
            cleanup_pending |= hashes.len() > 1;
        }
        cleanup_pending |= self.text_merges.pending.values().any(|(_, step)| {
            matches!(
                step,
                super::MergeStep::Cleanup(_) | super::MergeStep::Retire
            )
        });
        cleanup_pending |= self
            .maintenance(|db| Ok(super::steps::retire(db, history_floor)? | remove_unheld(db)?))?;
        let before = self.free_pages()?;
        if before != 0 {
            self.maintenance(|db| {
                // SQLite returns one row per step. Drain the entire statement.
                db.query(
                    &format!("PRAGMA incremental_vacuum({})", policy.vacuum_pages),
                    [],
                    |_| Ok(()),
                )?;
                Ok(())
            })?;
        }
        let free_pages = self.free_pages()?;
        self.truncate_wal()?;
        Ok(RetentionProgress {
            history_floor,
            retry_pending,
            cleanup_pending,
            pages_reclaimed: before - free_pages,
            free_pages,
        })
    }

    fn free_pages(&self) -> Result<u64> {
        self.db
            .run(|conn| Ok(conn.pragma_query_value(None, "freelist_count", |row| row.get(0))?))
    }

    // Readers are already paused. Each bounded commit uses the same WAL
    // guard as a batch, with a synchronous checkpoint at the final barrier.
    fn maintenance<T>(&self, f: impl FnOnce(&Database) -> Result<T>) -> Result<T> {
        self.check_copies()?;
        if self.wal_needs_drain()? {
            self.truncate_wal()?;
        }
        bounded_transaction(&self.db, self.page_size, COMMIT_PAGES, f)
    }
}

/// Transfers one reference into the durable cleanup queue. A later write
/// can retain the same hash before cleanup releases its references.
pub(crate) fn retire_blob(db: &Database, hash: &[u8; 32]) -> Result<()> {
    db.execute(
        "INSERT INTO retiring_blobs VALUES (?, 1)
         ON CONFLICT(hash) DO UPDATE SET refs = refs + 1",
        [hash],
    )?;
    Ok(())
}

const UNSUPPORTED_PROFILE: Error = Error::Format("Unsupported replay execution profile");

pub(super) fn check_profile(plan: &ExecutablePlan) -> Result<()> {
    if !plan.header.execution_profile.is_supported() {
        return Err(UNSUPPORTED_PROFILE);
    }
    Ok(())
}

fn check_replay(db: &Database) -> Result<()> {
    // Keep at most 8 KiB of hashes. Only a reference to an unavailable
    // plan in the retained window can block the upgrade.
    const LIMIT: usize = 256;
    let mut unsupported = Vec::new();
    let mut overflow = false;
    super::visit_retained_plans(db, |hash, plan| {
        if !plan.is_ok_and(|plan| plan.header.execution_profile.is_supported()) {
            if unsupported.len() < LIMIT {
                unsupported.push(hash.0);
            } else {
                overflow = true;
            }
        }
    })?;
    // On overflow, check each referenced plan directly. Otherwise the
    // primary key index alone answers the remaining existence checks.
    let sql = if overflow {
        "SELECT hash, executable FROM plans WHERE hash = ?"
    } else {
        unsupported.sort_unstable();
        "SELECT 1 FROM plans WHERE hash = ?"
    };
    log::check_replay_plans(db, |hash| {
        let mut found = false;
        db.scan(sql, [hash], |row| {
            if overflow {
                let plan = super::retained_plan_row(row)?.1;
                check_profile(&plan.map_err(|plan| Error::Plan(plan.error))?)?;
            } else if unsupported.binary_search(&hash).is_ok() {
                return Err(UNSUPPORTED_PROFILE);
            }
            found = true;
            Ok(false)
        })?;
        if !found {
            return Err(Error::Format(
                "Logged plan is missing from the source store",
            ));
        }
        Ok(())
    })
}

/// Runs under the space lock, before opening any other connection. A rebuild
/// can exceed the recovery WAL bound, so SQLite journals it in rollback mode.
/// The format stamp advances only after the normal metadata checks succeed.
pub(super) fn prepare(db: &Database, generation: Option<u64>) -> Result<()> {
    if db.query("PRAGMA page_count", [], |row| row.get::<_, u64>(0))? == [0] {
        return db.batch("PRAGMA auto_vacuum = INCREMENTAL");
    }
    let incremental = db.query("PRAGMA auto_vacuum", [], |row| row.get::<_, i32>(0))? == [2];
    let has_meta = !db
        .query(
            "SELECT 1 FROM sqlite_schema WHERE name = 'meta'",
            [],
            |_| Ok(()),
        )?
        .is_empty();
    let mut upgrade = false;
    if has_meta {
        let format = db.query("SELECT v FROM meta WHERE k = 'format'", [], |row| {
            row.get::<_, Vec<u8>>(0)
        })?;
        upgrade = format.as_slice() == [b"3"] || format.as_slice() == [b"4"];
        if !upgrade && format.as_slice() != [b"5"] && format.as_slice() != [FORMAT] {
            return Err(Error::Format("Unsupported store format"));
        }
        if let Some(expected) = generation
            && expected != log::meta(db, "generation")?
        {
            return Err(Error::Format(
                "Requested generation differs from the store generation",
            ));
        }
        // STORE-71 applies even to format 5, which skips the retention rebuild.
        // Refuse before switching journals, vacuuming or altering any table.
        if format.as_slice() != [FORMAT] {
            check_replay(db)?;
        }
    }
    if incremental && !upgrade {
        return Ok(());
    }
    if db.query("PRAGMA journal_mode = DELETE", [], |row| {
        row.get::<_, String>(0)
    })? != ["delete"]
    {
        return Err(Error::Format(
            "Cannot acquire rollback journal for store migration",
        ));
    }
    if !incremental {
        db.batch("PRAGMA auto_vacuum = INCREMENTAL; VACUUM;")?;
    }
    if upgrade {
        let tx = Transaction::new_unchecked(&db.db, TransactionBehavior::Immediate)?;
        db.batch(METADATA)?;
        if db
            .query(
                "SELECT 1 FROM pragma_table_info('change_index') WHERE name = 'hashes'",
                [],
                |_| Ok(()),
            )?
            .is_empty()
        {
            db.batch("ALTER TABLE change_index ADD COLUMN hashes BLOB")?;
        }
        let floor = log::meta(db, "history_floor")?;
        if floor > 1 {
            // A log-only trim can leave receipts without timestamps. Give
            // these a full retry window starting with the first maintenance.
            db.execute(
                "INSERT OR IGNORE INTO retry_limits (batch)
                 SELECT DISTINCT batch FROM events WHERE batch > 0 AND batch < ?
                 AND outcome IS NOT NULL",
                [floor],
            )?;
            // The first retained batch may itself have advanced any of
            // these partitions. Keep its position until that batch retires.
            let mut header = log::read_batch_header(db, floor)?;
            header.space_position = header.space_position.saturating_sub(1);
            for position in header.partition_positions.values_mut() {
                *position = position.saturating_sub(1);
            }
            sequencer::advance_floors(db, header)?;
        }
        tx.commit()?;
    }
    Ok(())
}
