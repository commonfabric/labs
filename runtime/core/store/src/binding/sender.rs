//! SHARE-25 charges a row to the sender who created it until removal.
//! A row's application owner and optional statement issuer serve other purposes.

use std::{borrow::Cow, collections::BTreeMap};

use commonfabric_core_ir::{
    identity::{Id, SiteId},
    plan::LineageId,
};
use rusqlite::params;

use super::{Database, Error, Result, Row, Schema, Snapshot};
use crate::{
    log::SenderChange,
    schema::{RelationKey, admin::PrincipalId},
    sequencer::{EventOverlay, RowChange, RowKey},
};

/// Independent deployment bounds on live sender rows in one space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SenderLimits {
    pub rows: u64,
    pub rows_per_principal: u64,
    pub bytes: u64,
    pub bytes_per_principal: u64,
}

impl Default for SenderLimits {
    fn default() -> Self {
        Self {
            rows: 1024,
            rows_per_principal: 64,
            bytes: 2 * 1024 * 1024,
            bytes_per_principal: 256 * 1024,
        }
    }
}

pub(super) fn field_bytes(encoded: &[u8]) -> u64 {
    4 + encoded.len() as u64
}

// Use the logical row before value externalization. Count fixed-width header
// and label slots, the occurrence key, and each field ID and encoded value.
fn encoded_bytes(schema: &Schema, row: &Row) -> Result<u64> {
    let mut fields = Cow::Borrowed(&row.fields);
    schema
        .normalize_values(&mut fields, &row.field_labels)
        .map_err(Error::Format)?;
    // ID, partition, owner, five row labels and version.
    const HEADER: u64 = 32 + 4 + 32 + 5 * 4 + 8;
    let mut bytes = HEADER
        + 32 * u64::from(row.issuer.is_some())
        + 8 * u64::from(row.expiry.is_some())
        + row.occurrence.as_ref().map_or(0, |v| v.len() as u64)
        + 4 * (row.field_labels.len() + row.visibility.len()) as u64
        + 12 * row.reference_labels.len() as u64;
    for (id, value) in fields.iter() {
        let field = schema
            .fields
            .get(id)
            .ok_or(Error::Format("Unknown sender row field"))?;
        bytes += field_bytes(&field.kind.store(value)?);
    }
    Ok(bytes)
}

/// Logical bytes of one person's values in one instance (SPACE-10).
pub const PERSONAL_BYTES: u64 = 1024 * 1024;

