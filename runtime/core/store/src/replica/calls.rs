//! Ordered logical calls. SQLite commits the unsent record, then replaces
//! it with the exact unsigned request before the transport may send it.

use super::*;

#[derive(PartialEq)]
pub struct Call {
    pub event: Id,
    pub created: u64,
    pub uncertain: bool,
    pub after: Vec<Id>,
    pub retry_at: u64,
    pub bytes: Vec<u8>,
}

pub struct Queue {
    pub pending: Vec<Call>,
    pub reports: Vec<(Id, Vec<u8>)>,
}

// The same encrypted envelope survives the transition from waiting
// arguments to a journal request, and travels across sender takeovers.
const HEADER: &[u8] = b"CFQ1";

fn pack(bytes: &[u8], after: &[Id], retry_at: u64) -> Result<Vec<u8>> {
    if after.len() > 32 {
        return Err("Too many offline dependencies".into());
    }
    let mut payload = HEADER.to_vec();
    payload.extend_from_slice(&retry_at.to_le_bytes());
    payload.push(after.len() as u8);
    for id in after {
        payload.extend_from_slice(id);
    }
    payload.extend_from_slice(bytes);
    Ok(payload)
}

fn unpack(bytes: &mut Vec<u8>) -> Result<(Vec<Id>, u64)> {
    let Some(data) = bytes.strip_prefix(HEADER) else {
        // Independent calls can contain the original waiting JSON or CFJR.
        return Ok((vec![], 0));
    };
    let count = *data.get(8).ok_or("Invalid queued call")?;
    let retry_at = u64::from_le_bytes(data[..8].try_into()?);
    let end = 9 + usize::from(count) * 32;
    if count > 32 || data.len() < end {
        return Err("Invalid queued dependencies".into());
    }
    let after = data[9..end]
        .chunks_exact(32)
        .map(|id| id.try_into())
        .collect::<std::result::Result<Vec<Id>, _>>()?;
    bytes.drain(..HEADER.len() + end);
    Ok((after, retry_at))
}

fn binding(owner: Id, event: Id, created: u64, uncertain: bool) -> Vec<u8> {
    [
        b"offline-call-v1".as_slice(),
        &owner,
        &event,
        &created.to_le_bytes(),
        &[u8::from(uncertain)],
    ]
    .concat()
}

impl Database {
    /// Counts complete encrypted calls. Output eviction never drops a call.
    pub fn enqueue(&mut self, event: Id, created: u64, bytes: Vec<u8>) -> Result<()> {
        self.enqueue_checked(event, created, &[], |_| Ok(bytes))
    }

