//! Counts live fields separately from retained row history. The connector
//! can reclaim bytes only after the writer commits the last removal.
//! A row holds only files of its own space (EFFECT-56). The checks here let
//! a writer refuse one event before its batch reaches the transaction.

use super::{Database, Result, Row, Snapshot, Store};
use crate::schema::{BlobRef, RelationKey, Value};
use std::collections::BTreeMap;

/// Yields each file reference the values hold, at any depth.
fn files<'a>(values: impl IntoIterator<Item = &'a Value>) -> impl Iterator<Item = &'a BlobRef> {
    let mut pending: Vec<_> = values.into_iter().collect();
    std::iter::from_fn(move || {
        while let Some(value) = pending.pop() {
            match value {
                Value::Blob(file) => return Some(&**file),
                Value::Record(fields) => pending.extend(fields.values()),
                Value::Array(items) => pending.extend(items.iter().flatten()),
                Value::Union(_, Some(v)) => pending.push(v),
                _ => {}
            }
        }
        None
    })
}

pub(super) fn change(db: &Database, before: Option<&Row>, after: Option<&Row>) -> Result<()> {
    change_values(
        db,
        before.into_iter().flat_map(|r| r.fields.values()),
        after.into_iter().flat_map(|r| r.fields.values()),
    )
}

pub(crate) fn change_values<'a>(
    db: &Database,
    before: impl IntoIterator<Item = &'a Value>,
    after: impl IntoIterator<Item = &'a Value>,
) -> Result<()> {
    let mut claims = BTreeMap::<[u8; 32], i64>::new();
    let mut delta = BTreeMap::<[u8; 32], i64>::new();
    for (file, sign) in files(before)
        .map(|file| (file, -1))
        .chain(files(after).map(|file| (file, 1)))
    {
        if sign > 0 {
            crate::space::genesis::check_space(db, file.space)?;
        }
        if let Some(upload) = &file.upload {
            *claims.entry(upload.id).or_default() += sign;
        }
        *delta.entry(file.hash).or_default() += sign;
    }
    for (id, n) in claims {
        if n > 0 {
            db.execute("INSERT INTO file_claims VALUES (?,?) ON CONFLICT(id) DO UPDATE SET holds=holds+excluded.holds",(id,n))?;
        } else if n < 0 {
            db.execute("UPDATE file_claims SET holds=holds+? WHERE id=?", (n, id))?;
        }
    }
    for (hash, n) in delta {
        if n > 0 {
            db.execute(
                "INSERT INTO file_refs VALUES (?, ?, NULL)
                        ON CONFLICT(hash) DO UPDATE SET holds=holds+excluded.holds, removed=NULL",
                (hash, n),
            )?;
        } else if n < 0 {
            db.execute("UPDATE file_refs SET holds=holds+?1,
                        removed=CASE WHEN holds+?1=0 THEN CAST(unixepoch('subsec')*1000 AS INTEGER) END
                        WHERE hash=?2", (n,hash))?;
        }
    }
    Ok(())
}

impl Snapshot<'_> {
    /// Reports whether the writes hold a file that belongs to another space.
    /// The caller refuses the event. A write that got as far as the
    /// transaction would fail it, together with every other event of the
    /// batch.
    pub(crate) fn holds_foreign_file<'a>(
        &self,
        rows: impl IntoIterator<Item = (RelationKey, &'a Row)>,
        values: impl IntoIterator<Item = &'a Value>,
    ) -> Result<bool> {
        let mut candidates = Vec::new();
        for (relation, row) in rows {
            if self.catalog.schema(relation)?.can_hold_files() {
                candidates.extend(row.fields.values());
            }
        }
        candidates.extend(values);
        let mut files = files(candidates).peekable();
        if files.peek().is_none() {
            return Ok(false);
        }
        let space = crate::space::genesis::space(self.db)?;
        Ok(space.is_some_and(|space| files.any(|file| file.space != space)))
    }
}

impl Store {
    /// Reports whether values that an event stores outside its rows hold a
    /// file that belongs to another space.
    pub fn holds_foreign_file<'a>(
        &self,
        values: impl IntoIterator<Item = &'a Value>,
    ) -> Result<bool> {
        let mut values = values.into_iter().peekable();
        Ok(values.peek().is_some() && self.read(|s| s.holds_foreign_file([], values))?)
    }

    /// Returns None for a live file and the last removal time for a released one.
    /// A file never held by a row is protected only by its receipt.
    pub fn file_unheld_since(&self, hash: &[u8; 32]) -> Result<Option<u64>> {
        Ok(self
            .db()
            .query("SELECT removed FROM file_refs WHERE hash=?", [hash], |r| {
                r.get(0)
            })?
            .pop()
            .unwrap_or(Some(0)))
    }

    /// A removed upload cannot be revived by replaying its receipt, even if
    /// another principal's fields happen to keep the same bytes alive.
    pub fn file_retired(&self, id: &[u8; 32]) -> Result<bool> {
        Ok(!self
            .db()
            .query(
                "SELECT 1 FROM file_claims WHERE id=? AND holds=0",
                [id],
                |_| Ok(()),
            )?
            .is_empty())
    }

    /// The first committed field ends the uploading principal's pending charge.
    pub fn file_claimed(&self, id: &[u8; 32]) -> Result<bool> {
        Ok(!self
            .db()
            .query("SELECT 1 FROM file_claims WHERE id=?", [id], |_| Ok(()))?
            .is_empty())
    }
}
