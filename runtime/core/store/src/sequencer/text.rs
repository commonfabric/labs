//! STORE-79–80. Text lives in the ordinary row overlay. The append-only
//! operations and indexed positions below share its verdict and transaction.

use super::*;
use crate::{binding::Database, schema::Value};
use commonfabric_core_ir::{
    collaborative::{Change, Edit, Error as Invalid},
    plan::Text,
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
        Self::stage_edit(overlay, field, head, row, &units, edit, None)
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
        mut anchor: Anchor,
    ) -> Result<std::result::Result<Anchor, Invalid>> {
        let (_, edits) = match self.history(overlay, field, base)? {
            Ok(v) => v,
            Err(e) => return Ok(Err(e)),
        };
        for kept in edits {
            anchor.offset = match kept.position(anchor.offset, anchor.right) {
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
            for mut a in positions(db, *field, 0)? {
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
}

impl KeptEdit {
    pub fn position(&self, offset: u32, right: bool) -> std::result::Result<u32, Invalid> {
        if let Some(p) = &self.provisional {
            for r in &p.relocations {
                let start = r.old_child_start;
                let end = start + r.len;
                if (offset > start || (offset == start && right))
                    && (offset < end || (offset == end && !right))
                {
                    return Ok(r.new_child_start + (offset - start));
                }
            }
        }
        self.edit.position(offset, right)
    }

    /// A pending change wholly inside a moved child travels with the child.
    pub fn map(&self, edit: &Edit) -> std::result::Result<Edit, Invalid> {
        let Some(p) = &self.provisional else {
            return edit.map(&self.edit, false);
        };
        if p.relocations.is_empty() {
            return edit.map(&self.edit, false);
        }
        let mut mapped = Vec::new();
        for c in edit.changes() {
            if let Some(r) = p
                .relocations
                .iter()
                .find(|r| c.from >= r.old_child_start && c.to <= r.old_child_start + r.len)
            {
                mapped.push(Change {
                    from: r.new_child_start + (c.from - r.old_child_start),
                    to: r.new_child_start + (c.to - r.old_child_start),
                    insert: c.insert.clone(),
                });
            } else {
                let single = Edit::new(edit.input_len(), vec![c.clone()])?;
                mapped.extend_from_slice(single.map(&self.edit, false)?.changes());
            }
        }
        mapped.sort_by_key(|c| c.from);
        Edit::new(self.edit.output_len(), mapped)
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
        let (head, history) = match self.history(overlay, field, Some(base))? {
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
        if stored != field {
            return Err(Error::Format("Wrong replay field"));
        }
        let (head, history) = match self.history(overlay, field, Some(p.base_version))? {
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
        .take_while(|s| s.base_offset < site.base_offset)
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
            .any(|w| w[0].base_offset >= w[1].base_offset)
    {
        return Err(Invalid::Invalid);
    }
    let mut changes = Vec::new();
    let mut shift = 0u32;
    for span in &p.spans {
        let mut start = span.base_offset;
        let mut end = start;
        let mut members = Vec::new();
        let mut erased = BTreeSet::new();
        for kept in history {
            if let Some(prior) = &kept.provisional {
                if prior.span_token == p.span_token {
                    return Err(Invalid::Invalid);
                }
                for (other, &at) in prior.spans.iter().zip(&prior.mapped_offsets) {
                    if !(start..=end).contains(&at) {
                        continue;
                    }
                    let mut other = other.clone();
                    if let Some(a) = span.anchor
                        && a.span_token == prior.span_token
                    {
                        let (span_ordinal, sub_offset) =
                            resolve_tie(&prior.spans, &other, a).ok_or(Invalid::Invalid)?;
                        p.ties.push(Tie {
                            child: p.span_token,
                            anchor_burst_id: prior.burst_id.clone(),
                            span_ordinal,
                            sub_offset,
                        });
                    }
                    if let Some(a) = other.anchor
                        && a.span_token == p.span_token
                    {
                        if let Some((span_ordinal, sub_offset)) = resolve_tie(&p.spans, span, a) {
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
                // A committed deletion can remove an orphan before its parent
                // arrives. Filter by identity so equal text cannot be revived.
                if kept
                    .edit
                    .changes()
                    .iter()
                    .any(|c| c.from < end && c.to > start && c.from < c.to)
                {
                    let visible = visible_group(&members, &erased)?;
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
                    }
                }
                // Ordinary inserts have a unique local position in history.
                // They participate in ordering without a public token.
                for c in kept.edit.changes() {
                    if c.from == c.to && (start..=end).contains(&c.from) {
                        let mut local = [0; 16];
                        local[..8].copy_from_slice(&kept.version.to_be_bytes());
                        local[8..12].copy_from_slice(&c.from.to_be_bytes());
                        members.push((
                            local,
                            Span {
                                base_offset: c.from,
                                anchor: None,
                                slices: vec![spans::Slice::Surviving {
                                    coord_start: 0,
                                    text: c.insert.clone(),
                                }],
                            },
                        ));
                    }
                }
            }
            start = kept.edit.position(start, false)?;
            end = kept.edit.position(end, true)?;
        }
        if end as usize > units.len() {
            return Err(Invalid::Invalid);
        }
        p.mapped_offsets.push(end);
        let mut group: Vec<_> = members.iter().map(|(token, s)| (*token, s)).collect();
        let before = visible_group(&members, &erased)?;
        group.push((p.span_token, span));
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
