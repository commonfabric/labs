//! Encodes authoritative first deliveries and release frames for the row host.

use std::collections::BTreeSet;

use commonfabric_core_exec::client::{
    BrowserPolicy, ConfirmedRow, First, Frame, MAX_IDENTIFIER_BYTES, Outcome, PlanBytes, RowEdit,
};
use commonfabric_core_ir::plan::Literal;
use commonfabric_core_kernel::{Label, LabelDictionary};
use commonfabric_core_store::schema::Value;

use super::{MAX_ITEMS, Writer, blob_out, output_value};
use crate::{Error, Result};
use commonfabric_core_exec::client::views::{Changes, Frames, diff};

fn count(write: &mut Writer, count: usize) -> Result<()> {
    if count > MAX_ITEMS {
        return Err(Error::Limit);
    }
    write.len(count)
}

pub(super) fn identifier(write: &mut Writer, value: &[u8]) -> Result<()> {
    if value.is_empty() || value.len() > MAX_IDENTIFIER_BYTES {
        return Err(Error::Arguments);
    }
    blob_out(write, value)
}

pub(super) fn positions(write: &mut Writer, space: u64, user: Option<u64>) -> Result<()> {
    write.u64(space)?;
    write.byte(u8::from(user.is_some()))?;
    if let Some(user) = user {
        write.u64(user)?;
    }
    Ok(())
}

use super::evidence::encode as binary;

fn slots(meta: &mut Writer, p: &BrowserPolicy) -> Result<()> {
    count(meta, p.children.len())?;
    for (hash, inputs) in &p.children {
        meta.bytes(&hash.0)?;
        count(meta, inputs.len())?;
        for (input, field) in inputs {
            meta.u32(input.0)?;
            meta.u32(field.relation.0)?;
            meta.u32(field.field.0)?;
        }
    }
    count(meta, p.members.len())?;
    for (id, hash) in &p.members {
        meta.bytes(id.as_bytes())?;
        meta.bytes(&hash.0)?;
    }
    Ok(())
}

fn targets(meta: &mut Writer, p: &BrowserPolicy) -> Result<()> {
    count(meta, p.targets.len())?;
    for (hash, id) in &p.targets {
        meta.bytes(&hash.0)?;
        meta.bytes(id.as_bytes())?;
    }
    Ok(())
}

fn policy(write: &mut Writer, p: &BrowserPolicy) -> Result<()> {
    write.u64(p.position.policy)?;
    write.u64(p.position.grants)?;
    write.u64(p.time)?;
    write.u32(p.partition)?;
    binary(write, &p.access)?;
    count(write, p.bindings.len())?;
    for (id, class) in &p.bindings {
        write.u32(id.0)?;
        write.u32(*class)?;
    }
    count(write, p.floors.len())?;
    for (id, floor) in &p.floors {
        write.u32(id.0)?;
        binary(write, floor)?;
    }
    // The reserved count cannot be a valid input table length. Keeping
    // this extension inside its policy lets frames concatenate subscriptions.
    if let Some(mounts) = &p.mounts {
        write.u32(u32::MAX)?;
        count(write, mounts.len())?;
        for m in mounts {
            write.u32(m.parent)?;
            write.u32(m.template.0)?;
            write.bytes(m.row.as_bytes())?;
            write.u32(m.slot)?;
            write.bytes(m.instance.as_bytes())?;
            write.bytes(&m.plan.0)?;
            write.u32(m.view.0)?;
            super::views::write(write, &m.changes)?;
        }
    }
    count(write, p.inputs.len())?;
    for (id, field) in &p.inputs {
        write.u32(id.0)?;
        write.u32(field.relation.0)?;
        write.u32(field.field.0)?;
    }
    Ok(())
}

fn tables(
    write: &mut Writer,
    plans: &[PlanBytes],
    identifiers: &[u8],
    labels: &[(u32, Label)],
) -> Result<()> {
    let mut plan_table = Writer::payload();
    count(&mut plan_table, plans.len())?;
    for plan in plans {
        plan_table.bytes(&plan.hash.0)?;
        blob_out(&mut plan_table, &plan.bytes)?;
    }
    blob_out(write, &plan_table.finish())?;
    blob_out(write, identifiers)?;
    let mut label_table = Writer::payload();
    count(&mut label_table, labels.len())?;
    for (id, label) in labels {
        label_table.u32(*id)?;
        binary(&mut label_table, label)?;
    }
    blob_out(write, &label_table.finish())
}

