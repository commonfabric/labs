//! STORE-79–80. Text lives in the ordinary row overlay. The append-only
//! operations and indexed positions below share its verdict and transaction.

use super::*;
use crate::{binding::Database, schema::Value};
use commonfabric_core_ir::{
    collaborative::{Change, Edit, Error as Invalid},
    plan::Text,
};
use rusqlite::params;
use serde::{Deserialize, Serialize};

/// A permanent address, including the supplying plan's lineage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Field {
    #[serde(with = "crate::log::RelationWire")]
    pub relation: RelationKey,
    pub row: RowId,
    pub field: u32,
}

impl Field {
    fn key(self) -> Vec<u8> {
        let mut key = row_key(self.relation, self.row);
        key.extend(self.field.to_be_bytes());
        key
    }

    fn value(self, row: &Row) -> Result<Vec<u16>> {
        let Some(Value::Text(bytes)) = row.fields.get(&self.field) else {
            return Err(Error::Format("Expected a stored text field"));
        };
        Text::from_index_key(bytes)
            .map(|s| s.to_utf16())
            .map_err(|_| Error::Format("Invalid text"))
    }
}

fn row_key(relation: RelationKey, row: RowId) -> Vec<u8> {
    let mut key = relation.lineage.0.to_vec();
    key.extend(relation.relation.0.to_be_bytes());
    key.extend(row);
    key
}

