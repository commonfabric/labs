//! Stopped conversion of the historical generated attachment owner columns.

use rusqlite::Connection;
use serde_json::{Value, json};
use std::path::Path;

use super::{Store, chat_files, row_storage};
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
        super::maintenance::stopped(path, |tx| {
            chat_files::install(tx)?;
            let mut copied = 0;
            if has_legacy(tx)? {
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
            row_storage::mark_typed(tx, row_storage::ATTACHMENTS_SCHEMA_VERSION)?;
            let format: u32 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
            Ok(json!({"copied":copied,"format":format}))
        })
    }
}
