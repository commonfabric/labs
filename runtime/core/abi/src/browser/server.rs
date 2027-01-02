//! Encodes authoritative first deliveries and release frames for the row host.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use commonfabric_core_exec::client::{
    BrowserPolicy, ConfirmedRow, First, Frame, Outcome, PlanBytes, RowEdit,
};
use commonfabric_core_ir::plan::Literal;
use commonfabric_core_kernel::Label;
use commonfabric_core_store::schema::Value;

use super::{MAX_ITEMS, Writer, blob_out};
use crate::{Error, Result};
use commonfabric_core_exec::client::{
    lookups::{Found, LookedUp, Lookup},
    release::Changed,
    views::{Changes, Frames, Links, diff},
};
use commonfabric_core_ir::identity::Id;

fn count(write: &mut Writer, count: usize) -> Result<()> {
    if count > MAX_ITEMS {
        return Err(Error::Limit);
    }
    write.len(count)
}

pub(super) use commonfabric_core_protocol::payload::server::*;

use super::evidence::encode as binary;

fn write_literal(out: &mut Writer, value: &Literal, depth: usize) -> Result<()> {
    if depth >= 32 {
        return Err(Error::Limit);
    }
    match value {
        Literal::None => out.byte(0),
        Literal::Bool { value } => out.bytes(&[1, u8::from(*value)]),
        Literal::Int { value } => {
            out.byte(2)?;
            out.bytes(&value.to_le_bytes())
        }
        Literal::Number { value } => {
            out.byte(3)?;
            out.u64(value.bits())
        }
        Literal::String { value } => {
            out.byte(4)?;
            out.text(&value.to_utf16())
        }
        Literal::Bytes { value } => {
            out.byte(5)?;
            blob_out(out, &value.0)
        }
        Literal::Null => out.byte(6),
        Literal::Unit => out.byte(super::UNIT_LITERAL),
        Literal::Array { elements } => {
            out.byte(8)?;
            count(out, elements.len())?;
            for child in elements {
                write_literal(out, child, depth + 1)?;
            }
            Ok(())
        }
        Literal::Record { fields } => {
            out.byte(9)?;
            count(out, fields.len())?;
            for field in fields {
                out.u32(field.field)?;
                write_literal(out, &field.value, depth + 1)?;
            }
            Ok(())
        }
        _ => Err(Error::Arguments),
    }
}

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

/// The view edits a browser session understands. Row projections always use
/// the base format so their public columns can be selected before delivery.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum ViewEncoding {
    #[default]
    Base,
    Compact,
}

/// Writes each address once for all links that lead to it. An address that ends
/// in its row leaves the row out, as [`super::read_links`] expects.
fn links(write: &mut Writer, links: &Links) -> Result<()> {
    let mut places = BTreeMap::<&str, Vec<&Id>>::new();
    for (id, to) in links {
        let row = id.to_string();
        let digits = row.strip_prefix(super::ROW_ADDRESS).unwrap_or(&row);
        let place = to.strip_suffix(digits);
        let place = place.filter(|place| place.ends_with(super::ROW_ADDRESS));
        let to = place.unwrap_or(to);
        places.entry(to).or_default().push(id);
    }
    count(write, places.len())?;
    for (to, rows) in places {
        blob_out(write, to.as_bytes())?;
        count(write, rows.len())?;
        for id in rows {
            write.bytes(id.as_bytes())?;
        }
    }
    Ok(())
}

/// Writes the looked-up values, those of an instance together. Each label is
/// written once, where a value first has it.
fn looked_up(
    write: &mut Writer,
    values: &LookedUp,
    expose: &dyn Fn(&Label) -> Label,
) -> Result<()> {
    let mut wishes = vec![];
    let mut instances = BTreeMap::<_, Vec<_>>::new();
    for (lookup, found) in values {
        match *lookup {
            Lookup::Wish(input) => wishes.push((input.0, found)),
            Lookup::Member(id, interface, field) => {
                let fields = instances.entry((id, interface)).or_default();
                fields.push((field.0, found));
            }
        }
    }
    let mut out = Writer::payload();
    let mut classes = BTreeMap::new();
    let mut fields = |out: &mut Writer, entries: &[(u32, &Option<Arc<Found>>)]| {
        count(out, entries.len())?;
        for &(id, found) in entries {
            out.u32(id)?;
            let Some(found) = found else {
                out.byte(0)?;
                continue;
            };
            if !found.value.references.is_empty() {
                return Err(Error::Arguments);
            }
            out.byte(if found.readable.is_some() { 2 } else { 1 })?;
            super::views::field_value(out, &found.value)?;
            count(out, found.labels().count())?;
            for label in found.labels() {
                super::views::class(out, &mut classes, expose(label))?;
            }
        }
        Ok(())
    };
    fields(&mut out, &wishes)?;
    count(&mut out, instances.len())?;
    for ((id, interface), entries) in &instances {
        out.bytes(id.as_bytes())?;
        out.u32(interface.0)?;
        fields(&mut out, entries)?;
    }
    blob_out(write, &out.finish())
}

/// The parts of a policy of which a frame has only the changes.
#[derive(Clone, Copy)]
struct Kept<'a> {
    links: &'a Links,
    looked_up: &'a LookedUp,
}

