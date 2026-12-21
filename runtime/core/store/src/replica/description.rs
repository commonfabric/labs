//! A deployment description is optional metadata. Discard it before any
//! output window, including when a preload fills the remaining space.

use super::*;

const LIMIT: usize = 1 << 20;

fn context(epoch: Id, observed: u64, expires: u64) -> Vec<u8> {
    [
        b"server-description-v1".as_slice(),
        &epoch,
        &observed.to_le_bytes(),
        &expires.to_le_bytes(),
    ]
    .concat()
}

// A newer observation fences delayed writes even when no bytes fit.
pub(super) fn make_room(tx: &Transaction<'_>, budget: u64) -> Result<()> {
    tx.execute(
        "UPDATE server_description SET record=NULL WHERE record IS NOT NULL
         AND length(record) + (SELECT coalesce(sum(length(record)),0) FROM held_output) > ?",
        [budget.min(i64::MAX as u64)],
    )?;
    archives::trim(tx, budget)
}

impl Database {
    /// Saves at most one observation. A missing lifetime invalidates the
    /// previous copy. This optional write never waits for another writer.
    pub fn try_save_description(
        &mut self,
        observed: u64,
        expires: u64,
        bytes: Vec<u8>,
    ) -> Result<()> {
        let record = if observed < expires && bytes.len() <= LIMIT {
            Some(seal(
                &self.key,
                &context(self.epoch, observed, expires),
                bytes,
            )?)
        } else {
            None
        };
        self.without_waiting(move |db| {
            let tx = db
                .db
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            check_epoch(&tx, &db.epoch)?;
            let replaced = tx.execute(
                "INSERT INTO server_description VALUES(1,?1,?2,?3)
                 ON CONFLICT(slot) DO UPDATE SET observed=?1,expires=?2,record=?3
                 WHERE observed < ?1",
                params![observed, expires, record],
            )?;
            if replaced != 0 {
                make_room(&tx, db.budget)?;
            }
            tx.commit()?;
            Ok(())
        })
    }

    /// The client rechecks the signed origin and lifetime before use.
    pub fn load_description(&mut self, now: u64) -> Result<Option<(u64, u64, Vec<u8>)>> {
        let overhead = 12 + CHACHA20_POLY1305.tag_len();
        let record = self
            .db
            .query_row(
                "SELECT observed,expires,CASE WHEN expires>?1 THEN record END
                 FROM server_description WHERE observed<=?1 AND length(record)<=?2
                 AND EXISTS(SELECT 1 FROM meta WHERE epoch=?3 AND retired=0)",
                params![now, self.budget.min((LIMIT + overhead) as u64), self.epoch],
                |r| {
                    Ok((
                        r.get::<_, u64>(0)?,
                        r.get::<_, u64>(1)?,
                        r.get::<_, Option<Vec<u8>>>(2)?,
                    ))
                },
            )
            .optional()?;
        let Some((observed, expires, record)) = record else {
            return Ok(None);
        };
        let Some(mut bytes) = record else {
            // Forget an expired copy if the writer is idle. Keep the
            // observation time so an older writer cannot restore it.
            let _ = self.without_waiting(|db| {
                db.db.execute(
                    "UPDATE server_description SET record=NULL WHERE observed=?1
                     AND expires=?2 AND EXISTS(SELECT 1 FROM meta WHERE epoch=?3 AND retired=0)",
                    params![observed, expires, db.epoch],
                )?;
                Ok(())
            });
            return Ok(None);
        };
        if open(
            &self.key,
            &context(self.epoch, observed, expires),
            &mut bytes,
        )
        .is_err()
        {
            return Ok(None);
        }
        bytes.truncate(bytes.len() - overhead);
        Ok(Some((observed, expires, bytes)))
    }
}