/// RULING-PENDING(LABEL-95) The effective offset label joins these two
/// classes in the reading session's dictionary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Anchor {
    pub holder: Field,
    pub slot: u32,
    pub offset: u32,
    pub right: bool,
    pub writer_label: LabelClassId,
    pub field_label: LabelClassId,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeptEdit {
    pub version: u64,
    pub principal: [u8; 32],
    pub label: LabelClassId,
    pub edit: Edit,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Operation {
    Clear {
        holder: Field,
    },
    Edit {
        field: Field,
        version: u64,
        label: LabelClassId,
        principal: [u8; 32],
        len: u32,
        changes: Vec<(u32, u32, Vec<u16>)>,
    },
    Anchor {
        field: Field,
        anchor: Anchor,
    },
}

impl Operation {
    fn kept(&self) -> Result<KeptEdit> {
        let Self::Edit {
            version,
            label,
            principal,
            len,
            changes,
            ..
        } = self
        else {
            return Err(Error::Format("Expected a text edit"));
        };
        let edit = Edit::new(
            *len,
            changes
                .iter()
                .map(|(from, to, insert)| Change {
                    from: *from,
                    to: *to,
                    insert: insert.clone(),
                })
                .collect(),
        )
        .map_err(|_| Error::Format("Invalid stored edit"))?;
        Ok(KeptEdit {
            version: *version,
            principal: *principal,
            label: *label,
            edit,
        })
    }

    pub(super) fn encode(&self) -> Result<Vec<u8>> {
        rmp_serde::to_vec(self).map_err(|_| Error::Format("Cannot encode text operation"))
    }

    pub(super) fn attribute(&mut self, actor: [u8; 32]) {
        if let Self::Edit { principal, .. } = self {
            *principal = actor;
        }
    }
}

/// Returns the version of a live text field. An unedited field starts at zero.
pub fn version(snapshot: &Snapshot<'_>, field: Field) -> Result<u64> {
    Ok(snapshot
        .db()
        .query(
            "SELECT version FROM text_heads WHERE field=?",
            [field.key()],
            |r| r.get(0),
        )?
        .pop()
        .unwrap_or(0))
}

/// Reads consecutive operations after the supplied version, oldest first.
/// Callers release the log only through the field's read gate.
pub fn since(
    snapshot: &Snapshot<'_>,
    field: Field,
    base: u64,
) -> Result<std::result::Result<Vec<KeptEdit>, Invalid>> {
    let head = version(snapshot, field)?;
    if base > head {
        return Ok(Err(Invalid::Future));
    }
    let mut edits = Vec::new();
    if base < head {
        for bytes in snapshot.db().query(
            "SELECT op FROM text_ops WHERE field=? AND version>? ORDER BY version",
            params![field.key(), base],
            |r| r.get::<_, Vec<u8>>(0),
        )? {
            let op: Operation =
                rmp_serde::from_slice(&bytes).map_err(|_| Error::Format("Invalid text history"))?;
            let kept = op.kept()?;
            if kept.version != base + edits.len() as u64 + 1 {
                return Ok(Err(Invalid::Stale));
            }
            edits.push(kept);
        }
    }
    if head - base != edits.len() as u64 {
        return Ok(Err(Invalid::Stale));
    }
    Ok(Ok(edits))
}

fn positions(db: &Database, field: Field, from: u32) -> Result<Vec<Anchor>> {
    db.query(
        "SELECT anchor FROM text_anchors WHERE target=? AND offset>=? ORDER BY offset,holder",
        params![field.key(), from],
        |r| r.get::<_, Vec<u8>>(0),
    )?
    .into_iter()
    .map(|bytes| rmp_serde::from_slice(&bytes).map_err(|_| Error::Format("Invalid stored anchor")))
    .collect()
}

/// Returns the live positions in field order, with both label components.
pub fn anchors(snapshot: &Snapshot<'_>, field: Field) -> Result<Vec<Anchor>> {
    positions(snapshot.db(), field, 0)
}

impl OverlayView<'_> {
    fn history(
        &self,
        overlay: &EventOverlay,
        field: Field,
        base: Option<u64>,
    ) -> Result<std::result::Result<(u64, Vec<KeptEdit>), Invalid>> {
        let snapshot = self.base.snapshot;
        let schema = super::commit::load_schema(snapshot.db(), field.relation)?;
        if !schema
            .fields
            .get(&field.field)
            .is_some_and(|f| f.collaborative)
        {
            return Ok(Err(Invalid::Invalid));
        }
        let durable = version(snapshot, field)?;
        let mut head = durable;
        let mut edits = Vec::new();
        if let Some(base) = base
            && base < durable
        {
            match since(snapshot, field, base)? {
                Ok(history) => edits = history,
                Err(error) => return Ok(Err(error)),
            }
        }
        for op in self.text.iter().chain(&overlay.text) {
            if let Operation::Edit {
                field: target,
                version,
                ..
            } = op
                && *target == field
            {
                head = *version;
                if base.is_some_and(|v| v < head) {
                    edits.push(op.kept()?);
                }
            }
        }
        if base.is_some_and(|v| v > head) {
            return Ok(Err(Invalid::Future));
        }
        Ok(Ok((head, edits)))
    }

    fn text_row(&self, overlay: &EventOverlay, field: Field) -> Result<Row> {
        if let Some((_, row)) = overlay
            .upserts
            .iter()
            .rev()
            .find(|(r, row)| *r == field.relation && row.id == field.row)
        {
            return Ok(row.clone());
        }
        self.get(field.relation, &field.row)?
            .ok_or(Error::Format("Missing text row"))
    }

    /// Stages a mapped edit as an ordinary write before the commit checker runs.
    /// A missing base denotes the current handler read. Mapping errors leave the
    /// overlay untouched so the handler can report a refusal.
    pub fn edit_text(
        &self,
        overlay: &mut EventOverlay,
        field: Field,
        base: Option<u64>,
        changes: Vec<Change>,
    ) -> Result<std::result::Result<u64, Invalid>> {
        let (head, edits) = match self.history(overlay, field, base)? {
            Ok(v) => v,
            Err(e) => return Ok(Err(e)),
        };
        let mut row = self.text_row(overlay, field)?;
        let units = field.value(&row)?;
        let len = edits
            .first()
            .map_or(units.len() as u32, |k| k.edit.input_len());
        let mapped = Edit::new(len, changes).and_then(|edit| {
            edits
                .iter()
                .try_fold(edit, |edit, k| edit.map(&k.edit, false))
        });
        let edit = match mapped {
            Ok(v) => v,
            Err(e) => return Ok(Err(e)),
        };
        let output = edit
            .apply(&units)
            .map_err(|_| Error::Format("Inconsistent text history"))?;
        let version = head + 1;
        let label = row
            .field_labels
            .get(&field.field)
            .copied()
            .unwrap_or(row.labels.declared);
        row.fields
            .insert(field.field, Value::text(&Text::from_utf16(&output)));
        overlay.upserts.push((field.relation, row));
        overlay.text.push(Operation::Edit {
            field,
            version,
            label,
            principal: [0; 32],
            len: edit.input_len(),
            changes: edit
                .changes()
                .iter()
                .map(|c| (c.from, c.to, c.insert.clone()))
                .collect(),
        });
        Ok(Ok(version))
    }

    /// Stores a position held by another row, rebasing selections over accepted
    /// predecessors in the current batch as well as durable history.
    pub fn anchor_text(
        &self,
        overlay: &mut EventOverlay,
        field: Field,
        base: Option<u64>,
        mut anchor: Anchor,
    ) -> Result<std::result::Result<Anchor, Invalid>> {
        let (_, edits) = match self.history(overlay, field, base)? {
            Ok(v) => v,
            Err(e) => return Ok(Err(e)),
        };
        for kept in edits {
            anchor.offset = match kept.edit.position(anchor.offset, anchor.right) {
                Ok(v) => v,
                Err(e) => return Ok(Err(e)),
            };
        }
        let row = self.text_row(overlay, field)?;
        if anchor.offset as usize > field.value(&row)?.len() {
            return Ok(Err(Invalid::Invalid));
        }
        anchor.field_label = row
            .field_labels
            .get(&field.field)
            .copied()
            .unwrap_or(row.labels.declared);
        self.text_row(overlay, anchor.holder)?;
        overlay.text.push(Operation::Anchor { field, anchor });
        Ok(Ok(anchor))
    }
}