    /// Build a call against the same queue that receives it. A sender
    /// cannot settle a prerequisite between inspection and insertion.
    pub fn enqueue_checked(
        &mut self,
        event: Id,
        created: u64,
        after: &[Id],
        prepare: impl FnOnce(Queue) -> Result<Vec<u8>>,
    ) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        check_epoch(&tx, &self.epoch)?;
        tx.execute(
            "DELETE FROM finished WHERE expires<=? AND failure=0",
            [created],
        )?;
        let pending = Self::read_calls(&tx, &self.key, self.login)?;
        let mut reports = vec![];
        for &id in after {
            if !pending.iter().any(|call| call.event == id) {
                reports.extend(Self::read_reports(
                    &tx,
                    &self.key,
                    self.login,
                    Some(id),
                    created,
                )?);
            }
        }
        let bytes = prepare(Queue { pending, reports })?;
        let record = seal(
            &self.key,
            &binding(self.login, event, created, false),
            pack(&bytes, after, 0)?,
        )?;
        let (count, used): (u64, u64) = tx.query_row(
            "SELECT count(*)+(SELECT count(*) FROM finished WHERE failure=1),coalesce(sum(length(record)),0) FROM calls",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        if count >= 32 || used + record.len() as u64 > self.budget.min(1 << 20) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::StorageFull,
                "Offline call queue is full",
            )
            .into());
        }
        if tx.execute("INSERT INTO calls(event,created,uncertain,record) SELECT ?1,?2,0,?3 WHERE NOT EXISTS(SELECT 1 FROM finished WHERE event=?1)",params![event,created,record])? != 1 {
            return Err("Event already settled".into());
        }
        tx.commit()?;
        Ok(())
    }

    pub fn calls(&mut self) -> Result<Vec<Call>> {
        let tx = self.db.transaction()?;
        check_epoch(&tx, &self.epoch)?;
        Self::read_calls(&tx, &self.key, self.login)
    }

    fn read_calls(tx: &Transaction<'_>, key: &LessSafeKey, login: Id) -> Result<Vec<Call>> {
        let mut statement =
            tx.prepare("SELECT event,created,uncertain,record FROM calls ORDER BY ordinal")?;
        let mut rows = statement.query([])?;
        let mut calls = vec![];
        while let Some(row) = rows.next()? {
            let event = row.get(0)?;
            let created = row.get(1)?;
            let uncertain = row.get(2)?;
            let mut bytes: Vec<u8> = row.get(3)?;
            open(key, &binding(login, event, created, uncertain), &mut bytes)?;
            bytes.truncate(bytes.len() - 12 - CHACHA20_POLY1305.tag_len());
            let (after, retry_at) = unpack(&mut bytes)?;
            calls.push(Call {
                after,
                retry_at,
                event,
                created,
                uncertain,
                bytes,
            });
        }
        Ok(calls)
    }

    /// The caller holds the queue's interprocess sender lock.
    pub fn sending(&mut self, call: &Call, bytes: Vec<u8>) -> Result<()> {
        if call.uncertain {
            return Err("An uncertain request cannot be replaced".into());
        }
        self.replace_head(call, true, call.retry_at, &bytes)
    }

    pub fn defer(&mut self, call: &Call, retry_at: u64) -> Result<()> {
        self.replace_head(
            call,
            call.uncertain,
            call.retry_at.max(retry_at),
            &call.bytes,
        )
    }

    fn replace_head(
        &mut self,
        call: &Call,
        uncertain: bool,
        retry_at: u64,
        bytes: &[u8],
    ) -> Result<()> {
        let record = seal(
            &self.key,
            &binding(self.login, call.event, call.created, uncertain),
            pack(bytes, &call.after, retry_at)?,
        )?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        check_epoch(&tx, &self.epoch)?;
        let others: u64 = tx.query_row(
            "SELECT coalesce(sum(length(record)),0) FROM calls WHERE event<>?",
            [call.event],
            |r| r.get(0),
        )?;
        if others + record.len() as u64 > self.budget.min(1 << 20) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::StorageFull,
                "Offline call queue is full",
            )
            .into());
        }
        if Self::read_calls(&tx, &self.key, self.login)?.first() != Some(call) {
            return Err("Offline call is no longer current".into());
        }
        tx.execute(
            "UPDATE calls SET uncertain=?,record=? WHERE event=?",
            params![uncertain, record, call.event],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Keep only an encrypted summary, never the invocation arguments or
    /// the server's labeled release. Failures survive until dismissal.
    pub fn finish(
        &mut self,
        event: Id,
        expires: u64,
        failure: bool,
        summary: Vec<u8>,
    ) -> Result<()> {
        let head = self
            .calls()?
            .into_iter()
            .next()
            .filter(|c| c.event == event)
            .ok_or("Missing queued call")?;
        self.settle(&head, expires, Some((failure, summary)), |_| Ok(None))
    }

    /// Settle the head or dismiss an unsent call. Reconcile the remaining
    /// queue in order in the same transaction. A returned summary replaces
    /// that call with a failure. Other calls stay in their original order.
    pub fn settle(
        &mut self,
        current: &Call,
        expires: u64,
        summary: Option<(bool, Vec<u8>)>,
        mut reconcile: impl FnMut(&Call) -> Result<Option<Vec<u8>>>,
    ) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        check_epoch(&tx, &self.epoch)?;
        let report = |id: Id, failure: bool, bytes: Vec<u8>| -> Result<()> {
            let record = seal(&self.key, &summary_binding(self.login, id, expires), bytes)?;
            tx.execute("DELETE FROM calls WHERE event=?", [id])?;
            tx.execute(
                "INSERT INTO finished VALUES(?,?,?,?)",
                params![id, expires, failure, record],
            )?;
            Ok(())
        };
        let calls = Self::read_calls(&tx, &self.key, self.login)?;
        let event = current.event;
        let index = calls
            .iter()
            .position(|call| call == current)
            .ok_or("Missing queued call")?;
        match summary {
            Some((failure, bytes)) if index == 0 => report(event, failure, bytes)?,
            None if !calls[index].uncertain => {
                tx.execute("DELETE FROM calls WHERE event=?", [event])?;
            }
            _ => return Err("Offline call is no longer current".into()),
        }
        for call in &calls[index + 1..] {
            if call.uncertain {
                return Err("Unexpected sent dependent".into());
            }
            if let Some(failure) = reconcile(call)? {
                report(call.event, true, failure)?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Pending and terminal events come from one snapshot even when a
    /// second process is settling a call. Successful records are looked up
    /// only by identifier and only within the retry window.
    pub fn queue(&mut self, event: Option<Id>, now: u64) -> Result<Queue> {
        let tx = self.db.transaction()?;
        check_epoch(&tx, &self.epoch)?;
        let pending = Self::read_calls(&tx, &self.key, self.login)?;
        let reports = Self::read_reports(&tx, &self.key, self.login, event, now)?;
        Ok(Queue { pending, reports })
    }

    fn read_reports(
        tx: &Transaction<'_>,
        key: &LessSafeKey,
        login: Id,
        event: Option<Id>,
        now: u64,
    ) -> Result<Vec<(Id, Vec<u8>)>> {
        let mut stmt=tx.prepare("SELECT event,expires,record FROM finished
            WHERE length(record)>0 AND ((?1 IS NULL AND failure=1) OR (event=?1 AND (failure=1 OR expires>?2)))
            ORDER BY rowid")?;
        let mut rows = stmt.query(params![event, now])?;
        let mut reports = vec![];
        while let Some(row) = rows.next()? {
            let id = row.get(0)?;
            let expires = row.get(1)?;
            let mut bytes: Vec<u8> = row.get(2)?;
            open(key, &summary_binding(login, id, expires), &mut bytes)?;
            bytes.truncate(bytes.len() - 12 - CHACHA20_POLY1305.tag_len());
            reports.push((id, bytes));
        }
        Ok(reports)
    }

    /// Retain deduplication until the retry window closes.
    pub fn dismiss(&mut self, event: Id) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        check_epoch(&tx, &self.epoch)?;
        if tx.execute(
            "UPDATE finished SET failure=0,record=X'' WHERE event=? AND failure=1",
            [event],
        )? != 1
        {
            return Err("No failed offline call".into());
        }
        tx.commit()?;
        Ok(())
    }
}

fn summary_binding(login: Id, event: Id, expires: u64) -> Vec<u8> {
    [
        b"offline-report-v1".as_slice(),
        &login,
        &event,
        &expires.to_le_bytes(),
    ]
    .concat()
}