pub(crate) fn values(write: &mut Writer, value: &Value, depth: usize) -> Result<()> {
    if depth >= 32 {
        return Err(Error::Limit);
    }
    match value {
        Value::Unit => write.byte(0),
        Value::Bool(value) => write.bytes(&[1, u8::from(*value)]),
        Value::Int(value) => {
            write.byte(2)?;
            write.bytes(&value.to_le_bytes())
        }
        Value::Number(value) => {
            write.byte(3)?;
            write.u64(*value)
        }
        Value::Text(value) => {
            write.byte(4)?;
            let text = commonfabric_core_oplib::text::Text::from_index_key(value)
                .map_err(|_| Error::Encoding)?;
            write.text(&text.to_utf16())
        }
        Value::Bytes(bytes) | Value::Opaque(bytes) => {
            write.byte(if matches!(value, Value::Bytes(_)) {
                5
            } else {
                13
            })?;
            blob_out(write, bytes)
        }
        Value::Ref(value) => {
            write.byte(6)?;
            write.bytes(value)
        }
        Value::Enum(value) => {
            write.byte(7)?;
            write.u32(*value)
        }
        Value::Decimal { coefficient, scale } => {
            write.byte(8)?;
            write.bytes(&coefficient.to_le_bytes())?;
            write.u32(*scale)
        }
        Value::Record(fields) => {
            write.byte(9)?;
            count(write, fields.len())?;
            for (id, value) in fields {
                write.u32(*id)?;
                values(write, value, depth + 1)?;
            }
            Ok(())
        }
        Value::Array(items) => {
            write.byte(10)?;
            count(write, items.len())?;
            for item in items {
                optional_value(write, item.as_ref(), depth + 1)?;
            }
            Ok(())
        }
        Value::Union(tag, value) => {
            write.byte(11)?;
            write.u32(*tag)?;
            optional_value(write, value.as_deref(), depth + 1)
        }
        Value::Vector(components) => {
            write.byte(12)?;
            count(write, components.len())?;
            for bits in components {
                write.u32(*bits)?;
            }
            Ok(())
        }
    }
}

pub(super) fn optional_value(
    write: &mut Writer,
    value: Option<&Value>,
    depth: usize,
) -> Result<()> {
    write.byte(u8::from(value.is_some()))?;
    if let Some(value) = value {
        values(write, value, depth)?;
    }
    Ok(())
}

fn row(write: &mut Writer, row: &ConfirmedRow) -> Result<()> {
    let ConfirmedRow { relation, row } = row;
    write.u32(relation.0)?;
    write.bytes(&row.id)?;
    write.u64(u64::try_from(row.version).map_err(|_| Error::Arguments)?)?;
    write.u32(row.labels.existence)?;
    write.byte(u8::from(row.occurrence.is_some()))?;
    if let Some(bytes) = &row.occurrence {
        write.u64(u64::from_be_bytes(
            bytes.as_slice().try_into().map_err(|_| Error::Arguments)?,
        ))?;
    }
    write.byte(u8::from(row.expiry.is_some()))?;
    if let Some(end) = row.expiry {
        write.bytes(&end.to_le_bytes())?;
    }
    let keys: BTreeSet<_> = row
        .fields
        .keys()
        .chain(row.field_labels.keys())
        .copied()
        .collect();
    count(write, keys.len())?;
    for id in keys {
        write.u32(id)?;
        write.u32(
            row.field_labels
                .get(&id)
                .copied()
                .unwrap_or(row.labels.derived),
        )?;
        optional_value(write, row.fields.get(&id), 0)?;
    }
    Ok(())
}

fn rows(write: &mut Writer, entries: &[ConfirmedRow], views: &Changes) -> Result<()> {
    let mut table = Writer::payload();
    count(&mut table, entries.len())?;
    for entry in entries {
        row(&mut table, entry)?;
    }
    if !views.is_empty() {
        super::views::write(&mut table, views)?;
    }
    blob_out(write, &table.finish())
}