fn save(db: &Database, field: Field, anchor: Anchor) -> Result<()> {
    let bytes = rmp_serde::to_vec(&anchor).map_err(|_| Error::Format("Cannot encode anchor"))?;
    let mut holder = anchor.holder.key();
    holder.extend(anchor.slot.to_be_bytes());
    db.execute(
        "INSERT OR REPLACE INTO text_anchors VALUES (?,?,?,?,?,?)",
        params![
            holder,
            row_key(anchor.holder.relation, anchor.holder.row),
            field.key(),
            row_key(field.relation, field.row),
            anchor.offset,
            bytes
        ],
    )?;
    Ok(())
}

pub(super) fn write(db: &Database, batch: i64, op: &Operation) -> Result<()> {
    match op {
        Operation::Edit {
            field,
            version,
            label,
            ..
        } => {
            let edit = op.kept()?.edit;
            let key = field.key();
            db.execute(
                "INSERT INTO text_ops VALUES (?,?,?,?)",
                params![key, version, batch, op.encode()?],
            )?;
            db.execute(
                "INSERT OR REPLACE INTO text_heads VALUES (?,?,?)",
                params![key, row_key(field.relation, field.row), version],
            )?;
            for mut a in positions(db, *field, 0)? {
                if edit
                    .changes()
                    .first()
                    .is_some_and(|first| a.offset >= first.from)
                {
                    a.offset = edit
                        .position(a.offset, a.right)
                        .map_err(|_| Error::Format("Inconsistent anchor"))?;
                } else if a.field_label == *label {
                    continue;
                }
                a.field_label = *label;
                save(db, *field, a)?;
            }
        }
        Operation::Anchor { field, anchor } => save(db, *field, *anchor)?,
        Operation::Clear { holder } => {
            let mut from = holder.key();
            let mut to = from.clone();
            from.extend(0u32.to_be_bytes());
            to.extend(u32::MAX.to_be_bytes());
            db.execute(
                "DELETE FROM text_anchors WHERE holder BETWEEN ? AND ?",
                params![from, to],
            )?;
        }
    }
    Ok(())
}

pub(crate) fn remove(db: &Database, relation: RelationKey, row: RowId) -> Result<()> {
    let id = row_key(relation, row);
    db.execute(
        "DELETE FROM text_anchors WHERE owner=?1 OR source=?1",
        [&id],
    )?;
    db.execute(
        "DELETE FROM text_ops WHERE field IN (SELECT field FROM text_heads WHERE source=?)",
        [&id],
    )?;
    db.execute("DELETE FROM text_heads WHERE source=?", [id])?;
    Ok(())
}

/// Returns the earliest base the kept suffix can still map.
pub fn floor(snapshot: &Snapshot<'_>, field: Field) -> Result<u64> {
    let first = snapshot
        .db()
        .query(
            "SELECT version FROM text_ops WHERE field=? ORDER BY version LIMIT 1",
            [field.key()],
            |r| r.get::<_, u64>(0),
        )?
        .pop();
    match first {
        Some(version) => version
            .checked_sub(1)
            .ok_or(Error::Format("Invalid text history floor")),
        None => version(snapshot, field),
    }
}

impl EventOverlay {
    /// Removes the endpoints when their holding field is cleared or rebound.
    pub fn clear_anchors(&mut self, holder: Field) {
        self.text.push(Operation::Clear { holder });
    }

    /// Applies the executor's admitted effective label to both copies.
    pub fn set_text_label(&mut self, target: Field, class: LabelClassId) -> Result<()> {
        if let Some(Operation::Edit { field, label, .. }) = self.text.last_mut()
            && *field == target
            && let Some((relation, row)) = self.upserts.last_mut()
            && *relation == target.relation
            && row.id == target.row
        {
            row.field_labels.insert(target.field, class);
            *label = class;
            return Ok(());
        }
        Err(Error::Format("Missing staged text edit"))
    }
}