impl<'a> Kept<'a> {
    fn all(p: &'a BrowserPolicy) -> Self {
        Self {
            links: &p.links,
            looked_up: &p.looked_up,
        }
    }

    fn changed(changed: &'a Changed) -> Self {
        Self {
            links: &changed.links,
            looked_up: &changed.looked_up,
        }
    }
}

/// Writes a policy. `kept` has the parts of which the browser keeps what does not
/// change: all of them, or what changes in them.
fn policy(
    write: &mut Writer,
    p: &BrowserPolicy,
    kept: Kept,
    expose: &dyn Fn(&Label) -> Label,
    encoding: ViewEncoding,
) -> Result<()> {
    write.u64(p.position.policy)?;
    write.u64(p.position.grants)?;
    write.u64(p.time)?;
    write.u32(p.partition)?;
    binary(write, &super::evidence::Policy(p.access.clone()))?;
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
    if let Some(role) = p.viewer_role {
        write.u32(u32::MAX - 1)?;
        write.byte(role as u8)?;
    }
    if !p.space_members.is_empty() {
        write.u32(u32::MAX - 2)?;
        count(write, p.space_members.len())?;
        for entry in &p.space_members {
            write.bytes(entry.id.as_bytes())?;
            write.byte(entry.role as u8)?;
            use commonfabric_core_exec::runtime::MemberSubject;
            match &entry.subject {
                MemberSubject::Everyone => write.byte(0)?,
                MemberSubject::Principal(subject) => {
                    write.byte(1)?;
                    write.bytes(subject)?;
                }
                MemberSubject::Group(name) => {
                    write.byte(2)?;
                    write.text(&name.to_utf16())?;
                }
            }
        }
    }
    if !p.undrawn.is_empty() {
        write.u32(u32::MAX - 3)?;
        count(write, p.undrawn.len())?;
        for place in &p.undrawn {
            write.u32(place.parent)?;
            write.u32(place.template.0)?;
            write.bytes(place.row.as_bytes())?;
            write.u32(place.slot)?;
        }
    }
    if !p.removed.is_empty() {
        write.u32(u32::MAX - 4)?;
        count(write, p.removed.len())?;
        for row in &p.removed {
            write.bytes(row.as_bytes())?;
        }
    }
    if !p.computed.is_empty() {
        write.u32(u32::MAX - 5)?;
        count(write, p.computed.len())?;
        for view in &p.computed {
            write.u32(view.0)?;
        }
    }
    if !kept.links.is_empty() {
        write.u32(u32::MAX - 6)?;
        links(write, kept.links)?;
    }
    if !kept.looked_up.is_empty() {
        write.u32(u32::MAX - 7)?;
        looked_up(write, kept.looked_up, expose)?;
    }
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
            super::views::write_views(
                write,
                &m.changes,
                expose,
                encoding == ViewEncoding::Compact,
            )?;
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
    expose: &dyn Fn(&Label) -> Label,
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
        binary(&mut label_table, &expose(label))?;
    }
    blob_out(write, &label_table.finish())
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

fn rows(
    write: &mut Writer,
    entries: &[ConfirmedRow],
    views: &Changes,
    expose: &dyn Fn(&Label) -> Label,
    encoding: ViewEncoding,
) -> Result<()> {
    let mut table = Writer::payload();
    count(&mut table, entries.len())?;
    for entry in entries {
        row(&mut table, entry)?;
    }
    if !views.is_empty() {
        super::views::write_views(&mut table, views, expose, encoding == ViewEncoding::Compact)?;
    }
    blob_out(write, &table.finish())
}

/// Encodes a first delivery in the row-client protocol.
pub fn encode_first(
    delivery: &commonfabric_core_exec::client::release::CheckedFirst,
) -> Option<Vec<u8>> {
    encode_first_for(delivery, &Label::clone)
}

/// Applies the host's label metadata policy to a checked first delivery.
pub fn encode_first_for(
    delivery: &commonfabric_core_exec::client::release::CheckedFirst,
    expose: &dyn Fn(&Label) -> Label,
) -> Option<Vec<u8>> {
    ViewEncoding::Base.first(delivery, expose)
}

impl ViewEncoding {
    /// Encodes the checked first drawing and its projection for this session.
    pub fn first(
        self,
        delivery: &commonfabric_core_exec::client::release::CheckedFirst,
        expose: &dyn Fn(&Label) -> Label,
    ) -> Option<Vec<u8>> {
        let (message, support, labels, changes) = delivery.parts();
        first(
            message,
            labels,
            support,
            changes,
            &diff(&Default::default(), delivery.views()),
            expose,
            self,
        )
        .ok()
    }

    /// Encodes a checked frame, including the windows of mounted parts.
    pub fn frame(
        self,
        delivery: &commonfabric_core_exec::client::release::CheckedFrame,
        expose: &dyn Fn(&Label) -> Label,
    ) -> Option<Vec<u8>> {
        let (message, labels) = delivery.parts();
        let changed = delivery.changed();
        frame(message, labels, delivery.views(), changed, expose, self).ok()
    }
}

