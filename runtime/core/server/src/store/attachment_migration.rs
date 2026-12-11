//! Stopped conversion of the historical generated attachment owner columns.

use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use serde_json::{Value, json};
use std::path::Path;

use super::{Store, chat_files, ingress::Writer, row_storage, wal};
use crate::{Failure, Result};

fn has_legacy(db: &Connection) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='row_chat_files')",
        [],
        |row| row.get(0),
    )?)
}

pub(super) fn require_unified(db: &Connection) -> Result<()> {
    if has_legacy(db)?
        && db.query_row("SELECT EXISTS(SELECT 1 FROM row_chat_files)", [], |row| {
            row.get::<_, bool>(0)
        })?
    {
        return Err(Failure::new(
            409,
            "Stop the host and run --migrate-attachments on this database",
        ));
    }
    Ok(())
}

impl Store {
    pub(crate) fn migrate_attachments(path: &Path) -> Result<Value> {
        if !path.is_file() {
            return Err(Failure::new(
                404,
                "Pass an existing stopped SQLite database",
            ));
        }
        let path = Self::writer_path(path)?;
        let _lock = Writer::lock(&path)?;
        let mut db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        wal::configure_writer(&db)?;
        commonfabric_core_store::search::register(&db)?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        db.execute_batch(
            "PRAGMA synchronous=FULL; PRAGMA fullfsync=ON; PRAGMA checkpoint_fullfsync=ON;
             PRAGMA foreign_keys=ON;",
        )?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: u32 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version == 0 || version > row_storage::ATTACHMENTS_SCHEMA_VERSION {
            return Err(Failure::new(
                409,
                "Unsupported attachment migration database format",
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
        chat_files::install(&tx)?;
        let mut copied = 0;
        if has_legacy(&tx)? {
            // Valid legacy format used only one backing table per partition.
            // Preserve its listing order without disturbing unified peers.
            if tx.query_row(
                "SELECT EXISTS(
                   SELECT 1 FROM row_chat_files AS legacy JOIN row_attachment_files AS current
                     ON current.workload=legacy.workload AND current.scope=legacy.scope)",
                [],
                |row| row.get::<_, bool>(0),
            )? {
                return Err(Failure::new(
                    409,
                    "An attachment partition uses both physical formats",
                ));
            }
            copied = tx.execute(
                "INSERT INTO row_attachment_files
                   (workload,scope,relation,id,message_id,name,media_type,body,size)
                 SELECT workload,scope,relation,id,message_id,name,media_type,body,size
                   FROM row_chat_files ORDER BY rowid",
                [],
            )?;
        }
        {
            let mut check = tx.prepare("PRAGMA foreign_key_check(row_attachment_files)")?;
            if check.query([])?.next()?.is_some() {
                return Err(Failure::new(
                    409,
                    "Stored attachments have broken owner references",
                ));
            }
        }
        tx.execute_batch(
            "DROP VIEW IF EXISTS crr_attachment_records;
             DROP VIEW IF EXISTS crr_attachment_metadata;
             DROP TABLE IF EXISTS row_chat_files;",
        )?;
        row_storage::mark_typed(&tx, row_storage::ATTACHMENTS_SCHEMA_VERSION)?;
        tx.commit()?;
        Ok(json!({"copied":copied,"format":row_storage::ATTACHMENTS_SCHEMA_VERSION}))
    }
}
