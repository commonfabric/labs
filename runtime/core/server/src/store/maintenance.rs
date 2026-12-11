//! An exclusive durable transaction for stopped physical format conversions.

use std::{path::Path, time::Duration};

use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};

use super::{Store, ingress::Writer, row_storage, wal};
use crate::{Failure, Result};

pub(super) fn stopped<T>(
    path: &Path,
    run: impl FnOnce(&Transaction<'_>) -> Result<T>,
) -> Result<T> {
    if !path.is_file() {
        return Err(Failure::new(
            404,
            "Pass an existing stopped SQLite database",
        ));
    }
    let path = Store::writer_path(path)?;
    let _lock = Writer::lock(&path)?;
    let mut db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    wal::configure_writer(&db)?;
    commonfabric_core_store::search::register(&db)?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.execute_batch(
        "PRAGMA synchronous=FULL; PRAGMA fullfsync=ON; PRAGMA checkpoint_fullfsync=ON;
         PRAGMA foreign_keys=ON;",
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let version: u32 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version == 0 || version > row_storage::ITEM_ARCHIVE_SCHEMA_VERSION {
        return Err(Failure::new(
            409,
            "Unsupported row maintenance database format",
        ));
    }
    let store_id: String = tx.query_row(
        "SELECT store_id FROM writer_meta WHERE singleton=1",
        [],
        |row| row.get(0),
    )?;
    if uuid::Uuid::parse_str(&store_id).is_err() {
        return Err(Failure::new(409, "Invalid row store identity"));
    }
    let result = run(&tx)?;
    tx.commit()?;
    Ok(result)
}