fn first(
    message: &First,
    labels: &[(u32, Label)],
    support: &[ConfirmedRow],
    changes: Option<&commonfabric_core_exec::client::BrowserBatch>,
    views: &Changes,
    expose: &dyn Fn(&Label) -> Label,
    encoding: ViewEncoding,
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
    for value in &subscription.params {
        write_literal(&mut meta, value, 0)?;
    }
    meta.byte(u8::from(subscription.window.after.is_some()))?;
    if let Some(after) = &subscription.window.after {
        meta.bytes(after.as_bytes())?;
    }
    meta.byte(u8::from(subscription.window.count.is_some()))?;
    if let Some(count) = subscription.window.count {
        meta.u32(count)?;
    }
    let p = &message.policy;
    policy(&mut meta, p, Kept::all(p), expose, encoding)?;
    if !p.children.is_empty() || !p.members.is_empty() || !p.targets.is_empty() {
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
    tables(&mut write, &message.plans, &meta.finish(), labels, expose)?;
    rows(&mut write, &message.rows, views, expose, encoding)?;
    rows(&mut write, support, &Default::default(), expose, encoding)?;
    write.byte(u8::from(changes.is_some()))?;
    if let Some(changes) = changes {
        let mut payload = Writer::payload();
        super::render::batch(&mut payload, changes)?;
        blob_out(&mut write, &payload.finish())?;
    }
    write.finish_message()
}

/// The packed changes of one event, including evidence kept only on the server.
pub fn session_result_bytes(
    result: &commonfabric_core_exec::client::SessionResult,
) -> Option<usize> {
    let mut edits = Writer::payload();
    super::views::write_session(&mut edits, result, &Label::clone).ok()?;
    if let Some(lists) = &result.changes.lists {
        super::views::withheld_labels(&mut edits, lists).ok()?;
    }
    for (_, label) in &result.changes.kept {
        binary(&mut edits, label).ok()?;
    }
    Some(edits.finish().len())
}

/// Encodes one sequenced release frame in the row-client protocol.
pub fn encode_frame(
    delivery: &commonfabric_core_exec::client::release::CheckedFrame,
) -> Option<Vec<u8>> {
    encode_frame_for(delivery, &Label::clone)
}

/// Applies the host's label metadata policy to a checked frame delivery.
pub fn encode_frame_for(
    delivery: &commonfabric_core_exec::client::release::CheckedFrame,
    expose: &dyn Fn(&Label) -> Label,
) -> Option<Vec<u8>> {
    ViewEncoding::Base.frame(delivery, expose)
}

fn extensions(table: &mut Writer, policies: &[(u32, &BrowserPolicy)]) -> Result<()> {
    if policies
        .iter()
        .any(|(_, p)| !p.children.is_empty() || !p.members.is_empty() || !p.targets.is_empty())
    {
        for &(_, p) in policies {
            slots(table, p)?;
        }
        if policies.iter().any(|(_, p)| !p.targets.is_empty()) {
            for &(_, p) in policies {
                targets(table, p)?;
            }
        }
    }
    Ok(())
}

/// Appends checked directory policies to a browser frame. Slot and target
/// tables follow all base policies and have one entry per subscription.
#[cfg(feature = "tooling")]
pub fn join_frame_policies(
    first: &[u8],
    second: &[u8],
) -> Option<(Vec<u8>, Vec<std::ops::Range<usize>>)> {
    join_frame_identifiers(&[first, second], &[])
}

/// Combines browser dictionaries and preserves each fixed-width row binding.
/// Returned byte ranges cover only the base policies, in browser delta order.
#[cfg(feature = "tooling")]
pub fn join_frame_identifiers(
    tables: &[&[u8]],
    bindings: &[u8],
) -> Option<(Vec<u8>, Vec<std::ops::Range<usize>>)> {
    ViewEncoding::Base.join_frame_identifiers(tables, bindings)
}

#[cfg(feature = "tooling")]
impl ViewEncoding {
    /// Keeps the session's encoding when a frame combines row and page updates.
    pub fn join_frame_identifiers(
        self,
        tables: &[&[u8]],
        bindings: &[u8],
    ) -> Option<(Vec<u8>, Vec<std::ops::Range<usize>>)> {
        let mut entries = Vec::new();
        for table in tables {
            entries.extend(super::policy_entries(table, None).ok()?);
        }
        let policies = entries
            .iter()
            .map(|(id, p)| Some((*id, p.as_ref()?)))
            .collect::<Option<Vec<_>>>()?;
        let mut table = Writer::payload();
        let mut start = 4;
        if !bindings.is_empty() {
            if !bindings.len().is_multiple_of(super::ROW_BINDING_BYTES) {
                return None;
            }
            table.bytes(&super::MIXED_FRAME).ok()?;
            count(&mut table, bindings.len() / super::ROW_BINDING_BYTES).ok()?;
            table.bytes(bindings).ok()?;
            start += 8 + bindings.len();
        }
        count(&mut table, policies.len()).ok()?;
        let mut ranges = Vec::with_capacity(policies.len());
        let mut seen = BTreeSet::new();
        for &(id, p) in &policies {
            if !seen.insert(id) {
                return None;
            }
            let mut entry = Writer::payload();
            entry.u32(id).ok()?;
            policy(&mut entry, p, Kept::all(p), &Label::clone, self).ok()?;
            let bytes = entry.finish();
            table.bytes(&bytes).ok()?;
            ranges.push(start..start + bytes.len());
            start += bytes.len();
        }
        extensions(&mut table, &policies).ok()?;
        Some((table.finish(), ranges))
    }
}

fn frame(
    message: &Frame,
    labels: &[(u32, Label)],
    views: &Frames,
    changed: &BTreeMap<u32, Changed>,
    expose: &dyn Fn(&Label) -> Label,
    encoding: ViewEncoding,
) -> Result<Vec<u8>> {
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
    let unchanged = Changed::default();
    if !policies.is_empty() {
        count(&mut table, policies.len())?;
        for &(id, p) in &policies {
            table.u32(id)?;
            let changes = changed.get(&id).unwrap_or(&unchanged);
            policy(&mut table, p, Kept::changed(changes), expose, encoding)?;
        }
        extensions(&mut table, &policies)?;
    }
    tables(&mut write, &message.plans, &table.finish(), labels, expose)?;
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
        let session = delta.session.iter().map(super::views::session_edits);
        let entries =
            delta.edits.len() + session.sum::<usize>() + usize::from(projection.is_some());
        if entries != 0 || delta.window.is_some() {
            count(&mut edits, entries)?;
        }
        if let Some(projected) = projection {
            edits.byte(3)?;
            super::views::write_views(
                &mut edits,
                projected,
                expose,
                encoding == ViewEncoding::Compact,
            )?;
        }
        for result in &delta.session {
            super::views::write_session(&mut edits, result, expose)?;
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
        use super::outcome::{self, Disposition, Minted, Positions, Response, Shown};
        let response = if event.outcome == Outcome::Busy {
            Response::Busy { retry_after_ms: 0 }
        } else if let Outcome::NotRun(reason) = &event.outcome {
            Response::Rejected {
                reason: reason.clone(),
            }
        } else {
            let disposition = match &event.outcome {
                Outcome::Committed => Disposition::Committed {
                    positions: Positions::default(),
                    result: Shown::Value(Value::Unit),
                    minted: event
                        .allocations
                        .iter()
                        .map(|a| Minted {
                            site: a.site.0,
                            ordinal: a.ordinal,
                            place: None,
                            id: a.confirmed,
                        })
                        .collect(),
                },
                Outcome::Refused(reason) => Disposition::Refused {
                    reason: reason.clone(),
                },
                Outcome::Fault => Disposition::Fault,
                Outcome::PlanChanged => Disposition::PlanChanged,
                Outcome::Undisclosed => Disposition::Undisclosed,
                Outcome::Busy | Outcome::NotRun(_) => unreachable!(),
            };
            Response::Settled(outcome::Outcome {
                not_kept: vec![],
                observation: None,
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
    fn targets_only_and_nested_parameters_round_trip() {
        use super::super::{Reader, blob, list, literal, read_policy, read_slots, read_targets};
        use commonfabric_core_exec::client::{BrowserSession, BrowserSubscription};
        use commonfabric_core_ir::plan::{PlanHash, ViewId};
        let hash = PlanHash([3; 32]);
        let mut policy = BrowserPolicy::default();
        policy
            .targets
            .insert(hash, super::super::id_from_bytes(&[9; 32]));
        let message = First {
            sequence: 1,
            request_id: 1,
            space_position: 1,
            user_position: None,
            rows: vec![],
            plans: vec![],
            policy: policy.clone(),
            session: BrowserSession {
                id: vec![1],
                principal: "p".into(),
            },
            subscription: BrowserSubscription {
                id: 1,
                space: vec![2],
                instance: vec![3],
                plan: hash,
                view: ViewId(1),
                window: Default::default(),
                params: vec![Literal::Array {
                    elements: vec![
                        Literal::Unit,
                        Literal::Null,
                        Literal::None,
                        Literal::Array { elements: vec![] },
                        Literal::Record {
                            fields: vec![commonfabric_core_ir::plan::LiteralField {
                                field: 17,
                                value: Literal::String {
                                    value: "one".into(),
                                },
                            }],
                        },
                    ],
                }],
            },
        };
        let first_bytes = first(
            &message,
            &[],
            &[],
            None,
            &Default::default(),
            &Clone::clone,
            ViewEncoding::Base,
        )
        .unwrap();
        let frame_bytes = frame(
            &Frame {
                sequence: 2,
                plans: vec![],
                settlements: vec![],
                deltas: vec![ConfirmedDelta {
                    session: vec![],
                    window: None,
                    policy: Some(policy.clone()),
                    request_id: None,
                    subscription: 1,
                    space_position: 2,
                    user_position: None,
                    edits: vec![],
                }],
            },
            &[],
            &Default::default(),
            &Default::default(),
            &Clone::clone,
            ViewEncoding::Base,
        )
        .unwrap();
        for bytes in [first_bytes, frame_bytes] {
            let (tag, mut r) = Reader::message(&bytes).unwrap();
            r.u64().unwrap();
            if tag == 4 {
                r.u32().unwrap();
                r.u32().unwrap();
                super::super::positions(&mut r).unwrap();
            }
            blob(&mut r).unwrap();
            let mut meta = Reader::payload(blob(&mut r).unwrap());
            if tag == 4 {
                blob(&mut meta).unwrap();
                meta.text_bytes().unwrap();
                blob(&mut meta).unwrap();
                blob(&mut meta).unwrap();
                meta.fixed::<32>().unwrap();
                meta.u32().unwrap();
                assert_eq!(
                    list(&mut meta, |r| literal(r, 0)).unwrap(),
                    message.subscription.params
                );
                assert_eq!(meta.fixed::<2>().unwrap(), [0; 2]);
            } else {
                assert_eq!(meta.u32().unwrap(), 1);
                assert_eq!(meta.u32().unwrap(), 1);
            }
            let mut decoded = read_policy(&mut meta, None, &mut |_| {}).unwrap();
            read_slots(&mut meta, &mut decoded).unwrap();
            read_targets(&mut meta, &mut decoded).unwrap();
            meta.finish().unwrap();
            assert_eq!(decoded.targets, policy.targets);
        }
    }

    #[cfg(feature = "tooling")]
    #[test]
    fn removed_rows_must_be_distinct_and_in_order() {
        use super::super::{Reader, id_from_bytes, read_policy};
        for ids in [[7, 7], [7, 6]] {
            let given = BrowserPolicy {
                removed: ids.map(|id| id_from_bytes(&[id; 32])).into(),
                ..Default::default()
            };
            let mut write = Writer::payload();
            let kept = Kept::all(&given);
            policy(&mut write, &given, kept, &Clone::clone, ViewEncoding::Base).unwrap();
            let bytes = write.finish();
            let mut read = Reader::payload(&bytes);
            assert!(matches!(
                read_policy(&mut read, None, &mut |_| {}),
                Err(Error::Encoding)
            ));
        }
    }

    #[cfg(feature = "tooling")]
    #[test]
    fn retained_windows_use_the_confirmed_subscription_and_preserve_changed_slots() {
        use super::super::{MOVED_WINDOW, Reader, id_from_bytes, mount_delivery, read_policy};
        use commonfabric_core_exec::client::views::{Mount, Undrawn};
        use commonfabric_core_ir::plan::{PlanHash, TemplateId, ViewId};
        let window = |slot| Mount {
            parent: 0,
            template: TemplateId(1),
            row: id_from_bytes(&[1; 32]),
            slot,
            instance: id_from_bytes(&[2; 32]),
            plan: PlanHash([3; 32]),
            view: ViewId(1),
            changes: Default::default(),
        };
        let prior = [window(1), window(2)];
        let expected = BrowserPolicy {
            space_members: vec![commonfabric_core_exec::runtime::SpaceMember {
                id: id_from_bytes(&[9; 32]),
                subject: commonfabric_core_exec::runtime::MemberSubject::Group("group".into()),
                role: commonfabric_core_store::schema::Role::Reader,
            }],
            mounts: Some(vec![window(3), window(1), window(2)]),
            undrawn: vec![Undrawn {
                parent: 1,
                template: TemplateId(4),
                row: id_from_bytes(&[5; 32]),
                slot: 6,
            }],
            removed: vec![id_from_bytes(&[6; 32]), id_from_bytes(&[7; 32])],
            computed: [ViewId(7), ViewId(8)].into(),
            links: [
                (1, "cf://host/space/cfrow1:".to_owned() + &"01".repeat(32)),
                (2, "cf://host/space/cfrow1:".to_owned() + &"02".repeat(32)),
                // Another row, and a link that no longer opens.
                (3, "cf://host/space/cfrow1:".to_owned() + &"02".repeat(32)),
                (4, String::new()),
            ]
            .into_iter()
            .map(|(n, to)| (id_from_bytes(&[n; 32]), to))
            .collect(),
            looked_up: looked_up_values(),
            viewer_role: Some(commonfabric_core_store::schema::Role::Reader),
            ..Default::default()
        };
        let mut write = Writer::payload();
        write.u32(1).unwrap();
        write.u32(5).unwrap();
        policy(
            &mut write,
            &expected,
            Kept::all(&expected),
            &Clone::clone,
            ViewEncoding::Base,
        )
        .unwrap();
        let table = write.finish();
        let ranges = mount_delivery(&table, true).unwrap().windows;
        assert_eq!(ranges.len(), 3);
        let decode = |index: u32, previous: Option<&[Mount]>| {
            let mut patch = table[8..ranges[1].start].to_vec();
            for n in [0, index] {
                patch.extend(u32::MAX.to_le_bytes());
                patch.extend(n.to_le_bytes());
            }
            patch.extend(&table[ranges[2].end..]);
            let mut read = Reader::payload(&patch);
            let result = read_policy(&mut read, previous, &mut |_| {})?;
            read.finish()?;
            Ok::<_, Error>(result)
        };
        let decoded = decode(1, Some(&prior)).unwrap();
        assert!(decoded == expected);
        let mounts = decoded.mounts.unwrap();
        for (retained, previous) in mounts[1..].iter().zip(&prior) {
            assert!(std::sync::Arc::ptr_eq(&retained.changes, &previous.changes));
        }
        assert!(!std::sync::Arc::ptr_eq(
            &mounts[0].changes,
            &prior[0].changes
        ));
        assert!(decode(1, None).is_err());
        assert!(decode(0, Some(&prior)).is_err());
        assert!(decode(2, Some(&prior)).is_err());

        // The insertion moves the retained parent to the second position.
        let mut nested = prior.clone();
        nested[1].parent = 1;
        let mut patch = table[8..ranges[1].start].to_vec();
        for n in [u32::MAX, 0, MOVED_WINDOW, 2, 1] {
            patch.extend(n.to_le_bytes());
        }
        patch.extend(&table[ranges[2].end..]);
        let mut read = Reader::payload(&patch);
        let moved = read_policy(&mut read, Some(&nested), &mut |_| {}).unwrap();
        read.finish().unwrap();
        let third = &moved.mounts.as_ref().unwrap()[2];
        assert_eq!((third.parent, third.slot), (2, 2));
        assert!(std::sync::Arc::ptr_eq(&third.changes, &prior[1].changes));
    }

    /// What two wishes and the fields of two instances gave. Some values are
    /// absent, and the browser no longer has two of them.
    #[cfg(feature = "tooling")]
    fn looked_up_values() -> LookedUp {
        use super::super::id_from_bytes;
        use commonfabric_core_exec::client::views::Field;
        use commonfabric_core_ir::plan::{ExportFieldId, InputId, InterfaceId};
        let label = |name: &str| Label {
            confidentiality: vec![vec![commonfabric_core_kernel::Atom::User(name.into())]],
            ..Default::default()
        };
        let found = |value: Option<&str>, labels: &[&str], readable: Option<&str>| {
            Some(Arc::new(Found {
                value: Field {
                    wrapped: value.is_some(),
                    reason: None,
                    value: value.map(|text| Value::text(&text.into())),
                    labels: labels.iter().map(|name| label(name)).collect(),
                    references: Default::default(),
                },
                readable: readable.map(label),
            }))
        };
        let member = |id, field| {
            Lookup::Member(
                id_from_bytes(&[id; 32]),
                InterfaceId(6),
                ExportFieldId(field),
            )
        };
        [
            (Lookup::Wish(InputId(1)), found(Some("Ada"), &["ada"], None)),
            (Lookup::Wish(InputId(2)), None),
            (member(1, 3), found(None, &["bea"], Some("ada"))),
            (member(1, 4), None),
            (member(2, 3), found(Some("Cy"), &["ada", "bea"], Some("cy"))),
        ]
        .into()
    }

    #[cfg(feature = "tooling")]
    #[test]
    fn malformed_looked_up_values_are_refused() {
        use super::super::{Reader, blob, read_looked_up};
        use commonfabric_core_exec::client::views::Field;
        use commonfabric_core_ir::plan::{InputId, UnavailableReason};
        let decode = |payload: &[u8]| {
            let mut write = Writer::payload();
            blob_out(&mut write, payload).unwrap();
            let bytes = write.finish();
            let mut read = Reader::payload(&bytes);
            read_looked_up(&mut read)
        };
        let encode = |values: &LookedUp| {
            let mut write = Writer::payload();
            looked_up(&mut write, values, &Clone::clone).unwrap();
            blob(&mut Reader::payload(&write.finish()))
                .unwrap()
                .to_vec()
        };
        let values = looked_up_values();
        let whole = encode(&values);
        assert!(decode(&whole).unwrap() == values);
        for length in 0..whole.len() {
            assert!(decode(&whole[..length]).is_err(), "{length}");
        }
        assert!(decode(&[&whole[..], &[0]].concat()).is_err());

        // Before the entry of a wish is the number of wishes, and after it that of
        // the instances.
        let wish = |found| encode(&[(Lookup::Wish(InputId(1)), found)].into());
        let count = encode(&LookedUp::new()).len() / 2;
        let form = count + 4;
        let with_form = |mut payload: Vec<u8>, byte| {
            payload[form] = byte;
            payload
        };
        let gone = wish(None);
        assert!(decode(&gone).is_ok());
        assert!(decode(&with_form(gone.clone(), 3)).is_err());
        // The label of the fact that the person may read the value is missing.
        let unlabeled = Found {
            value: Field {
                wrapped: false,
                reason: None,
                value: None,
                labels: vec![],
                references: Default::default(),
            },
            readable: None,
        };
        let unlabeled = wish(Some(Arc::new(unlabeled)));
        assert!(decode(&unlabeled).is_ok());
        assert!(decode(&with_form(unlabeled, 2)).is_err());
        // A reason has one label, and the fact that the person may read the value
        // has its own.
        for labels in [0, 1, 2] {
            let refused = |readable: bool| Found {
                value: Field {
                    wrapped: false,
                    reason: Some(UnavailableReason::Refused),
                    value: None,
                    labels: vec![Label::default(); labels],
                    references: Default::default(),
                },
                readable: readable.then(Label::default),
            };
            for readable in [false, true] {
                let decoded = decode(&wish(Some(Arc::new(refused(readable)))));
                assert_eq!(decoded.is_ok(), labels == 1, "{labels} {readable}");
            }
        }
        // The same wish twice.
        let entry = &gone[count..gone.len() - count];
        let mut twice = gone[..count].to_vec();
        twice[0] = 2;
        twice.extend([entry, entry, &gone[gone.len() - count..]].concat());
        assert!(decode(&twice).is_err());
    }

    #[test]
    fn frame_targets_stay_with_their_subscription_in_wire_order() {
        use super::super::{Reader, blob, frame_policies, id_from_bytes};
        use commonfabric_core_ir::plan::PlanHash;

        let hash = PlanHash([5; 32]);
        let build = |subscriptions: &[u32]| {
            let mut message = Frame {
                sequence: 1,
                plans: vec![],
                deltas: vec![],
                settlements: vec![],
            };
            for &subscription in subscriptions {
                let mut policy = BrowserPolicy::default();
                if subscription != 2 {
                    policy
                        .targets
                        .insert(hash, id_from_bytes(&[subscription as u8; 32]));
                }
                message.deltas.push(ConfirmedDelta {
                    session: vec![],
                    subscription,
                    policy: Some(policy),
                    request_id: None,
                    space_position: 1,
                    user_position: None,
                    edits: vec![],
                    window: None,
                });
            }
            message
        };
        let encode = |message: &Frame| {
            let bytes = frame(
                message,
                &[],
                &Default::default(),
                &Default::default(),
                &Clone::clone,
                ViewEncoding::Base,
            )
            .unwrap();
            let (_, mut read) = Reader::message(&bytes).unwrap();
            read.u64().unwrap();
            blob(&mut read).unwrap();
            blob(&mut read).unwrap().to_vec()
        };
        let message = build(&[9, 2, 7]);
        let table = encode(&message);
        let policies = frame_policies(&table, None).unwrap();
        #[cfg(feature = "tooling")]
        {
            let first = encode(&build(&[9]));
            let second = encode(&build(&[2, 7]));
            let (joined, ranges) = join_frame_policies(&first, &second).unwrap();
            assert_eq!(joined, table);
            assert_eq!(ranges.len(), message.deltas.len());
            for (range, delta) in ranges.into_iter().zip(&message.deltas) {
                let mut entry = Reader::payload(&joined[range]);
                assert_eq!(entry.u32().unwrap(), delta.subscription);
                super::super::read_policy(&mut entry, None, &mut |_| {}).unwrap();
                entry.finish().unwrap();
            }
            let binding = [0; super::super::ROW_BINDING_BYTES];
            let (mixed, offsets) = ViewEncoding::Compact
                .join_frame_identifiers(&[&first, &second], &binding)
                .unwrap();
            let prefix = 8 + binding.len();
            assert_eq!(&mixed[8..prefix], &binding);
            assert_eq!(&mixed[prefix..], &joined);
            assert_eq!(offsets[0].start, prefix + 4);
            assert!(join_frame_identifiers(&[&first], &binding[1..]).is_none());
            assert!(join_frame_policies(&first, &first).is_none());
        }
        for delta in message.deltas {
            let decoded = policies.get(&delta.subscription).unwrap().as_ref().unwrap();
            assert_eq!(decoded.targets, delta.policy.unwrap().targets);
        }
        assert!(frame_policies(&table[..table.len() - 1], None).is_err());
    }

    #[test]
    fn a_frame_carries_what_an_event_left_in_its_tab_among_the_edits() {
        use commonfabric_core_exec::client::{SessionResult, TabChanges};
        use commonfabric_core_ir::plan::{PlanHash, RelationId};
        let result = SessionResult {
            event: vec![7; 24],
            called: Some([6; 32]),
            plan: PlanHash([5; 32]),
            changes: TabChanges {
                fields: Some(vec![]),
                lists: Some(vec![(RelationId(4), Default::default())]),
                ..Default::default()
            },
        };
        let message = Frame {
            sequence: 1,
            plans: vec![],
            settlements: vec![],
            deltas: vec![ConfirmedDelta {
                session: vec![result.clone()],
                subscription: 9,
                policy: None,
                request_id: None,
                space_position: 1,
                user_position: None,
                edits: vec![],
                window: None,
            }],
        };
        let bytes = frame(
            &message,
            &[],
            &Default::default(),
            &Default::default(),
            &Clone::clone,
            ViewEncoding::Base,
        )
        .unwrap();
        let mut edits = Writer::payload();
        edits.u32(2).unwrap();
        super::super::views::write_session(&mut edits, &result, &Clone::clone).unwrap();
        let edits = edits.finish();
        assert!(bytes.windows(edits.len()).any(|part| part == edits));

        // The browser joins the two edits before looking up the subscription.
        // A new core lacks that subscription. A duplicate result fails earlier.
        let mut core = crate::Core::default();
        assert!(matches!(core.deliver_message(&bytes), Err(Error::Handle)));
        let mut duplicate = message;
        duplicate.deltas[0].session.push(result);
        let bytes = frame(
            &duplicate,
            &[],
            &Default::default(),
            &Default::default(),
            &Clone::clone,
            ViewEncoding::Base,
        )
        .unwrap();
        assert!(matches!(
            core.deliver_message(&bytes),
            Err(Error::Arguments)
        ));
    }

    #[test]
    fn stored_and_literal_numbers_require_canonical_nan() {
        use super::super::{Reader, literal, stored};
        for bits in [0x7ff8_0000_0000_0001u64, 0xfff8_0000_0000_0000] {
            let mut bytes = vec![3];
            bytes.extend(bits.to_le_bytes());
            assert!(literal(&mut Reader::payload(&bytes), 0).is_err());
            assert!(stored(&mut Reader::payload(&bytes), 0).is_err());
        }
    }

    #[cfg(all(feature = "tooling", not(target_arch = "wasm32")))]
    #[test]
    fn the_native_decoder_reads_the_first_window_and_its_delta_in_both_encodings() {
        use super::super::{Reader, blob, frame_policies, id_from_bytes};
        use commonfabric_core_exec::client::views::{Edit, Field};
        use commonfabric_core_ir::plan::ViewId;
        use commonfabric_core_protocol::{payload::decode_projection_as, protocol::ServerMessage};

        let id = id_from_bytes(&[7; 32]);
        let removed = id_from_bytes(&[8; 32]);
        let changes = Changes::from([(
            (ViewId(1), 0),
            vec![
                Edit::Place { id, at: 0 },
                Edit::Update {
                    id,
                    support: None,
                    label: Some(Label::default()),
                    fields: Default::default(),
                },
            ],
        )]);
        let message = Frame {
            sequence: 1,
            plans: vec![],
            deltas: vec![ConfirmedDelta {
                session: vec![],
                window: None,
                policy: Some(BrowserPolicy {
                    removed: vec![removed],
                    ..Default::default()
                }),
                request_id: None,
                subscription: 7,
                space_position: 2,
                user_position: None,
                edits: vec![],
            }],
            settlements: vec![],
        };
        let windows = Frames::from([(7, changes.clone())]);
        let sizes = |encoding| {
            let mut table = Writer::payload();
            rows(&mut table, &[], &changes, &Label::clone, encoding).unwrap();
            let first = table.finish();
            let body = blob(&mut Reader::payload(&first)).unwrap();
            let bytes = frame(
                &message,
                &[],
                &windows,
                &Default::default(),
                &Label::clone,
                encoding,
            )
            .unwrap();
            let ServerMessage::Frame(decoded) = ServerMessage::decode(&bytes).unwrap() else {
                panic!("Expected a frame")
            };
            let policies = frame_policies(&decoded.dictionaries.identifiers, None).unwrap();
            let policy = policies.get(&7).unwrap().as_ref().unwrap();
            assert_eq!(policy.removed, [removed]);
            let delta = &decoded.deltas[0].delta;
            assert_eq!(decode_projection_as::<Field>(body, false).unwrap(), changes);
            assert_eq!(decode_projection_as::<Field>(delta, true).unwrap(), changes);
            [body.len(), delta.len()]
        };
        let base = sizes(ViewEncoding::Base);
        assert_eq!(sizes(ViewEncoding::Compact), base.map(|n| n - 32));
    }

    #[test]
    fn release_frames_use_the_row_client_envelope() {
        let mut core = crate::Core::default();
        let message = Frame {
            sequence: 1,
            plans: vec![],
            deltas: vec![ConfirmedDelta {
                session: vec![],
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
        let bytes = frame(
            &message,
            &[],
            &Default::default(),
            &Default::default(),
            &Label::clone,
            ViewEncoding::Base,
        )
        .expect("valid frame");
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

    #[test]
    fn an_answer_frame_requires_one_recovery_flag_per_outcome() {
        use super::super::outcome::Response;

        let answer = |tag, flags: &[u8]| {
            let mut write = Writer::message(tag);
            write.u64(1).unwrap();
            blob_out(&mut write, flags).unwrap();
            tables(&mut write, &[], &[], &[], &Label::clone).unwrap();
            count(&mut write, 0).unwrap();
            count(&mut write, 2).unwrap();
            let busy = Response::Busy { retry_after_ms: 0 }.encode().unwrap();
            for event in [1, 2] {
                identifier(&mut write, &[event]).unwrap();
                blob_out(&mut write, &busy).unwrap();
            }
            write.finish_message().unwrap()
        };
        for tag in [0x65, 0x75] {
            let mut core = crate::Core::default();
            for flags in [&[1][..], &[1, 0, 1], &[1, 2]] {
                assert_eq!(core.deliver(&answer(tag, flags))[5], 1);
            }
            // Invalid frames leave the ordinal for the mixed answer.
            assert_eq!(
                core.deliver(&answer(tag, &[1, 0])),
                b"CRAB\x01\0\x01\0\0\0\0\0\0\0\0\0\0\0"
            );
        }
    }

    #[test]
    fn t_conn_19_a_frame_with_an_unknown_kind_of_outcome_is_applied() {
        let settle = |outcome| {
            let message = Frame {
                sequence: 1,
                plans: vec![],
                deltas: vec![],
                settlements: vec![Settlement {
                    id: vec![0xaa],
                    outcome,
                    allocations: vec![],
                }],
            };
            frame(
                &message,
                &[],
                &Default::default(),
                &Default::default(),
                &Label::clone,
                ViewEncoding::Base,
            )
            .unwrap()
        };
        let deliver = |kind: u8| {
            use super::super::outcome::Response;
            let mut bytes = settle(Outcome::Busy);
            let known = Response::Busy { retry_after_ms: 0 }.encode().unwrap();
            let sized = [&(known.len() as u32).to_le_bytes(), &known[..]].concat();
            let at = bytes.windows(sized.len()).position(|part| part == sized);
            bytes[at.unwrap() + 4] = kind;
            crate::Core::default().deliver(&bytes)
        };
        let applied = crate::Core::default().deliver(&settle(Outcome::Undisclosed));
        for unknown in [7, 200, 255] {
            assert_eq!(deliver(unknown), applied);
        }
        // A kind that this build knows has to be whole.
        assert_ne!(deliver(0), applied);
    }
}
