//! Stores the progress of an offline derived relation together with its rows.

use commonfabric_core_ir::plan::PlanHash;
use rusqlite::params;

use crate::{
    log::{meta, sql_position},
    schema::RelationKey,
};

use super::{Database, Error, Result, Row, Snapshot, Store};

/// Identifies a derived relation's build under an installed plan.
#[derive(Clone, Copy)]
pub struct Backfill {
    pub relation: RelationKey,
    pub plan: PlanHash,
}

impl Backfill {
    /// Returns the last input row covered by a committed chunk in this generation.
    pub fn progress(self, snapshot: &Snapshot<'_>) -> Result<Option<[u8; 32]>> {
        self.read_progress(snapshot.db())
    }

    /// Upserts one chunk and advances its cursor atomically. The caller keeps
    /// the relation offline until backfill is complete and supplies the
    /// cursor preceding this chunk so a stale worker cannot apply it twice.
    pub fn commit_chunk(
        self,
        store: &mut Store,
        previous: Option<[u8; 32]>,
        through: [u8; 32],
        rows: &[Row],
    ) -> Result<()> {
        if previous.is_some_and(|cursor| cursor >= through) {
            return Err(Error::Format("Backfill cursor must advance"));
        }
        store.write(|writer| {
            if self.read_progress(writer.db())? != previous {
                return Err(Error::Format("Backfill cursor changed"));
            }
            for row in rows {
                writer.upsert(self.relation, row)?;
            }
            writer.write_op(|db| {
                db.execute(
                    "INSERT INTO derived_backfill VALUES (?, ?, ?, ?, ?)
                     ON CONFLICT(lineage, relation, plan, generation) DO UPDATE SET cursor = excluded.cursor",
                    params![
                        self.relation.lineage.0,
                        self.relation.relation.0,
                        self.plan.0,
                        sql_position(meta(db, "generation")?)?,
                        through,
                    ],
                )?;
                Ok(())
            })?;
            #[cfg(all(test, unix))]
            crate::park::fault::crash("during derived backfill");
            Ok(())
        })
    }

    fn read_progress(self, db: &Database) -> Result<Option<[u8; 32]>> {
        Ok(db
            .query(
                "SELECT cursor FROM derived_backfill
                 WHERE lineage = ? AND relation = ? AND plan = ? AND generation = ?",
                params![
                    self.relation.lineage.0,
                    self.relation.relation.0,
                    self.plan.0,
                    sql_position(meta(db, "generation")?)?,
                ],
                |row| row.get(0),
            )?
            .pop())
    }
}