/// Encodes a first delivery in the row-client protocol.
pub fn encode_first(
    delivery: &commonfabric_core_exec::client::release::CheckedFirst,
) -> Option<Vec<u8>> {
    let (message, support, labels, changes) = delivery.parts();
    first(
        message,
        labels,
        support,
        changes,
        &diff(&Default::default(), delivery.views()),
    )
    .ok()
}

fn first(
    message: &First,
    labels: &[(u32, Label)],
    support: &[ConfirmedRow],
    changes: Option<&commonfabric_core_exec::client::BrowserBatch>,
    views: &Changes,
) -> Result<Vec<u8>> {
    let request = message.request_id;
    if message.sequence == 0 || request == 0 {
        return Err(Error::Arguments);
    }
    let subscription = &message.subscription;
    let mut meta = Writer::payload();
    identifier(&mut meta, &message.session.id)?;
    meta.text(&message.session.principal.encode_utf16().collect::<Vec<_>>())?;
    identifier(&mut meta, &subscription.space)?;
    identifier(&mut meta, &subscription.instance)?;
    meta.bytes(&subscription.plan.0)?;
    meta.u32(subscription.view.0)?;
    count(&mut meta, subscription.params.len())?;
    let dictionary = LabelDictionary::new();
    for value in &subscription.params {
        if !matches!(
            value,
            Literal::None
                | Literal::Unit
                | Literal::Int { .. }
                | Literal::Number { .. }
                | Literal::String { .. }
                | Literal::Bool { .. }
                | Literal::Bytes { .. }
        ) {
            return Err(Error::Arguments);
        }
        let value = commonfabric_core_exec::eval::constant_datum(value, &dictionary.public());
        output_value(&mut meta, &value.value, 0)?;
    }
    meta.byte(u8::from(subscription.window.after.is_some()))?;
    if let Some(after) = &subscription.window.after {
        meta.bytes(after.as_bytes())?;
    }
    meta.byte(u8::from(subscription.window.count.is_some()))?;
    if let Some(count) = subscription.window.count {
        meta.u32(count)?;
    }
    policy(&mut meta, &message.policy)?;
    let p = &message.policy;
    if !p.children.is_empty() || !p.members.is_empty() {
        slots(&mut meta, p)?;
        if !p.targets.is_empty() {
            targets(&mut meta, p)?;
        }
    }
    let mut write = Writer::message(4);
    write.u64(message.sequence)?;
    write.u32(subscription.id)?;
    write.u32(request)?;
    positions(&mut write, message.space_position, message.user_position)?;
    tables(&mut write, &message.plans, &meta.finish(), labels)?;
    rows(&mut write, &message.rows, views)?;
    rows(&mut write, support, &Default::default())?;
    write.byte(u8::from(changes.is_some()))?;
    if let Some(changes) = changes {
        let mut payload = Writer::payload();
        super::render::batch(&mut payload, changes)?;
        blob_out(&mut write, &payload.finish())?;
    }
    write.finish_message()
}

/// Encodes one sequenced release frame in the row-client protocol.
pub fn encode_frame(
    delivery: &commonfabric_core_exec::client::release::CheckedFrame,
) -> Option<Vec<u8>> {
    let (message, labels) = delivery.parts();
    frame(message, labels, delivery.views()).ok()
}