impl Snapshot<'_> {
    /// Counts the proposed rows in place of the rows they replace. The
    /// owner includes the full principal, even on a partition collision.
    pub fn personal_bytes(
        &self,
        relations: impl Iterator<Item = (RelationKey, bool)>,
        account: ([u8; 32], PrincipalId, u32),
        owner: &[u8; 32],
        upserts: &[(RelationKey, Row)],
        deletes: &[RowKey],
    ) -> Result<u64> {
        let mut total = 0;
        let (instance, person, partition) = account;
        for (relation, marker) in relations {
            if total > PERSONAL_BYTES {
                break;
            }
            // A marker may belong to a list row. Its fields identify the
            // instance and acting person, even on a partition collision.
            let belongs = |row: &Row| {
                use crate::schema::Value;
                if marker {
                    matches!(row.fields.get(&0), Some(Value::Bytes(id)) if id == &instance)
                        && matches!(row.fields.get(&7), Some(Value::Bytes(id)) if id == &person.0)
                } else {
                    row.owner == *owner
                }
            };
            let schema = self.catalog.schema(relation)?;
            let table = schema.table(relation);
            // The sequencer applies deletes last and keeps the last upsert.
            let mut changed: std::collections::BTreeSet<_> = deletes
                .iter()
                .filter(|(key, _)| *key == relation)
                .map(|(_, id)| *id)
                .collect();
            for (key, row) in upserts.iter().rev() {
                if *key == relation && changed.insert(row.id) && belongs(row) {
                    total += encoded_bytes(schema, row)?;
                }
            }
            let sql = format!("SELECT id FROM {table} WHERE part=? AND (? OR owner=?)");
            self.db
                .scan(&sql, params![partition, marker, owner], |raw| {
                    let id: [u8; 32] = raw.get(0)?;
                    if !changed.contains(&id) {
                        let row = self
                            .get(relation, &id)?
                            .ok_or(Error::Format("Missing personal row"))?;
                        if belongs(&row) {
                            total += encoded_bytes(schema, &row)?;
                        }
                    }
                    Ok(total <= PERSONAL_BYTES)
                })?;
        }
        Ok(total)
    }

    /// Counts personal fields stored separately from the shared rows they
    /// belong to. A configured collection includes author-owned rows but
    /// excludes the rows of sibling instances in the same lineage. The event
    /// groups `writes` by the instance that owns the row, including new rows
    /// that are not in the snapshot yet.
    pub fn personal_column_bytes(
        &self,
        relation: RelationKey,
        site: SiteId,
        (instance, configured): ([u8; 32], bool),
        person: PrincipalId,
        writes: &[(LineageId, SiteId, Id, crate::instances::Labeled)],
        deletes: &[RowKey],
    ) -> Result<u64> {
        let mut changed = BTreeMap::new();
        for (lineage, column, row, value) in writes {
            if *lineage == relation.lineage && *column == site {
                changed.insert(
                    *row.as_bytes(),
                    crate::instances::encode(value)?.len() as u64,
                );
            }
        }
        let table = self.catalog.schema(relation)?.table(relation);
        let sql = format!(
            "SELECT s.owner, length(s.payload) FROM owner_state s
            JOIN {table} r ON r.id=s.owner
            WHERE s.lineage=? AND s.site=? AND s.partition=?
              AND (r.owner=? OR (? AND NOT EXISTS (
                  SELECT 1 FROM instances i
                  WHERE i.lineage=s.lineage AND i.owner IS NULL AND i.id=r.owner
              )))"
        );
        self.db.scan(
            &sql,
            params![relation.lineage.0, site.0, person.0, instance, configured],
            |raw| {
                changed.entry(raw.get(0)?).or_insert(raw.get(1)?);
                Ok(true)
            },
        )?;
        for (key, id) in deletes {
            if *key == relation {
                changed.remove(id);
            }
        }
        Ok(changed.values().map(|bytes| bytes + 32).sum())
    }

    /// Personal fields of a part belong to the instance that holds its
    /// application. Include rows the same event adds or drops.
    pub fn personal_part_bytes<'a>(
        &self,
        lineage: LineageId,
        instance: [u8; 32],
        person: PrincipalId,
        writes: impl Iterator<Item = (SiteId, Id, &'a crate::instances::Labeled)>,
        deletes: &[RowKey],
    ) -> Result<u64> {
        let mut changed = BTreeMap::new();
        for (site, owner, value) in writes {
            changed.insert(
                (*owner.as_bytes(), site.0),
                crate::instances::encode(value)?.len() as u64,
            );
        }
        self.db.scan(
            "SELECT p.owner,p.site,length(s.payload) FROM part_owners p
             JOIN owner_state s USING(owner,site,lineage)
             WHERE p.lineage=? AND p.instance=? AND s.partition=?",
            params![lineage.0, instance, person.0],
            |raw| {
                changed
                    .entry((raw.get(0)?, raw.get(1)?))
                    .or_insert(raw.get(2)?);
                Ok(true)
            },
        )?;
        for (_, id) in deletes {
            changed.retain(|(owner, _), _| owner != id);
        }
        Ok(changed.values().map(|bytes| bytes + 32).sum())
    }
}

pub(crate) type Origins = BTreeMap<RowKey, Option<PrincipalId>>;

#[derive(Default)]
struct Usage {
    rows: u64,
    bytes: u64,
    affected: bool,
}

