//! A plan archive contains the static imports of a single verified root.
//! No stored row or event depends on it. Drop these copies before outputs.
use super::*;

const LIMIT: usize = 4 << 20;

fn context(epoch: Id, root: Id) -> Vec<u8> {
    [b"plan-archive-v1".as_slice(), &epoch, &root].concat()
}

fn available(tx: &Transaction<'_>, budget: u64) -> Result<u64> {
    let used: u64 = tx.query_row(
        "SELECT (SELECT coalesce(sum(length(record)),0) FROM held_output)
        + (SELECT coalesce(sum(length(record)),0) FROM server_description)",
        [],
        |r| r.get(0),
    )?;
    Ok(budget.saturating_sub(used).min(i64::MAX as u64))
}

pub(super) fn trim(tx: &Transaction<'_>, budget: u64) -> Result<()> {
    if !tx.query_row("SELECT EXISTS(SELECT 1 FROM plan_archive)", [], |r| {
        r.get::<_, bool>(0)
    })? {
        return Ok(());
    }
    let available = available(tx, budget)?;
    tx.execute(
        "DELETE FROM plan_archive WHERE rowid IN (
           SELECT id FROM (
             SELECT rowid AS id, sum(length(record)) OVER (ORDER BY rowid DESC) AS bytes,
             row_number() OVER (ORDER BY rowid DESC) AS slot FROM plan_archive
           ) WHERE bytes>?1 OR slot>32
         )",
        [available],
    )?;
    Ok(())
}

impl Database {
    pub fn try_save_archive(&mut self, root: Id, bytes: Vec<u8>) -> Result<()> {
        if bytes.is_empty() || bytes.len() > LIMIT {
            return Ok(());
        }
        let record = seal(&self.key, &context(self.epoch, root), bytes)?;
        if record.len() as u64 > self.budget {
            return Ok(());
        }
        self.without_waiting(move |db| {
            let tx = db
                .db
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            check_epoch(&tx, &db.epoch)?;
            if record.len() as u64 > available(&tx, db.budget)? {
                return Ok(());
            }
            tx.execute(
                "INSERT OR REPLACE INTO plan_archive(root,record) VALUES(?,?)",
                params![root, record],
            )?;
            trim(&tx, db.budget)?;
            tx.commit()?;
            Ok(())
        })
    }

    /// Only the current verifier can turn the returned bytes into a plan.
    pub fn load_archive(&self, root: Id) -> Result<Option<Vec<u8>>> {
        let overhead = 12 + CHACHA20_POLY1305.tag_len();
        let Some(mut record) = self
            .db
            .query_row(
                "SELECT record FROM plan_archive WHERE root=?1 AND length(record)<=?2
             AND EXISTS(SELECT 1 FROM meta WHERE epoch=?3 AND retired=0)",
                params![root, self.budget.min((LIMIT + overhead) as u64), self.epoch],
                |r| r.get::<_, Vec<u8>>(0),
            )
            .optional()?
        else {
            return Ok(None);
        };
        if open(&self.key, &context(self.epoch, root), &mut record).is_err() {
            return Ok(None);
        }
        record.truncate(record.len() - overhead);
        Ok(Some(record))
    }
}