fn frame(message: &Frame, labels: &[(u32, Label)], views: &Frames) -> Result<Vec<u8>> {
    if message.sequence == 0 {
        return Err(Error::Arguments);
    }
    let mut write = Writer::message(5);
    write.u64(message.sequence)?;
    let mut table = Writer::payload();
    let policies = message
        .deltas
        .iter()
        .filter_map(|d| d.policy.as_ref().map(|p| (d.subscription, p)))
        .collect::<Vec<_>>();
    if !policies.is_empty() {
        count(&mut table, policies.len())?;
        for &(id, p) in &policies {
            table.u32(id)?;
            policy(&mut table, p)?;
        }
        if policies
            .iter()
            .any(|(_, p)| !p.children.is_empty() || !p.members.is_empty())
        {
            for &(_, p) in &policies {
                slots(&mut table, p)?;
            }
            if policies.iter().any(|(_, p)| !p.targets.is_empty()) {
                for (_, p) in policies {
                    targets(&mut table, p)?;
                }
            }
        }
    }
    tables(&mut write, &message.plans, &table.finish(), labels)?;
    count(&mut write, message.deltas.len())?;
    let mut subscriptions = BTreeSet::new();
    for delta in &message.deltas {
        if !subscriptions.insert(delta.subscription) {
            return Err(Error::Arguments);
        }
        write.u32(delta.subscription)?;
        write.u32(delta.request_id.unwrap_or(0))?;
        positions(&mut write, delta.space_position, delta.user_position)?;
        let mut edits = Writer::payload();
        let projection = views.get(&delta.subscription);
        if !delta.edits.is_empty() || delta.window.is_some() || projection.is_some() {
            count(
                &mut edits,
                delta.edits.len() + usize::from(projection.is_some()),
            )?;
        }
        if let Some(projected) = projection {
            edits.byte(3)?;
            super::views::write(&mut edits, projected)?;
        }
        for edit in &delta.edits {
            match edit {
                RowEdit::Put(value) | RowEdit::PutSupport(value) => {
                    edits.byte(if matches!(edit, RowEdit::PutSupport(_)) {
                        2
                    } else {
                        0
                    })?;
                    row(&mut edits, value)?;
                }
                RowEdit::Remove { relation, id } => {
                    edits.byte(1)?;
                    edits.u32(relation.0)?;
                    edits.bytes(id)?;
                }
            }
        }
        if let Some(window) = &delta.window {
            if delta.request_id.is_none() {
                return Err(Error::Arguments);
            }
            edits.byte(u8::from(window.after.is_some()))?;
            if let Some(after) = window.after {
                edits.bytes(after.as_bytes())?;
            }
            edits.u32(window.count.ok_or(Error::Arguments)?)?;
        }
        blob_out(&mut write, &edits.finish())?;
    }
    count(&mut write, message.settlements.len())?;
    let mut events = BTreeSet::new();
    for event in &message.settlements {
        if !events.insert(&event.id) {
            return Err(Error::Arguments);
        }
        identifier(&mut write, &event.id)?;
        use super::outcome::{
            self, Disposition, Minted, Positions, Reason, ReasonClass, Response, Shown,
        };
        let response = if event.outcome == Outcome::Busy {
            Response::Busy { retry_after_ms: 0 }
        } else {
            let disposition = match event.outcome {
                Outcome::Committed => Disposition::Committed {
                    positions: Positions::default(),
                    result: Shown::Value(Value::Unit),
                    minted: event
                        .allocations
                        .iter()
                        .map(|a| Minted {
                            site: a.site.0,
                            ordinal: a.ordinal,
                            id: a.confirmed,
                        })
                        .collect(),
                },
                Outcome::Refused => Disposition::Refused {
                    reason: Reason::new(ReasonClass::Policy),
                },
                Outcome::Fault => Disposition::Fault,
                Outcome::PlanChanged => Disposition::PlanChanged,
                Outcome::Undisclosed => Disposition::Undisclosed,
                Outcome::Busy => unreachable!(),
            };
            Response::Settled(outcome::Outcome {
                event: Some(event.id.clone()),
                request: None,
                generation: 0,
                disposition,
            })
        };
        blob_out(&mut write, &response.encode().ok_or(Error::Encoding)?)?;
    }
    write.finish_message()
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_exec::client::{ConfirmedDelta, Settlement};

    #[test]
    fn release_frames_use_the_row_client_envelope() {
        let mut core = crate::Core::default();
        let message = Frame {
            sequence: 1,
            plans: vec![],
            deltas: vec![ConfirmedDelta {
                window: None,
                policy: None,
                request_id: Some(2),
                subscription: 7,
                space_position: 2,
                user_position: Some(1),
                edits: vec![],
            }],
            settlements: vec![Settlement {
                id: vec![0xaa],
                outcome: Outcome::Committed,
                allocations: vec![],
            }],
        };
        let bytes = frame(&message, &[], &Default::default()).expect("valid frame");
        assert_eq!(
            bytes,
            [
                67, 82, 65, 66, 1, 5, 107, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0,
                0, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 7, 0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0,
                0, 0, 0, 0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 170, 29,
                0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0,
                0, 0, 0, 0, 0, 0, 0, 0
            ]
        );
        assert_eq!(core.deliver(&bytes)[5], 1);
    }
}