impl Snapshot<'_> {
    /// Projects the final charge of each key over the durable rows and this
    /// batch's accepted prefix. Only new rows acquire the acting principal.
    pub(crate) fn fits_sender(
        &self,
        limits: SenderLimits,
        actor: PrincipalId,
        pending: &BTreeMap<RowKey, RowChange>,
        origins: &Origins,
        overlay: &mut EventOverlay,
    ) -> Result<bool> {
        let mut totals = BTreeMap::new();
        self.db.scan(
            "SELECT principal, COUNT(*), SUM(bytes) FROM sender_rows GROUP BY principal",
            [],
            |r| {
                totals.insert(
                    PrincipalId(r.get(0)?),
                    Usage {
                        rows: r.get(1)?,
                        bytes: r.get(2)?,
                        affected: false,
                    },
                );
                Ok(true)
            },
        )?;
        // Collapse repeated writes in the same order as BatchRows::merge.
        let mut changes = BTreeMap::new();
        for (&key, change) in pending {
            changes.insert(key, (change.after.as_ref(), false));
        }
        for (relation, row) in &overlay.upserts {
            changes.insert((*relation, row.id), (Some(row), true));
        }
        for &key in &overlay.deletes {
            changes.insert(key, (None, true));
        }
        for (key, (row, current)) in changes {
            let prior = charge(self.db, key)?;
            if let Some((sender, bytes)) = prior {
                let usage = totals
                    .get_mut(&sender)
                    .ok_or(Error::Format("Missing sender total"))?;
                usage.rows = usage.rows.saturating_sub(1);
                usage.bytes = usage.bytes.saturating_sub(bytes);
            }
            let Some(row) = row else { continue };
            let created = match pending.get(&key) {
                Some(change) => change.after.is_none(),
                None => prior.is_none() && self.get(key.0, &key.1)?.is_none(),
            };
            let sender = if created {
                overlay.sender_origins.insert(key, Some(actor));
                Some(actor)
            } else {
                origins
                    .get(&key)
                    .copied()
                    .unwrap_or_else(|| prior.map(|v| v.0))
            };
            if let Some(sender) = sender {
                let usage = totals.entry(sender).or_default();
                usage.rows += 1;
                usage.bytes += encoded_bytes(self.catalog.schema(key.0)?, row)?;
                usage.affected |= current;
            }
        }
        let mut space = Usage::default();
        for usage in totals.values() {
            // A member can grow one sender's rows past its own limit.
            // Other senders keep their individual allowances.
            if usage.affected
                && (usage.rows > limits.rows_per_principal
                    || usage.bytes > limits.bytes_per_principal)
            {
                return Ok(false);
            }
            space.rows += usage.rows;
            space.bytes += usage.bytes;
        }
        Ok(space.rows <= limits.rows && space.bytes <= limits.bytes)
    }
}

pub(super) fn remove(db: &Database, (relation, id): RowKey) -> Result<()> {
    db.execute(
        "DELETE FROM sender_rows WHERE lineage=? AND relation=? AND row_id=?",
        params![relation.lineage.0, relation.relation.0, id],
    )?;
    Ok(())
}

fn charge(db: &Database, (relation, id): RowKey) -> Result<Option<(PrincipalId, u64)>> {
    Ok(db
        .query(
            "SELECT principal, bytes FROM sender_rows WHERE lineage=? AND relation=? AND row_id=?",
            params![relation.lineage.0, relation.relation.0, id],
            |r| Ok((PrincipalId(r.get(0)?), r.get(1)?)),
        )?
        .pop())
}

pub(super) fn refresh(
    db: &Database,
    relation: RelationKey,
    schema: &Schema,
    row: &Row,
) -> Result<()> {
    if charge(db, (relation, row.id))?.is_some() {
        db.execute(
            "UPDATE sender_rows SET bytes=? WHERE lineage=? AND relation=? AND row_id=?",
            params![
                encoded_bytes(schema, row)?,
                relation.lineage.0,
                relation.relation.0,
                row.id
            ],
        )?;
    }
    Ok(())
}

/// Records lifetime changes in the same transaction as the application row.
pub(crate) fn transition(
    db: &Database,
    key: RowKey,
    schema: &Schema,
    new: bool,
    row: Option<&Row>,
    origins: &Origins,
) -> Result<Option<SenderChange>> {
    let (relation, id) = key;
    let after = match row {
        None => None,
        Some(_) => match origins.get(&key) {
            None => return Ok(None),
            Some(sender) => *sender,
        },
    };
    let before = if new {
        None
    } else {
        charge(db, key)?.map(|v| v.0)
    };
    if before == after {
        return Ok(None);
    }
    if let (Some(sender), Some(row)) = (after, row) {
        db.execute(
            "INSERT OR REPLACE INTO sender_rows VALUES(?,?,?,?,?)",
            params![
                relation.lineage.0,
                relation.relation.0,
                id,
                sender.0,
                encoded_bytes(schema, row)?
            ],
        )?;
    } else if row.is_some() {
        remove(db, key)?;
    }
    Ok(Some(SenderChange { before, after }))
}
