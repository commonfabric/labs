//! STORE-79–80. Text lives in the ordinary row overlay. The append-only
//! operations and indexed positions below share its verdict and transaction.

use super::*;
use crate::{binding::Database, schema::Value};
use commonfabric_core_ir::{
    collaborative::{Change, Edit, Error as Invalid},
    plan::{ExecutablePlan, FieldId, LineageId, RelationId, StorageClass, Text},
};
use commonfabric_core_kernel::text::{self as spans, Span, SpanToken, Unit};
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
    pub provisional: Option<Provisional>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provisional: Option<Box<Provisional>>,
    },
    Anchor {
        field: Field,
        anchor: Anchor,
        #[serde(skip)]
        original: Option<(u64, u32)>,
    },
}

impl PlaneRecord {
    /// Whether the record is an edit of a text field. The batch that holds it
    /// lists the row of that field as changed.
    pub fn edits_text(&self) -> bool {
        let Self::Text { record } = self else {
            return false;
        };
        matches!(rmp_serde::from_slice(record), Ok(Operation::Edit { .. }))
    }
}

impl Operation {
    fn kept(&self) -> Result<KeptEdit> {
        let Self::Edit {
            version,
            label,
            principal,
            len,
            changes,
            provisional,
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
            provisional: provisional.as_deref().cloned(),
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

/// Finds the relations whose rows can be either end of a live position.
/// The source and owner indexes answer each probe without reading the
/// positions. A lineage without positions needs just one probe.
pub fn position_relations(
    snapshot: &Snapshot<'_>,
    lineage: LineageId,
    relations: impl Iterator<Item = RelationId>,
) -> Result<std::collections::BTreeSet<RelationId>> {
    let bound = |relation, byte| row_key(RelationKey { lineage, relation }, [byte; 32]);
    let db = snapshot.db();
    let mut found = std::collections::BTreeSet::new();
    if db
        .query(
            "SELECT 1 FROM text_anchors WHERE source BETWEEN ? AND ? LIMIT 1",
            params![
                bound(RelationId(0), 0),
                bound(RelationId(u32::MAX), u8::MAX)
            ],
            |_| Ok(()),
        )?
        .is_empty()
    {
        return Ok(found);
    }
    for relation in relations {
        if !db
            .query(
                "SELECT 1 FROM text_anchors WHERE source BETWEEN ?1 AND ?2
             UNION ALL SELECT 1 FROM text_anchors WHERE owner BETWEEN ?1 AND ?2 LIMIT 1",
                params![bound(relation, 0), bound(relation, u8::MAX)],
                |_| Ok(()),
            )?
            .is_empty()
        {
            found.insert(relation);
        }
    }
    Ok(found)
}

/// The rows holding positions in this row's text and the rows supplying
/// text for positions in this row. A range has two slots but one holder.
pub fn position_neighbors(
    snapshot: &Snapshot<'_>,
    relation: RelationKey,
    row: RowId,
) -> Result<Vec<(RelationId, RowId)>> {
    let invalid = || Error::Format("Invalid position row key");
    snapshot
        .db()
        .query(
            "SELECT owner FROM text_anchors WHERE source=?1
         UNION SELECT source FROM text_anchors WHERE owner=?1",
            [row_key(relation, row)],
            |r| r.get::<_, Vec<u8>>(0),
        )?
        .into_iter()
        .map(|key| {
            let suffix = key
                .strip_prefix(relation.lineage.0.as_slice())
                .ok_or_else(invalid)?;
            let (id, row) = suffix.split_at_checked(4).ok_or_else(invalid)?;
            Ok((
                RelationId(u32::from_be_bytes(id.try_into().map_err(|_| invalid())?)),
                row.try_into().map_err(|_| invalid())?,
            ))
        })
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
        part: Option<&ExecutablePlan>,
    ) -> Result<std::result::Result<(u64, Vec<KeptEdit>), Invalid>> {
        let snapshot = self.base.snapshot;
        // A part has no table of its own. Its installed plan supplies the
        // schema for the field that the page walk selected.
        let collaborative = match part {
            Some(plan) => {
                plan.header.lineage == field.relation.lineage
                    && plan
                        .relations
                        .get(&field.relation.relation)
                        .and_then(|r| r.fields.get(&FieldId(field.field)))
                        .is_some_and(|f| f.storage == StorageClass::CollaborativeText)
            }
            None => super::commit::load_schema(snapshot.db(), field.relation)?
                .fields
                .get(&field.field)
                .is_some_and(|f| f.collaborative),
        };
        if !collaborative {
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
        self.edit_text_of(overlay, field, base, changes, None)
    }

    /// Stages an editor change against the installed schema of a page or part.
    pub fn edit_text_of(
        &self,
        overlay: &mut EventOverlay,
        field: Field,
        base: Option<u64>,
        changes: Vec<Change>,
        part: Option<&ExecutablePlan>,
    ) -> Result<std::result::Result<u64, Invalid>> {
        let (head, edits) = match self.history(overlay, field, base, part)? {
            Ok(v) => v,
            Err(e) => return Ok(Err(e)),
        };
        let row = self.text_row(overlay, field)?;
        let units = field.value(&row)?;
        let len = edits
            .first()
            .map_or(units.len() as u32, |k| k.edit.input_len());
        let mapped = Edit::new(len, changes)
            .and_then(|edit| edits.iter().try_fold(edit, |edit, k| k.map(&edit)));
        let edit = match mapped {
            Ok(v) => v,
            Err(e) => return Ok(Err(e)),
        };
        // Admission keys are absent on replay. Recover the original identity
        // from the source operation and rebuild the slices from handler output.
        let (token, key) = if let Some(records) = self.replay_text {
            let record = records
                .iter()
                .filter_map(|r| match r {
                    PlaneRecord::Text { record } => Some(record),
                    _ => None,
                })
                .nth(self.text.len() + overlay.text.len())
                .ok_or(Error::Format("Missing replay edit"))?;
            let Operation::Edit { provisional, .. } =
                rmp_serde::from_slice(record).map_err(|_| Error::Format("Invalid replay edit"))?
            else {
                return Err(Error::Format("Expected replay edit"));
            };
            let Some(p) = provisional else {
                return Self::stage_edit(overlay, field, head, row, &units, edit, None);
            };
            (p.span_token, p.burst_id)
        } else {
            let event = self.current;
            let key = event
                .retry_key
                .clone()
                .unwrap_or_else(|| event.ingress.to_be_bytes().to_vec());
            (
                span_token(
                    &self.base.snapshot.db().identity()?.instance_id,
                    &event.principal,
                    &event.target,
                    &key,
                ),
                key,
            )
        };
        let mut p = Provisional {
            base_version: head,
            span_token: token,
            burst_id: key,
            spans: Vec::new(),
            mapped_offsets: Vec::new(),
            ties: Vec::new(),
            relocations: Vec::new(),
            ordinary: true,
        };
        let mut coord = 0u32;
        for op in &overlay.text {
            if let Operation::Edit {
                field: target,
                provisional: Some(previous),
                ..
            } = op
                && *target == field
                && previous.span_token == token
            {
                for span in &previous.spans {
                    for delta in span.deltas(token) {
                        coord = coord.max(delta.coord_start + delta.len);
                    }
                }
            }
        }
        for c in edit.changes().iter().filter(|c| !c.insert.is_empty()) {
            p.mapped_offsets.push(c.from);
            p.spans.push(Span {
                base_offset: c.from,
                anchor: None,
                slices: vec![spans::Slice::Surviving {
                    coord_start: coord,
                    text: c.insert.clone(),
                }],
            });
            let Some(next) = coord.checked_add(c.insert.len() as u32) else {
                return Ok(Err(Invalid::Limit));
            };
            coord = next;
        }
        Self::stage_edit(overlay, field, head, row, &units, edit, Some(Box::new(p)))
    }

    fn stage_edit(
        overlay: &mut EventOverlay,
        field: Field,
        head: u64,
        mut row: Row,
        units: &[u16],
        edit: Edit,
        provisional: Option<Box<Provisional>>,
    ) -> Result<std::result::Result<u64, Invalid>> {
        let output = edit
            .apply(units)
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
            provisional,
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
        anchor: Anchor,
    ) -> Result<std::result::Result<Anchor, Invalid>> {
        self.anchor_text_of(overlay, field, base, anchor, None)
    }

    /// A position and an edit of a part use the same installed declaration.
    pub fn anchor_text_of(
        &self,
        overlay: &mut EventOverlay,
        field: Field,
        base: Option<u64>,
        mut anchor: Anchor,
        part: Option<&ExecutablePlan>,
    ) -> Result<std::result::Result<Anchor, Invalid>> {
        let (_, edits) = match self.history(overlay, field, base, part)? {
            Ok(v) => v,
            Err(e) => return Ok(Err(e)),
        };
        let row = self.text_row(overlay, field)?;
        self.text_row(overlay, anchor.holder)?;
        let original = base.map(|version| (version, anchor.offset));
        let mut partner = match overlay.text.last_mut() {
            Some(Operation::Anchor {
                field: source,
                anchor: first,
                original: Some((version, offset)),
            }) if *source == field
                && Some(*version) == base
                && first.holder == anchor.holder
                && first.slot != anchor.slot
                && !first.right
                && !anchor.right =>
            {
                Some((first, *offset))
            }
            _ => None,
        };
        for kept in edits {
            let mapped = if let Some((_, offset)) = &mut partner {
                kept.range(*offset, anchor.offset).map(|(a, b)| {
                    *offset = a;
                    b
                })
            } else {
                kept.position(anchor.offset, anchor.right)
            };
            anchor.offset = match mapped {
                Ok(v) => v,
                Err(e) => return Ok(Err(e)),
            };
        }
        if anchor.offset as usize > field.value(&row)?.len() {
            return Ok(Err(Invalid::Invalid));
        }
        anchor.field_label = row
            .field_labels
            .get(&field.field)
            .copied()
            .unwrap_or(row.labels.declared);
        if let Some((first, offset)) = partner {
            first.offset = offset;
        }
        overlay.text.push(Operation::Anchor {
            field,
            anchor,
            original,
        });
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
            let kept = op.kept()?;
            let edit = &kept.edit;
            let key = field.key();
            db.execute(
                "INSERT INTO text_ops VALUES (?,?,?,?)",
                params![key, version, batch, op.encode()?],
            )?;
            db.execute(
                "INSERT OR REPLACE INTO text_heads VALUES (?,?,?)",
                params![key, row_key(field.relation, field.row), version],
            )?;
            let mut anchors = positions(db, *field, 0)?;
            let mut paired = BTreeSet::new();
            if kept
                .provisional
                .as_ref()
                .is_some_and(|p| !p.relocations.is_empty())
            {
                // A shared boundary alone cannot say which child a range
                // selects. Translate both slots of the holding field together.
                let mut holders = BTreeMap::<_, Vec<usize>>::new();
                for (i, a) in anchors.iter().enumerate() {
                    if !a.right {
                        holders.entry(a.holder.key()).or_default().push(i);
                    }
                }
                for indices in holders.values() {
                    if let &[i, j] = indices.as_slice() {
                        let (from, to) = kept
                            .range(anchors[i].offset, anchors[j].offset)
                            .map_err(|_| Error::Format("Invalid stored range"))?;
                        anchors[i].offset = from;
                        anchors[j].offset = to;
                        paired.extend([i, j]);
                    }
                }
            }
            for (i, mut a) in anchors.into_iter().enumerate() {
                if paired.contains(&i) {
                    a.field_label = *label;
                    save(db, *field, a)?;
                    continue;
                }
                if edit
                    .changes()
                    .first()
                    .is_some_and(|first| a.offset >= first.from)
                {
                    a.offset = kept
                        .position(a.offset, a.right)
                        .map_err(|_| Error::Format("Inconsistent anchor"))?;
                } else if a.field_label == *label {
                    continue;
                }
                a.field_label = *label;
                save(db, *field, a)?;
            }
        }
        Operation::Anchor { field, anchor, .. } => save(db, *field, *anchor)?,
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

/// Resolves a provisional attachment once both endpoints are durable.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Tie {
    pub child: SpanToken,
    pub anchor_burst_id: Vec<u8>,
    pub span_ordinal: u32,
    pub sub_offset: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Relocation {
    pub old_child_start: u32,
    pub new_child_start: u32,
    pub len: u32,
}

/// The private retry key stays in the log. Projections expose only the token.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Provisional {
    pub base_version: u64,
    pub span_token: SpanToken,
    pub burst_id: Vec<u8>,
    pub spans: Vec<Span>,
    /// Each site mapped to the version immediately preceding this edit.
    pub mapped_offsets: Vec<u32>,
    pub ties: Vec<Tie>,
    pub relocations: Vec<Relocation>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ordinary: bool,
}

impl KeptEdit {
    pub fn position(&self, offset: u32, right: bool) -> std::result::Result<u32, Invalid> {
        if let Some(p) = &self.provisional {
            // Prefer the child starting here at a shared boundary. A paired
            // end instead follows the last selected unit through range().
            let mut left_end = None;
            for r in &p.relocations {
                let start = r.old_child_start;
                let end = start + r.len;
                if (start..end).contains(&offset) {
                    return Ok(r.new_child_start + (offset - start));
                }
                if offset == end && !right {
                    left_end = Some(r.new_child_start + r.len);
                }
            }
            if let Some(at) = left_end {
                return Ok(at);
            }
        }
        self.edit.position(offset, right)
    }

    /// Ordinary mapping retains the parts outside the replaced group. Each
    /// intersected child contributes its own deletion in destination order.
    pub fn map(&self, edit: &Edit) -> std::result::Result<Edit, Invalid> {
        let Some(p) = self
            .provisional
            .as_ref()
            .filter(|p| !p.relocations.is_empty())
        else {
            return edit.map(&self.edit, false);
        };
        let mut ordinary = edit.changes().to_vec();
        let mut mapped = Vec::new();
        for c in &mut ordinary {
            for r in &p.relocations {
                let start = r.old_child_start;
                let end = start + r.len;
                let from = c.from.max(start);
                let to = c.to.min(end);
                if from < to || (c.from == c.to && from == to && !c.insert.is_empty()) {
                    mapped.push(Change {
                        from: r.new_child_start + (from - start),
                        to: r.new_child_start + (to - start),
                        insert: if from == c.from {
                            std::mem::take(&mut c.insert)
                        } else {
                            vec![]
                        },
                    });
                }
            }
        }
        let rest = Edit::new(edit.input_len(), ordinary)?.map(&self.edit, false)?;
        mapped.extend_from_slice(rest.changes());
        mapped.sort_by_key(|c| (c.from, c.to));
        Edit::new(self.edit.output_len(), mapped)
    }

    fn range(&self, from: u32, to: u32) -> std::result::Result<(u32, u32), Invalid> {
        if from > to {
            return self.range(to, from).map(|(a, b)| (b, a));
        }
        if from == to {
            let at = self.position(from, false)?;
            return Ok((at, at));
        }
        if !self.provisional.as_ref().is_some_and(|p| {
            p.relocations
                .iter()
                .any(|r| from < r.old_child_start + r.len && to > r.old_child_start)
        }) {
            // A range touching a moved child from outside stays on the
            // corresponding edge of the replacement.
            return Ok((
                self.edit.position(from, false)?,
                self.edit.position(to, false)?,
            ));
        }
        let selection = Edit::new(
            self.edit.input_len(),
            vec![Change {
                from,
                to,
                insert: vec![],
            }],
        )?;
        let relocated = self.map(&selection)?;
        match (relocated.changes().first(), relocated.changes().last()) {
            (Some(first), Some(last)) => Ok((first.from, last.to)),
            _ => {
                let at = self.position(from, false)?;
                Ok((at, at))
            }
        }
    }
}

/// STORE-88 uses the sequencer's canonical principal and target. A reconnect
/// can reproduce a token without retaining any speculative session state.
pub fn span_token(
    secret: &[u8; 32],
    principal: &[u8; 32],
    target: &[u8],
    retry_key: &[u8],
) -> SpanToken {
    commonfabric_core_identity::mac128(
        secret,
        &[
            b"cf-text-burst-v2\0".as_slice(),
            principal,
            &(target.len() as u32).to_le_bytes(),
            target,
            retry_key,
        ]
        .concat(),
    )
}

impl OverlayView<'_> {
    pub fn provisional_token(&self, event: &QueuedEvent) -> Result<SpanToken> {
        let key = event
            .retry_key
            .as_deref()
            .ok_or(Error::Format("Missing text retry key"))?;
        Ok(span_token(
            &self.base.snapshot.db().identity()?.instance_id,
            &event.principal,
            &event.target,
            key,
        ))
    }

    /// Stages a coalesced insertion action from a live seal or a retry. One
    /// operation contains every insertion site and advances the version once.
    pub fn edit_burst(
        &self,
        overlay: &mut EventOverlay,
        field: Field,
        base: u64,
        event: &QueuedEvent,
        spans: Vec<Span>,
    ) -> Result<std::result::Result<u64, Invalid>> {
        let (head, history) = match self.history(overlay, field, Some(base), None)? {
            Ok(v) => v,
            Err(e) => return Ok(Err(e)),
        };
        let row = self.text_row(overlay, field)?;
        let mut p = Provisional {
            mapped_offsets: vec![],
            base_version: base,
            span_token: self.provisional_token(event)?,
            burst_id: event.retry_key.clone().unwrap_or_default(),
            spans,
            ties: vec![],
            relocations: vec![],
            ordinary: false,
        };
        let units = field.value(&row)?;
        let edit = match compose(&units, &history, &mut p) {
            Ok(edit) => edit,
            Err(e) => return Ok(Err(e)),
        };
        Self::stage_edit(overlay, field, head, row, &units, edit, Some(Box::new(p)))
    }

    /// Rebuilds the operation from the source log's trusted identity and
    /// coordinates. The replay sequencer compares the complete encoded record.
    pub fn replay_burst(
        &self,
        overlay: &mut EventOverlay,
        field: Field,
        record: &PlaneRecord,
    ) -> Result<std::result::Result<u64, Invalid>> {
        let PlaneRecord::Text { record } = record else {
            return Err(Error::Format("Expected logged text"));
        };
        let Operation::Edit {
            field: stored,
            version,
            provisional: Some(mut p),
            ..
        } = rmp_serde::from_slice(record).map_err(|_| Error::Format("Invalid text history"))?
        else {
            return Err(Error::Format("Expected logged burst"));
        };
        if p.ordinary || stored != field {
            return Err(Error::Format("Wrong replay field"));
        }
        let (head, history) = match self.history(overlay, field, Some(p.base_version), None)? {
            Ok(h) => h,
            Err(e) => return Ok(Err(e)),
        };
        if version != head + 1 {
            return Err(Error::Format("Wrong replay version"));
        }
        let row = self.text_row(overlay, field)?;
        p.ties.clear();
        p.relocations.clear();
        p.mapped_offsets.clear();
        let units = field.value(&row)?;
        let edit = match compose(&units, &history, &mut p) {
            Ok(e) => e,
            Err(e) => return Ok(Err(e)),
        };
        Self::stage_edit(overlay, field, head, row, &units, edit, Some(p))
    }
}

/// Flattens the action's sites in durable offset order so a tie names one
/// specific slice even when a burst inserted at several sites.
fn resolve_tie(sites: &[Span], site: &Span, anchor: spans::Anchor) -> Option<(u32, u32)> {
    let (ordinal, offset) = site.resolve(anchor)?;
    let prior = sites
        .iter()
        .take_while(|s| !std::ptr::eq(*s, site))
        .map(|s| s.slices.len())
        .sum::<usize>();
    Some((ordinal.checked_add(prior.try_into().ok()?)?, offset))
}

fn compose(
    units: &[u16],
    history: &[KeptEdit],
    p: &mut Provisional,
) -> std::result::Result<Edit, Invalid> {
    if !spans::valid(&p.spans)
        || p.spans
            .windows(2)
            .any(|w| w[0].base_offset > w[1].base_offset)
    {
        return Err(Invalid::Invalid);
    }
    let mut changes = Vec::new();
    let mut shift = 0u32;
    for sites in p.spans.chunk_by(|a, b| a.base_offset == b.base_offset) {
        let mut start = sites[0].base_offset;
        let mut end = start;
        let mut members = Vec::new();
        let mut erased = BTreeSet::new();
        for kept in history {
            if let Some(prior) = kept.provisional.as_ref().filter(|p| !p.ordinary) {
                if prior.span_token == p.span_token {
                    return Err(Invalid::Invalid);
                }
                for (other, &at) in prior.spans.iter().zip(&prior.mapped_offsets) {
                    if !(start..=end).contains(&at) {
                        continue;
                    }
                    for span in sites {
                        if let Some(a) = span.anchor
                            && a.span_token == prior.span_token
                            && let Some((span_ordinal, sub_offset)) =
                                resolve_tie(&prior.spans, other, a)
                        {
                            p.ties.push(Tie {
                                child: p.span_token,
                                anchor_burst_id: prior.burst_id.clone(),
                                span_ordinal,
                                sub_offset,
                            });
                        }
                    }
                    let mut other = other.clone();
                    if let Some(a) = other.anchor
                        && a.span_token == p.span_token
                    {
                        if let Some((span_ordinal, sub_offset)) =
                            sites.iter().find_map(|span| resolve_tie(&p.spans, span, a))
                        {
                            p.ties.push(Tie {
                                child: prior.span_token,
                                anchor_burst_id: p.burst_id.clone(),
                                span_ordinal,
                                sub_offset,
                            });
                        } else {
                            // An unresolvable orphan cannot veto its parent's commit.
                            other.anchor = None;
                        }
                    }
                    members.push((prior.span_token, other));
                }
            } else {
                let visible = visible_group(&members, &erased)?;
                let mut coord = kept
                    .provisional
                    .as_ref()
                    .and_then(|p| p.spans.first()?.deltas(p.span_token).next())
                    .map_or(0, |d| d.coord_start);
                let mut legacy = [0; 16];
                legacy[..8].copy_from_slice(&kept.version.to_be_bytes());
                let token = kept.provisional.as_ref().map_or(legacy, |p| p.span_token);
                for c in kept.edit.changes() {
                    let from = c.from.saturating_sub(start) as usize;
                    let to = c.to.saturating_sub(start) as usize;
                    erased.extend(
                        visible
                            .iter()
                            .take(to)
                            .skip(from)
                            .map(|u| (u.token, u.coord)),
                    );
                    if !c.insert.is_empty() && (start..=end).contains(&c.from) {
                        // A current-version insertion between two orphan units
                        // travels with the unit immediately to its right.
                        let anchor = visible.get(from).map(|u| spans::Anchor {
                            span_token: u.token,
                            coord: u.coord,
                            side: spans::Side::Before,
                        });
                        members.push((
                            token,
                            Span {
                                base_offset: c.from,
                                anchor,
                                slices: vec![spans::Slice::Surviving {
                                    coord_start: coord,
                                    text: c.insert.clone(),
                                }],
                            },
                        ));
                    }
                    coord += c.insert.len() as u32;
                }
            }
            start = kept.edit.position(start, false)?;
            end = kept.edit.position(end, true)?;
        }
        if end as usize > units.len() {
            return Err(Invalid::Invalid);
        }
        p.mapped_offsets
            .extend(std::iter::repeat_n(end, sites.len()));
        let mut group: Vec<_> = members.iter().map(|(token, s)| (*token, s)).collect();
        let before = visible_group(&members, &erased)?;
        group.extend(sites.iter().map(|s| (p.span_token, s)));
        let mut after = spans::layout(&group).ok_or(Invalid::Invalid)?;
        after.retain(|u| !erased.contains(&(u.token, u.coord)));
        let added = u32::try_from(after.len() - before.len()).map_err(|_| Invalid::Limit)?;
        if before.is_empty() {
            changes.push(Change {
                from: end,
                to: end,
                insert: after.iter().map(|u| u.value).collect(),
            });
        } else {
            let current = &units[start as usize..end as usize];
            if !before.iter().map(|u| u.value).eq(current.iter().copied()) {
                return Err(Invalid::Invalid);
            }
            split_group(
                start,
                shift,
                &before,
                &after,
                p.span_token,
                &mut changes,
                &mut p.relocations,
            )?;
        }
        shift = shift.checked_add(added).ok_or(Invalid::Limit)?;
    }
    Edit::new(units.len() as u32, changes)
}

fn visible_group(
    members: &[(SpanToken, Span)],
    erased: &BTreeSet<(SpanToken, u32)>,
) -> std::result::Result<Vec<Unit>, Invalid> {
    let group: Vec<_> = members.iter().map(|(token, s)| (*token, s)).collect();
    let mut units = spans::layout(&group).ok_or(Invalid::Invalid)?;
    units.retain(|u| !erased.contains(&(u.token, u.coord)));
    Ok(units)
}

fn split_group(
    start: u32,
    shift: u32,
    before: &[Unit],
    after: &[Unit],
    token: SpanToken,
    changes: &mut Vec<Change>,
    relocations: &mut Vec<Relocation>,
) -> std::result::Result<(), Invalid> {
    let old = after.iter().filter(|u| u.token != token);
    if old.eq(before) {
        let mut at = start;
        for run in after.chunk_by(|a, b| (a.token == token) == (b.token == token)) {
            if run[0].token == token {
                changes.push(Change {
                    from: at,
                    to: at,
                    insert: run.iter().map(|u| u.value).collect(),
                });
            } else {
                at += run.len() as u32
            }
        }
        return Ok(());
    }
    let positions: BTreeMap<_, _> = after
        .iter()
        .enumerate()
        .map(|(i, u)| ((u.token, u.coord), i as u32))
        .collect();
    let mut previous = None;
    for (i, unit) in before.iter().enumerate() {
        let old_child_start = start + i as u32;
        let new_child_start = start
            .checked_add(shift)
            .and_then(|x| x.checked_add(positions[&(unit.token, unit.coord)]))
            .ok_or(Invalid::Limit)?;
        if previous == Some(unit.token)
            && let Some(last) = relocations.last_mut()
            && last.new_child_start + last.len == new_child_start
        {
            last.len += 1;
        } else {
            relocations.push(Relocation {
                old_child_start,
                new_child_start,
                len: 1,
            });
        }
        previous = Some(unit.token);
    }
    changes.push(Change {
        from: start,
        to: start + before.len() as u32,
        insert: after.iter().map(|u| u.value).collect(),
    });
    Ok(())
}
