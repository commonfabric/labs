//! CRAB v1 session messages and the browser export payloads.

use std::collections::BTreeMap;

use commonfabric_core_exec::{
    Datum, Refusal, Value,
    client::{
        Allocation, BrowserPolicy, BrowserSession, BrowserSubscription, ConfirmedDelta,
        ConfirmedRow, Event, First, Frame, Gesture, MAX_IDENTIFIER_BYTES, Outcome, PlanBytes,
        RowEdit, Settlement,
    },
    subs::ViewWindow,
};
use commonfabric_core_ir::plan::*;
use commonfabric_core_store::{image, schema};

use crate::{
    Core, Error, Result, reply,
    wire::{self, Reader, Writer},
};

mod collaborative;
mod evidence;
pub mod outcome;
mod render;
pub(super) mod server;
#[cfg(feature = "tooling")]
pub mod source;
mod views;

const MAX_ITEMS: usize = 65_536;

fn count(write: &mut Writer, n: usize) -> Result<()> {
    if n > MAX_ITEMS {
        return Err(Error::Limit);
    }
    write.len(n)
}

impl Core {
    /// Applies a server message using the row-client CRAB envelope.
    pub fn deliver(&mut self, bytes: &[u8]) -> Vec<u8> {
        reply(self.deliver_message(bytes))
    }

    /// Resolves and runs one browser gesture.
    pub fn submit(&mut self, bytes: &[u8]) -> Vec<u8> {
        reply((|| {
            let mut read = Reader::new(bytes)?;
            if bytes[wire::HEADER.len()..].starts_with(&u64::MAX.to_le_bytes()) {
                read.u64()?;
                return collaborative::map(read);
            }
            let now_ms = time(&mut read)?;
            let gesture = Gesture {
                instance: render::read_instance(&mut read, 0)?,
                binding: read.u32()?,
                event_type: read_text(&mut read)?,
                handles: handles(&mut read)?,
                payload: named_values(&mut read)?,
            };
            read.finish()?;
            self.browser
                .submit_with(gesture, now_ms, |result| {
                    encode_reply(|| {
                        let mut output = Writer::success();
                        render::commands(&mut output, &result.render, &result.children)?;
                        output.byte(u8::from(result.event.is_some()))?;
                        if let Some(event) = result.event {
                            output.u32(event.subscription)?;
                            blob_out(&mut output, &event_message(&event)?)?;
                        }
                        Ok(output)
                    })
                })
                .or_else(|error| match error {
                    Refusal::Refused | Refusal::Missing => {
                        let mut output = Writer::success();
                        let mut batch = commonfabric_core_exec::render::RenderBatch::default();
                        batch
                            .changes
                            .push(commonfabric_core_exec::render::Change::Refused { event: None });
                        render::plain(&mut output, &batch)?;
                        output.byte(0)?;
                        Ok(output)
                    }
                    other => Err(refusal(other)),
                })
        })())
    }

    /// Flushes the browser's staged changes for the next frame.
    pub fn tick(&mut self, bytes: &[u8]) -> Vec<u8> {
        reply((|| {
            let mut read = Reader::new(bytes)?;
            let now_ms = time(&mut read)?;
            read.finish()?;
            let deadline = self.browser.next_deadline(now_ms);
            self.browser
                .tick_with(now_ms, |mut batch| {
                    if !self.retired.is_empty() {
                        batch
                            .roots
                            .changes
                            .splice(0..0, self.retired.iter().cloned());
                    }
                    encode_reply(|| {
                        let mut output = Writer::success();
                        render::batch(&mut output, &batch)?;
                        if let Some(deadline) = deadline {
                            output.u64(deadline as u64)?;
                        }
                        Ok(output)
                    })
                })
                .inspect(|_| self.retired.clear())
                .map_err(refusal)
        })())
    }

    /// Ends a subscription or the authenticated browser session.
    pub fn unsubscribe(&mut self, bytes: &[u8]) -> Vec<u8> {
        reply((|| {
            let mut read = Reader::new(bytes)?;
            let batch = match read.byte()? {
                0 => {
                    let sub = read.u32()?;
                    read.finish()?;
                    self.browser.unsubscribe(sub)
                }
                1 => {
                    let session = identifier(&mut read)?;
                    read.finish()?;
                    self.browser.unsubscribe_session(session).map_err(refusal)?
                }
                _ => return Err(Error::Encoding),
            };
            let mut output = Writer::success();
            render::plain(&mut output, &batch)?;
            Ok(output)
        })())
    }

    fn deliver_message(&mut self, bytes: &[u8]) -> Result<Writer> {
        let (fragment, mut read) = Reader::message(bytes)?;
        let tag = match fragment {
            4..=7 | 0x14 | 0x25 | 0x36 | 0x44 => fragment & 15,
            0..=3 | 8..=12 => return Err(Error::Encoding),
            // An opaque kind consumes neither a delivery ordinal nor an acknowledgment.
            _ => return Ok(Writer::success()),
        };
        let sequence = read.u64()?;
        if sequence == 0 {
            return Err(Error::Arguments);
        }
        match tag {
            4 => {
                let (id, request) = subscription_request(&mut read)?;
                let (space_position, user_position) = positions(&mut read)?;
                let plans = plans(blob(&mut read)?)?;
                let mut metadata = Reader::payload(blob(&mut read)?);
                let label_bytes = blob(&mut read)?;
                let raw = blob(&mut read)?;
                let mut baseline = Reader::payload(raw);
                let rows = if raw.is_empty() {
                    vec![]
                } else {
                    list(&mut baseline, row)?
                };
                let extension = baseline.rest();
                let projected = if extension.is_empty() {
                    Default::default()
                } else {
                    let mut tail = Reader::payload(extension);
                    let changes = views::read(&mut tail)?;
                    tail.finish()?;
                    changes
                };
                let support = payload_list(blob(&mut read)?, row)?;
                let changes = optional_blob(&mut read)?;
                read.finish_message()?;
                let session = BrowserSession {
                    id: identifier(&mut metadata)?.to_vec(),
                    principal: evidence::Binary::read(&mut metadata)?,
                };
                let space = identifier(&mut metadata)?.to_vec();
                let instance = identifier(&mut metadata)?.to_vec();
                let plan = PlanHash(metadata.fixed()?);
                let view = ViewId(metadata.u32()?);
                let params = list(&mut metadata, |read| literal(read, 0))?;
                let after = optional(&mut metadata, |read| read.fixed::<32>())?;
                let count = optional(&mut metadata, |read| read.u32())?;
                let mut policy = read_policy(&mut metadata)?;
                let extension = metadata.rest();
                if !extension.is_empty() {
                    let mut extra = Reader::payload(extension);
                    read_slots(&mut extra, &mut policy)?;
                    let remaining = extra.rest();
                    if !remaining.is_empty() {
                        let mut targets = Reader::payload(remaining);
                        read_targets(&mut targets, &mut policy)?;
                        targets.finish()?;
                    }
                }
                let after = after.as_ref().map(id_from_bytes);
                let first = First {
                    policy,
                    request_id: request,
                    sequence,
                    session,
                    subscription: BrowserSubscription {
                        id,
                        space,
                        instance,
                        plan,
                        view,
                        params,
                        window: ViewWindow { after, count },
                    },
                    space_position,
                    user_position,
                    rows,
                    plans,
                };
                let classes = labels(label_bytes)?;
                if let Some(changes) = changes {
                    let mut verified = Writer::payload();
                    render::batch(
                        &mut verified,
                        &first
                            .initial_render_with_views(&classes, &support, projected.clone())
                            .map_err(refusal)?,
                    )?;
                    if verified.finish() != changes {
                        return Err(Error::Encoding);
                    }
                }
                let adopt = sequence == 1 && changes.is_some();
                let time = first.policy.time;
                // A host-local history reset retires rows and predictions before
                // applying a baseline whose counters may have moved backward.
                if fragment == 0x44 {
                    self.retired.extend(self.browser.unsubscribe(id).changes);
                }
                self.browser
                    .first_with_views(first, support, classes, projected)
                    .map_err(refusal)?;
                if adopt {
                    self.browser
                        .tick_composed(time as f64 * 1000.)
                        .map_err(refusal)?;
                }
            }
            5 => {
                let plans = plans(blob(&mut read)?)?;
                let table = blob(&mut read)?;
                let mut identifiers = Reader::payload(table);
                let mut policies = if table.is_empty() {
                    PlanTable::new()
                } else {
                    let mut entries =
                        list(&mut identifiers, |r| Ok((r.u32()?, Some(read_policy(r)?))))?;
                    let extension = identifiers.rest();
                    if !extension.is_empty() {
                        let mut extra = Reader::payload(extension);
                        for (_, policy) in &mut entries {
                            read_slots(&mut extra, policy.as_mut().ok_or(Error::Encoding)?)?;
                        }
                        let remaining = extra.rest();
                        if !remaining.is_empty() {
                            let mut targets = Reader::payload(remaining);
                            for (_, policy) in &mut entries {
                                read_targets(
                                    &mut targets,
                                    policy.as_mut().ok_or(Error::Encoding)?,
                                )?;
                            }
                            targets.finish()?;
                        }
                    }
                    unique(entries)?
                };
                let label_bytes = blob(&mut read)?;
                let mut projected = Vec::new();
                let deltas = list(&mut read, |read| {
                    let subscription = read.u32()?;
                    let request = read.u32()?;
                    let (space_position, user_position) = positions(read)?;
                    let bytes = blob(read)?;
                    let mut window = None;
                    let edits = if bytes.is_empty() {
                        Vec::new()
                    } else {
                        let mut data = Reader::payload(bytes);
                        let mut edits = Vec::new();
                        for _ in 0..data.count(MAX_ITEMS, 1)? {
                            let read = &mut data;
                            edits.push(match read.byte()? {
                                3 => {
                                    projected.push((subscription, views::read(read)?));
                                    continue;
                                }
                                0 => RowEdit::Put(Box::new(row(read)?)),
                                2 => RowEdit::PutSupport(Box::new(row(read)?)),
                                1 => RowEdit::Remove {
                                    relation: RelationId(read.u32()?),
                                    id: read.fixed()?,
                                },
                                _ => return Err(Error::Encoding),
                            });
                        }
                        let extension = data.rest();
                        if !extension.is_empty() {
                            if request == 0 {
                                return Err(Error::Encoding);
                            }
                            let mut tail = Reader::payload(extension);
                            let after = if boolean(&mut tail)? {
                                Some(id_from_bytes(&tail.fixed()?))
                            } else {
                                None
                            };
                            window = Some(ViewWindow {
                                after,
                                count: Some(tail.u32()?),
                            });
                            tail.finish()?;
                        }
                        edits
                    };
                    Ok(ConfirmedDelta {
                        window,
                        policy: policies.get_mut(&subscription).and_then(Option::take),
                        request_id: (request != 0).then_some(request),
                        subscription,
                        space_position,
                        user_position,
                        edits,
                    })
                })?;
                // A recovery fragment carries the original frame's complete dictionaries.
                unique_keys(deltas.iter().map(|delta| delta.subscription))?;
                let projected = unique(projected)?;
                let settlements = list(&mut read, |read| {
                    let id = identifier(read)?.to_vec();
                    use outcome::{Disposition, Response};
                    let mut allocations = Vec::new();
                    let response =
                        Response::decode(Some(id.clone()), blob(read)?).ok_or(Error::Encoding)?;
                    let outcome = match response {
                        Response::Busy { .. } => Outcome::Busy,
                        Response::Rejected { .. } => Outcome::Refused,
                        Response::Settled(receipt) => match receipt.disposition {
                            Disposition::Committed { minted, .. } => {
                                allocations = minted
                                    .into_iter()
                                    .map(|row| Allocation {
                                        site: SiteId(row.site),
                                        ordinal: row.ordinal,
                                        confirmed: row.id,
                                    })
                                    .collect();
                                Outcome::Committed
                            }
                            Disposition::Refused { .. } => Outcome::Refused,
                            Disposition::Fault => Outcome::Fault,
                            Disposition::PlanChanged => Outcome::PlanChanged,
                            Disposition::Undisclosed => Outcome::Undisclosed,
                        },
                    };
                    Ok(Settlement {
                        id,
                        outcome,
                        allocations,
                    })
                })?;
                read.finish_message()?;
                self.browser
                    .frame_with_views(
                        Frame {
                            sequence,
                            plans,
                            deltas,
                            settlements,
                        },
                        labels(label_bytes)?,
                        projected,
                    )
                    .map_err(refusal)?;
            }
            6 => {
                let (sub, request) = subscription_request(&mut read)?;
                let reason = read.byte()?;
                // Not-found has distinct codes for directory and subscription requests.
                let busy = reason == 1;
                if busy {
                    read.u32()?;
                } else if reason != 0 && reason != 2 + u8::from(sub != 0) {
                    return Err(Error::Encoding);
                }
                read.finish_message()?;
                self.browser
                    .refusal(sequence, sub, request, busy, fragment >> 4 == 3)
                    .map_err(refusal)?;
            }
            7 => {
                let sub = read.u32()?;
                let mut hole = Reader::payload(blob(&mut read)?);
                let instance = render::read_instance(&mut hole, 0)?;
                let id = HoleId(hole.u32()?);
                hole.finish()?;
                let text = read_text(&mut read)?;
                read.finish_message()?;
                self.browser
                    .stream(sequence, sub, instance, id, text)
                    .map_err(refusal)?;
            }
            _ => return Err(Error::Encoding),
        }
        let mut output = Writer::success();
        output.u64(sequence)?;
        output.len(self.browser.held_plan_hashes().count())?;
        for hash in self.browser.held_plan_hashes() {
            output.bytes(&hash.0)?;
        }
        let cancellations = self.browser.cancellations().count();
        if cancellations != 0 {
            count(&mut output, cancellations)?;
            for id in self.browser.cancellations() {
                blob_out(&mut output, id)?;
            }
        }
        Ok(output)
    }
}

fn encode_reply(write: impl FnOnce() -> Result<Writer>) -> std::result::Result<Writer, Refusal> {
    write().map_err(|error| match error {
        Error::Limit => Refusal::Limit,
        _ => Refusal::InvalidInput,
    })
}

fn refusal(refusal: Refusal) -> Error {
    match refusal {
        Refusal::Refused => Error::Label,
        Refusal::Limit => Error::Limit,
        Refusal::InvalidInput => Error::Arguments,
        Refusal::Missing => Error::Handle,
    }
}

fn time(read: &mut Reader<'_>) -> Result<f64> {
    let time = f64::from_bits(read.u64()?);
    if !time.is_finite() || time.is_sign_negative() {
        return Err(Error::Arguments);
    }
    Ok(time)
}

fn boolean(read: &mut Reader<'_>) -> Result<bool> {
    match read.byte()? {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(Error::Encoding),
    }
}

fn optional<T>(
    read: &mut Reader<'_>,
    f: impl FnOnce(&mut Reader<'_>) -> Result<T>,
) -> Result<Option<T>> {
    boolean(read)?.then(|| f(read)).transpose()
}

#[cfg_attr(target_arch = "wasm32", inline(never))]
fn optional_blob<'a>(read: &mut Reader<'a>) -> Result<Option<&'a [u8]>> {
    boolean(read)?.then(|| blob(read)).transpose()
}

#[cfg_attr(target_arch = "wasm32", inline(never))]
fn subscription_request(read: &mut Reader) -> Result<(u32, u32)> {
    let subscription = read.u32()?;
    let request = read.u32()?;
    if request == 0 {
        return Err(Error::Arguments);
    }
    Ok((subscription, request))
}

#[cfg_attr(target_arch = "wasm32", inline(never))]
fn positions(read: &mut Reader<'_>) -> Result<(u64, Option<u64>)> {
    Ok((read.u64()?, optional(read, |read| read.u64())?))
}

#[cfg_attr(target_arch = "wasm32", inline(never))]
fn identifier<'a>(read: &mut Reader<'a>) -> Result<&'a [u8]> {
    let count = read.count(MAX_IDENTIFIER_BYTES, 1)?;
    if count == 0 {
        return Err(Error::Encoding);
    }
    read.take(count)
}

fn id_from_bytes(bytes: &[u8; 32]) -> commonfabric_core_ir::identity::Id {
    commonfabric_core_ir::identity::Id::from_bytes(*bytes)
}

fn list<T>(
    read: &mut Reader<'_>,
    entry: impl FnMut(&mut Reader<'_>) -> Result<T>,
) -> Result<Vec<T>> {
    entries(read, 1, entry)
}

/// Grows with successfully decoded entries, keeping the input bounds check
/// ahead of allocation even when the count covers variable-length values.
fn entries<T>(
    read: &mut Reader<'_>,
    min_bytes: usize,
    mut entry: impl FnMut(&mut Reader<'_>) -> Result<T>,
) -> Result<Vec<T>> {
    let count = read.count(MAX_ITEMS, min_bytes)?;
    let mut values = Vec::new();
    for _ in 0..count {
        values.push(entry(read)?);
    }
    Ok(values)
}

commonfabric_core_oplib::select_build! {
    browser {
        fn unique<K: Ord, V>(pairs: Vec<(K, V)>) -> Result<PlanTable<K, V>> {
            PlanMap::from_unique(pairs).ok_or(Error::Encoding)
        }
    }
    full {
        fn unique<K: Ord, V>(pairs: Vec<(K, V)>) -> Result<PlanTable<K, V>> {
            let count = pairs.len();
            let table: PlanTable<_, _> = pairs.into_iter().collect();
            if table.len() != count {
                return Err(Error::Encoding);
            }
            Ok(table)
        }
    }
}

/// Checks keys without changing the wire order of their associated values.
fn unique_keys<K: Ord>(keys: impl Iterator<Item = K>) -> Result<()> {
    let mut keys: Vec<_> = keys.collect();
    commonfabric_core_oplib::collections::sort_unique_by(&mut keys, Ord::cmp)
        .then_some(())
        .ok_or(Error::Encoding)
}

fn table<K: Ord, V>(
    read: &mut Reader<'_>,
    min_bytes: usize,
    entry: impl FnMut(&mut Reader<'_>) -> Result<(K, V)>,
) -> Result<PlanTable<K, V>> {
    unique(entries(read, min_bytes, entry)?)
}

#[cfg_attr(target_arch = "wasm32", inline(never))]
fn blob<'a>(read: &mut Reader<'a>) -> Result<&'a [u8]> {
    let count = read.u32()?;
    read.take(count as usize)
}

fn blob_out(write: &mut Writer, bytes: &[u8]) -> Result<()> {
    write.len(bytes.len())?;
    write.bytes(bytes)
}

#[cfg_attr(target_arch = "wasm32", inline(never))]
fn read_text(read: &mut Reader<'_>) -> Result<Text> {
    Ok(Text::from_utf16(&wire::text(read.text_bytes()?)))
}

fn plans(bytes: &[u8]) -> Result<Vec<PlanBytes>> {
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    let mut read = Reader::payload(bytes);
    let result = list(&mut read, |read| {
        Ok(PlanBytes {
            hash: PlanHash(read.fixed()?),
            bytes: blob(read)?.to_vec(),
        })
    })?;
    unique_keys(result.iter().map(|entry| entry.hash))?;
    read.finish()?;
    Ok(result)
}

use evidence::decode as decode_binary;

fn read_slots(extra: &mut Reader, policy: &mut BrowserPolicy) -> Result<()> {
    policy.children = table(extra, 36, |r| {
        let hash = PlanHash(r.fixed()?);
        let inputs = policy_inputs(r)?;
        Ok((hash, inputs))
    })?;
    policy.members = table(extra, 64, |r| {
        Ok((id_from_bytes(&r.fixed()?), PlanHash(r.fixed()?)))
    })?;
    Ok(())
}

fn read_targets(extra: &mut Reader, policy: &mut BrowserPolicy) -> Result<()> {
    policy.targets = table(extra, 64, |r| {
        Ok((PlanHash(r.fixed()?), id_from_bytes(&r.fixed()?)))
    })?;
    Ok(())
}

fn policy_inputs(read: &mut Reader) -> Result<PlanTable<InputId, FieldUse>> {
    table(read, 12, |r| {
        Ok((
            InputId(r.u32()?),
            FieldUse {
                relation: RelationId(r.u32()?),
                field: FieldId(r.u32()?),
            },
        ))
    })
}

fn read_policy(read: &mut Reader) -> Result<BrowserPolicy> {
    let position = commonfabric_core_kernel::MemoPosition {
        policy: read.u64()?,
        grants: read.u64()?,
    };
    let time = read.u64()?;
    let partition = read.u32()?;
    let access = decode_binary(read)?;
    let bindings = table(read, 8, |r| Ok((PolicyId(r.u32()?), r.u32()?)))?;
    let floors = table(read, 8, |r| Ok((PolicyId(r.u32()?), decode_binary(r)?)))?;
    let mounts = if read.remaining().starts_with(&u32::MAX.to_le_bytes()) {
        read.u32()?;
        Some(list(read, |r| {
            Ok(commonfabric_core_exec::client::views::Mount {
                parent: r.u32()?,
                template: TemplateId(r.u32()?),
                row: id_from_bytes(&r.fixed()?),
                slot: r.u32()?,
                instance: id_from_bytes(&r.fixed()?),
                plan: PlanHash(r.fixed()?),
                view: ViewId(r.u32()?),
                changes: views::read(r)?,
            })
        })?)
    } else {
        None
    };
    let inputs = policy_inputs(read)?;
    Ok(BrowserPolicy {
        mounts,
        inputs,
        position,
        time,
        partition,
        access,
        bindings,
        floors,
        ..Default::default()
    })
}

fn payload_list<T>(bytes: &[u8], entry: fn(&mut Reader) -> Result<T>) -> Result<Vec<T>> {
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    let mut read = Reader::payload(bytes);
    let result = list(&mut read, entry)?;
    read.finish()?;
    Ok(result)
}

fn labels(bytes: &[u8]) -> Result<Vec<(u32, commonfabric_core_kernel::Label)>> {
    payload_list(bytes, |read| Ok((read.u32()?, decode_binary(read)?)))
}

fn row(read: &mut Reader<'_>) -> Result<ConfirmedRow> {
    let relation = RelationId(read.u32()?);
    let id = read.fixed()?;
    let version = read.u64()?.try_into().map_err(|_| Error::Arguments)?;
    let existence = read.u32()?;
    let occurrence = optional(read, |read| read.u64())?.map(|value| value.to_be_bytes().to_vec());
    let expiry = optional(read, |r| Ok(i64::from_le_bytes(r.fixed()?)))?;
    let entries = list(read, |r| {
        Ok((r.u32()?, r.u32()?, optional(r, |r| stored(r, 0))?))
    })?;
    let field_labels = unique(entries.iter().map(|&(id, label, _)| (id, label)).collect())?;
    let fields = entries
        .into_iter()
        .filter_map(|(id, _, value)| Some((id, value?)))
        .collect();
    Ok(ConfirmedRow {
        relation,
        row: image::Row {
            id,
            version,
            occurrence,
            expiry,
            fields,
            field_labels,
            labels: image::RowLabels {
                existence,
                ..Default::default()
            },
            ..Default::default()
        },
    })
}

pub(crate) fn stored(read: &mut Reader<'_>, depth: usize) -> Result<schema::Value> {
    if depth >= 32 {
        return Err(Error::Limit);
    }
    use schema::Value as S;
    Ok(match read.byte()? {
        0 => S::Unit,
        1 => S::Bool(boolean(read)?),
        2 => S::Int(i64::from_le_bytes(read.fixed()?)),
        3 => S::Number(Number::new(f64::from_bits(read.u64()?)).bits()),
        4 => S::text(&read_text(read)?),
        5 => S::Bytes(blob(read)?.to_vec()),
        6 => S::Ref(read.fixed()?),
        7 => S::Enum(read.u32()?),
        8 => S::Decimal {
            coefficient: i64::from_le_bytes(read.fixed()?),
            scale: read.u32()?,
        },
        9 => {
            let mut fields = BTreeMap::new();
            for (key, value) in list(read, |read| Ok((read.u32()?, stored(read, depth + 1)?)))? {
                if fields.insert(key, value).is_some() {
                    return Err(Error::Encoding);
                }
            }
            S::Record(fields)
        }
        10 => S::Array(list(read, |read| {
            optional(read, |read| stored(read, depth + 1))
        })?),
        11 => S::Union(
            read.u32()?,
            optional(read, |read| stored(read, depth + 1))?.map(Box::new),
        ),
        12 => S::Vector(entries(read, 4, |read| read.u32())?),
        13 => S::Opaque(blob(read)?.to_vec()),
        _ => return Err(Error::Encoding),
    })
}

fn handles(read: &mut Reader<'_>) -> Result<PlanTable<Text, commonfabric_core_exec::Reference>> {
    use commonfabric_core_exec::{Reference, RowKey};
    let values = table(read, 1, |read| {
        let name = read_text(read)?;
        let tag = read.byte()?;
        let handle = match tag {
            10 | 21 => {
                if tag == 21 && read.byte()? != 10 {
                    return Err(Error::Encoding);
                }
                let row = RowKey {
                    relation: RelationId(read.u32()?),
                    id: id_from_bytes(&read.fixed()?),
                };
                if tag == 10 {
                    Reference::Row(row)
                } else {
                    Reference::Field {
                        row,
                        field: FieldId(read.u32()?),
                        writable: boolean(read)?,
                    }
                }
            }
            22 => Reference::Handle(id_from_bytes(&read.fixed()?)),
            _ => {
                literal_tag(read, 0, tag)?;
                return Ok((name, None));
            }
        };
        Ok((name, Some(handle)))
    })?;
    Ok(values
        .into_iter()
        .filter_map(|(key, handle)| Some((key, handle?)))
        .collect())
}

fn named_values(read: &mut Reader<'_>) -> Result<PlanTable<Text, Literal>> {
    table(read, 1, |r| Ok((read_text(r)?, literal(r, 0)?)))
}

fn literal(read: &mut Reader<'_>, depth: usize) -> Result<Literal> {
    let tag = read.byte()?;
    literal_tag(read, depth, tag)
}

fn literal_tag(read: &mut Reader<'_>, depth: usize, tag: u8) -> Result<Literal> {
    if depth >= 32 {
        return Err(Error::Limit);
    }
    Ok(match tag {
        0 => Literal::None,
        1 => Literal::Bool {
            value: boolean(read)?,
        },
        2 => Literal::Int {
            value: i64::from_le_bytes(read.fixed()?),
        },
        3 => Literal::Number {
            value: Number::new(f64::from_bits(read.u64()?)),
        },
        4 => Literal::String {
            value: read_text(read)?,
        },
        5 => Literal::Bytes {
            value: Bytes(blob(read)?.to_vec()),
        },
        8 => Literal::Array {
            elements: list(read, |read| literal(read, depth + 1))?,
        },
        _ => return Err(Error::Encoding),
    })
}

type Causes =
    PlanTable<commonfabric_core_ir::identity::Id, commonfabric_core_exec::client::AllocationCause>;

fn cause(
    write: &mut Writer,
    cause: &commonfabric_core_exec::client::AllocationCause,
) -> Result<()> {
    blob_out(write, &cause.event)?;
    write.bytes(&cause.site.0)?;
    write.u64(cause.ordinal)
}

fn row_target(
    write: &mut Writer,
    row: &commonfabric_core_exec::RowKey,
    causes: &Causes,
) -> Result<()> {
    if let Some(allocation) = causes.get(&row.id) {
        write.byte(20)?;
        write.u32(row.relation.0)?;
        cause(write, allocation)
    } else {
        write.byte(10)?;
        write.u32(row.relation.0)?;
        write.bytes(row.id.as_bytes())
    }
}

fn event_message(event: &Event) -> Result<Vec<u8>> {
    let mut output = Writer::message(3);
    blob_out(&mut output, &event.id)?;
    blob_out(&mut output, &event.space)?;
    blob_out(&mut output, &event.instance)?;
    output.u32(event.handler.0)?;
    output.u64(event.created_at.to_bits())?;
    output.byte(u8::from(event.owning_row.is_some()))?;
    if let Some(row) = event.owning_row {
        if let Some(allocation) = event.causes.get(&id_from_bytes(&row)) {
            let mut data = Writer::payload();
            cause(&mut data, allocation)?;
            blob_out(&mut output, &data.finish())?;
        } else {
            blob_out(&mut output, &row)?;
        }
    }
    let mut args = Writer::payload();
    use commonfabric_core_exec::client::Target;
    if let Some(target) = &event.target {
        match target {
            Target::Refresh => {}
            Target::Handler(id, captures) => {
                args.u32(u32::MAX)?;
                args.byte(0)?;
                args.u32(id.0)?;
                count(&mut args, captures.len())?;
                for capture in captures {
                    encode_value(&mut args, &capture.value, 0, &event.causes, true)?;
                }
            }
            Target::Verb(id) => {
                args.u32(u32::MAX)?;
                args.byte(1)?;
                args.bytes(id.as_bytes())?;
            }
            Target::Field(row, field) => {
                args.u32(u32::MAX)?;
                args.byte(2)?;
                row_target(&mut args, row, &event.causes)?;
                args.u32(field.0)?;
            }
        }
    }
    if !matches!(event.target, Some(Target::Refresh)) {
        output_record(&mut args, &event.arguments, &event.causes)?;
    }
    blob_out(&mut output, &args.finish())?;
    let mut session = Writer::payload();
    if !event.session_values.is_empty() {
        count(&mut session, event.session_values.len())?;
        for ((row, field), value) in &event.session_values {
            row_target(&mut session, row, &event.causes)?;
            session.u32(field.0)?;
            encode_value(&mut session, &value.value, 0, &event.causes, true)?;
        }
    }
    blob_out(&mut output, &session.finish())?;
    count(&mut output, event.dependencies.len())?;
    for dependency in &event.dependencies {
        blob_out(&mut output, dependency)?;
    }
    output.byte(0)?; // Evidence.
    // Tag 1 carries the executable the client used to bind this gesture.
    output.u32(1)?;
    output.byte(1)?;
    blob_out(&mut output, &event.plan.0)?;
    let mut bytes = output.finish();
    let body = wire::HEADER.len() + 1 + 4;
    let length = (bytes.len() - body) as u32;
    bytes[body - 4..body].copy_from_slice(&length.to_le_bytes());
    Ok(bytes)
}

fn output_record(
    write: &mut Writer,
    fields: &PlanTable<u32, Datum>,
    causes: &Causes,
) -> Result<()> {
    count(write, fields.len())?;
    for (field, value) in fields {
        write.u32(*field)?;
        encode_value(write, &value.value, 0, causes, true)?;
    }
    Ok(())
}

fn output_value(write: &mut Writer, value: &Value, depth: usize) -> Result<()> {
    encode_value(write, value, depth, &Causes::new(), false)
}
fn encode_value(
    write: &mut Writer,
    value: &Value,
    depth: usize,
    causes: &Causes,
    typed: bool,
) -> Result<()> {
    use Value::*;
    if depth >= 32 {
        return Err(Error::Limit);
    }
    let tag = match value {
        Undefined => 0,
        Bool(_) => 1,
        Int(_) => 2,
        Number(_) => 3,
        // Rendering uses scalar display values. Event fields must retain the
        // distinct types checked by the receiving plan, even inside records.
        Principal(_) if typed => 23,
        Opaque(_) if typed => 24,
        Set(_) if typed => 25,
        Text(_) | Principal(_) => 4,
        Bytes(_) | Opaque(_) => 5,
        Null => 6,
        Enum(_) => 7,
        Array(_) | Set(_) => 8,
        Record(_) => 9,
        Reference(commonfabric_core_exec::Reference::Row(row)) => {
            return row_target(write, row, causes);
        }
        Reference(commonfabric_core_exec::Reference::Field {
            row,
            field,
            writable,
        }) => {
            write.byte(21)?;
            row_target(write, row, causes)?;
            write.u32(field.0)?;
            return write.byte(u8::from(*writable));
        }
        Reference(commonfabric_core_exec::Reference::Handle(id)) => {
            write.byte(22)?;
            return write.bytes(id.as_bytes());
        }
        Some(datum) => {
            if typed {
                write.byte(26)?;
            }
            return encode_value(write, &datum.value, depth + 1, causes, typed);
        }
        Object(_) => 11,
        Union { .. } => 12,
        Decimal { .. } => 13,
        Time(_) => 14,
        Date(_) => 15,
        Map(_) => 16,
        Vector { .. } => 17,
        Reason(_) => 18,
        Trusted(_, _) => 19,
        Reference(_) => return Err(Error::Arguments),
    };
    write.byte(tag)?;
    match value {
        Bool(value) => write.byte(u8::from(*value)),
        Int(value) => write.bytes(&value.to_le_bytes()),
        Number(value) => write.u64(value.bits()),
        Text(value) | Principal(value) => write.text(&value.to_utf16()),
        Bytes(value) | Opaque(value) => blob_out(write, &value.0),
        Enum(value) => write.u32(*value),
        Array(values) | Set(values) => {
            count(write, values.len())?;
            for value in values {
                encode_value(write, &value.value, depth + 1, causes, typed)?;
            }
            Ok(())
        }
        Record(fields) => {
            count(write, fields.len())?;
            for (field, value) in fields {
                write.u32(*field)?;
                encode_value(write, &value.value, depth + 1, causes, typed)?;
            }
            Ok(())
        }
        Object(fields) => {
            count(write, fields.len())?;
            for (name, value) in fields {
                write.text(&name.to_utf16())?;
                encode_value(write, &value.value, depth + 1, causes, typed)?;
            }
            Ok(())
        }
        Union { tag, payload } => {
            write.u32(*tag)?;
            encode_value(write, &payload.value, depth + 1, causes, typed)
        }
        Decimal { coefficient, scale } => {
            write.bytes(&coefficient.to_le_bytes())?;
            write.u32(*scale)
        }
        Time(value) | Date(value) => write.bytes(&value.to_le_bytes()),
        Map(entries) => {
            count(write, entries.len())?;
            for (key, value) in entries {
                encode_value(write, &key.value, depth + 1, causes, typed)?;
                encode_value(write, &value.value, depth + 1, causes, typed)?;
            }
            Ok(())
        }
        Vector { origin, components } => {
            match origin {
                VectorOrigin::Numbers => write.byte(0)?,
                VectorOrigin::Model { digest } => {
                    write.byte(1)?;
                    write.bytes(digest)?;
                }
            }
            count(write, components.len())?;
            for component in components {
                write.u32(component.bits())?;
            }
            Ok(())
        }
        Trusted(policy, text) => {
            write.u32(policy.0)?;
            write.text(&text.to_utf16())
        }
        Reason(reason) => write.byte(match reason {
            UnavailableReason::Pending => 0,
            UnavailableReason::Syncing => 1,
            UnavailableReason::Refused => 2,
            UnavailableReason::Error => 3,
            UnavailableReason::Obsolete => 4,
        }),
        _ => Ok(()),
    }
}

/// Reads a subscription parameter vector using the same literals as a first image.
pub fn view_parameters(bytes: &[u8]) -> Option<Vec<Literal>> {
    if bytes.is_empty() {
        return Some(vec![]);
    }
    let mut input = Reader::payload(bytes);
    let params = list(&mut input, |r| literal(r, 0)).ok()?;
    input.finish().ok()?;
    Some(params)
}

/// Decodes a bounded event record. Authority and state are bound by the server.
pub fn event_arguments(
    bytes: &[u8],
    label: &commonfabric_core_kernel::TimedLabel,
) -> Option<Datum> {
    Core::resolved_arguments(bytes, label, &BTreeMap::new())
}

type Allocations = BTreeMap<(Vec<u8>, SiteId, u64), [u8; 32]>;
type SessionValues = BTreeMap<(commonfabric_core_exec::RowKey, FieldId), Datum>;

fn read_cause(read: &mut Reader) -> Result<commonfabric_core_exec::client::AllocationCause> {
    Ok(commonfabric_core_exec::client::AllocationCause {
        event: identifier(read)?.to_vec(),
        site: SiteId(read.fixed()?),
        ordinal: read.u64()?,
    })
}

struct Inputs<'a>(&'a Allocations);

impl Inputs<'_> {
    fn row(&self, read: &mut Reader, tag: u8) -> Result<commonfabric_core_exec::RowKey> {
        let relation = RelationId(read.u32()?);
        let id = match tag {
            10 => read.fixed()?,
            20 => {
                let cause = read_cause(read)?;
                *self
                    .0
                    .get(&(cause.event, cause.site, cause.ordinal))
                    .ok_or(Error::Arguments)?
            }
            _ => return Err(Error::Encoding),
        };
        Ok(commonfabric_core_exec::RowKey {
            relation,
            id: id_from_bytes(&id),
        })
    }

    fn input_value(
        &self,
        read: &mut Reader,
        depth: usize,
        tag: u8,
        label: &commonfabric_core_kernel::TimedLabel,
    ) -> Result<Value> {
        if depth >= 32 {
            return Err(Error::Limit);
        }
        let child = |read: &mut Reader| -> Result<Datum> {
            let tag = read.byte()?;
            Ok(Datum::new(
                self.input_value(read, depth + 1, tag, label)?,
                label.clone(),
            ))
        };
        Ok(match tag {
            6 => Value::Null,
            7 => Value::Enum(read.u32()?),
            8 => Value::Array(list(read, child)?),
            9 => self.fields_value(read, depth + 1, label)?,
            10 | 20 => {
                Value::Reference(commonfabric_core_exec::Reference::Row(self.row(read, tag)?))
            }
            21 => {
                let tag = read.byte()?;
                Value::Reference(commonfabric_core_exec::Reference::Field {
                    row: self.row(read, tag)?,
                    field: FieldId(read.u32()?),
                    writable: boolean(read)?,
                })
            }
            22 => Value::Reference(commonfabric_core_exec::Reference::Handle(id_from_bytes(
                &read.fixed()?,
            ))),
            23 => Value::Principal(read_text(read)?),
            24 => Value::Opaque(Bytes(blob(read)?.to_vec())),
            25 => Value::Set(list(read, child)?),
            26 => Value::Some(child(read)?),
            12 => Value::Union {
                tag: read.u32()?,
                payload: child(read)?,
            },
            13 => Value::Decimal {
                coefficient: i64::from_le_bytes(read.fixed()?),
                scale: read.u32()?,
            },
            14 => Value::Time(i64::from_le_bytes(read.fixed()?)),
            15 => Value::Date(i64::from_le_bytes(read.fixed()?)),
            16 => Value::Map(list(read, |read| Ok((child(read)?, child(read)?)))?),
            _ => (*commonfabric_core_exec::eval::constant_datum(
                &literal_tag(read, depth, tag)?,
                label,
            )
            .value)
                .clone(),
        })
    }
    fn fields_value(
        &self,
        read: &mut Reader,
        depth: usize,
        label: &commonfabric_core_kernel::TimedLabel,
    ) -> Result<Value> {
        if depth >= 32 {
            return Err(Error::Limit);
        }
        let fields = table(read, 5, |read| {
            let field = read.u32()?;
            let tag = read.byte()?;
            let value = self.input_value(read, depth, tag, label)?;
            Ok((field, Datum::new(value, label.clone())))
        })?;
        Ok(Value::Record(fields))
    }
}

impl Core {
    /// Encodes a resolved browser invocation in the session protocol.
    pub fn encode_event(event: &Event) -> Option<Vec<u8>> {
        event_message(event).ok()
    }

    /// Decodes a provisional owning row using the same cause as a row argument.
    pub fn allocation_cause(
        bytes: &[u8],
    ) -> Option<commonfabric_core_exec::client::AllocationCause> {
        let mut read = Reader::payload(bytes);
        let cause = read_cause(&mut read).ok()?;
        read.finish().ok()?;
        Some(cause)
    }

    /// Resolves row references only through authenticated predecessor outcomes.
    pub fn resolved_arguments(
        bytes: &[u8],
        label: &commonfabric_core_kernel::TimedLabel,
        allocations: &Allocations,
    ) -> Option<Datum> {
        let mut read = Reader::payload(bytes);
        let value = Inputs(allocations).fields_value(&mut read, 0, label).ok()?;
        read.finish().ok()?;
        Some(Datum::new(value, label.clone()))
    }

    /// Decodes exactly one value per session field with the host-supplied label.
    pub fn session_inputs(
        bytes: &[u8],
        label: &commonfabric_core_kernel::TimedLabel,
        allocations: &Allocations,
    ) -> Option<SessionValues> {
        let mut fields = BTreeMap::new();
        if bytes.is_empty() {
            return Some(fields);
        }
        let mut read = Reader::payload(bytes);
        let inputs = Inputs(allocations);
        for _ in 0..read.count(MAX_ITEMS, 42).ok()? {
            let tag = read.byte().ok()?;
            let row = inputs.row(&mut read, tag).ok()?;
            let field = FieldId(read.u32().ok()?);
            let tag = read.byte().ok()?;
            let value = inputs.input_value(&mut read, 0, tag, label).ok()?;
            if fields
                .insert((row, field), Datum::new(value, label.clone()))
                .is_some()
            {
                return None;
            }
        }
        read.finish().ok()?;
        Some(fields)
    }
}

/// Decodes the view edits in a row client's projected first window or delta.
/// The client projection excludes the browser's prediction rows.
#[cfg(all(feature = "tooling", not(target_arch = "wasm32")))]
pub fn decode_projection(
    bytes: &[u8],
    delta: bool,
) -> Option<commonfabric_core_exec::client::views::Changes> {
    if bytes.is_empty() {
        return Some(Default::default());
    }
    let mut input = Reader::payload(bytes);
    if input.u32().ok()? != u32::from(delta) || (delta && input.byte().ok()? != 3) {
        return None;
    }
    let changes = views::read(&mut input).ok()?;
    input.finish().ok()?;
    Some(changes)
}

/// Extracts typed identifiers from the child windows on the socket's
/// selected delivery, after backpressure and subscription cancellation.
#[cfg(feature = "tooling")]
pub fn released_mounts(bytes: &[u8], delta: bool) -> Option<Vec<[u8; 32]>> {
    use commonfabric_core_exec::client::views::Edit;
    let mut input = Reader::payload(bytes);
    let count = if delta {
        input.count(MAX_ITEMS, 4).ok()?
    } else {
        identifier(&mut input).ok()?;
        input.text_bytes().ok()?;
        identifier(&mut input).ok()?;
        identifier(&mut input).ok()?;
        input.take(36).ok()?;
        list(&mut input, |r| literal(r, 0)).ok()?;
        optional(&mut input, |r| r.fixed::<32>()).ok()?;
        optional(&mut input, |r| r.u32()).ok()?;
        1
    };
    let mut ids = vec![];
    for _ in 0..count {
        if delta {
            input.u32().ok()?;
        }
        for m in read_policy(&mut input).ok()?.mounts.unwrap_or_default() {
            ids.push(*m.instance.as_bytes());
            for edit in m.changes.values().flatten() {
                if let Edit::Update { id, fields, .. } = edit {
                    ids.push(*id.as_bytes());
                    for field in fields.values().flatten() {
                        ids.extend(field.references.keys().copied());
                        if let Some(schema::Value::Ref(target)) = field.value {
                            ids.push(target);
                        }
                    }
                }
            }
        }
    }
    Some(ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoded_tables_reject_separated_duplicate_keys_and_keep_key_order() {
        assert!(matches!(
            unique(vec![(3, 1), (1, 2), (3, 4)]),
            Err(Error::Encoding)
        ));
        let table = unique(vec![(3, 1), (1, 2)]).unwrap();
        assert!(table.into_iter().eq([(1, 2), (3, 1)]));
    }

    #[test]
    fn event_records_round_trip_nested_arrays_and_reject_trailing_data() {
        let label = commonfabric_core_kernel::LabelDictionary::new().public();
        let datum = |v| Datum::new(v, label.clone());
        let inner = PlanTable::from([
            (0, datum(Value::Date(12))),
            (1, datum(Value::Null)),
            (2, datum(Value::Time(1234))),
            (
                3,
                datum(Value::Some(datum(Value::Principal("actor".into())))),
            ),
            (
                4,
                datum(Value::Set(vec![datum(Value::Opaque(Bytes(vec![0, 1])))])),
            ),
        ]);
        let fields = PlanTable::from([(1, datum(Value::Array(vec![datum(Value::Record(inner))])))]);
        let mut write = Writer::payload();
        output_record(&mut write, &fields, &Causes::new()).unwrap();
        let mut data = write.finish();
        assert_eq!(
            event_arguments(&data, &label),
            Some(datum(Value::Record(fields)))
        );
        data.push(1);
        assert!(event_arguments(&data, &label).is_none());
    }

    #[test]
    fn emits_the_row_client_event_vector() {
        let bytes = event_message(&Event {
            subscription: 42,
            id: vec![0xaa],
            space: vec![0xbb],
            instance: vec![0xcc],
            plan: PlanHash([0x12; 32]),
            handler: HandlerId(9),
            target: None,
            causes: Default::default(),
            session_values: Default::default(),
            created_at: 123.5,
            owning_row: None,
            arguments: PlanTable::new(),
            dependencies: vec![vec![0xdd]],
        })
        .unwrap();
        let mut expected = vec![
            0x43, 0x52, 0x41, 0x42, 1, 3, 91, 0, 0, 0, 1, 0, 0, 0, 0xaa, 1, 0, 0, 0, 0xbb, 1, 0, 0,
            0, 0xcc, 9, 0, 0, 0, 0, 0, 0, 0, 0, 0xe0, 0x5e, 0x40, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0xdd, 0, 1, 0, 0, 0, 1, 32, 0, 0, 0,
        ];
        expected.extend([0x12; 32]);
        assert_eq!(bytes, expected);
    }

    #[test]
    fn outbound_provisional_owner_and_nested_reference_use_the_same_cause() {
        use commonfabric_core_exec::{Reference, RowKey, client::AllocationCause};
        let provisional = [0x55; 32];
        let id = id_from_bytes(&provisional);
        let site = SiteId([0x77; 32]);
        let cause = AllocationCause {
            event: vec![0x44],
            site,
            ordinal: 7,
        };
        let reference = Value::Reference(Reference::Row(RowKey {
            relation: RelationId(9),
            id,
        }));
        let label = commonfabric_core_kernel::LabelDictionary::new().public();
        let nested = Datum::new(
            Value::Array(vec![Datum::new(reference, label.clone())]),
            label,
        );
        let event = Event {
            subscription: 1,
            id: vec![0x33],
            space: vec![1],
            instance: vec![2],
            plan: PlanHash([0x12; 32]),
            handler: HandlerId(3),
            target: None,
            causes: [(id, cause)].into(),
            session_values: Default::default(),
            created_at: 1.,
            owning_row: Some(provisional),
            arguments: [(0, nested)].into(),
            dependencies: vec![vec![0x44]],
        };
        let bytes = event_message(&event).unwrap();
        assert_eq!(bytes, event_message(&event).unwrap());
        assert!(!bytes.windows(32).any(|bytes| bytes == provisional));
        let mut expected = vec![1, 0, 0, 0, 0x44];
        expected.extend(site.0);
        expected.extend(7u64.to_le_bytes());
        assert_eq!(
            bytes
                .windows(expected.len())
                .filter(|bytes| *bytes == expected)
                .count(),
            2
        );
    }

    #[test]
    fn t_conn_1_checks_the_envelope_before_advancing_delivery() {
        let mut core = Core::default();
        let mut unknown = *b"CRAB\x01\xfe\x03\0\0\0\x01\xff\x02";
        assert_eq!(core.deliver(&unknown), b"CRAB\x01\0");
        unknown[6..10].fill(255);
        assert_eq!(core.deliver(&unknown)[5], 1);

        // A valid refusal with an extension, delivered at ordinal one.
        let mut request = *b"CRAB\x01\x06\x1c\0\0\0\x01\0\0\0\0\0\0\0\x07\0\0\0\x01\0\0\0\0\x01\0\0\0\x99\x02\0\0\0ab";
        for offset in [6, 27, 32] {
            let mut bad = request;
            bad[offset..offset + 4].fill(255);
            assert_eq!(core.deliver(&bad)[5], 1);
        }
        request[32] = 3;
        assert_eq!(core.deliver(&request)[5], 1);
        request[32] = 2;
        assert_eq!(
            core.deliver(&request),
            b"CRAB\x01\0\x01\0\0\0\0\0\0\0\0\0\0\0"
        );
    }

    #[test]
    fn accepts_a_row_client_refusal_and_releases_once() {
        let mut core = Core::default();
        let request = [
            0x43, 0x52, 0x41, 0x42, 1, 6, 21, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 7, 0, 0, 0, 1, 0, 0,
            0, 0, 0, 0, 0, 0,
        ];
        assert_eq!(
            core.deliver(&request),
            b"CRAB\x01\0\x01\0\0\0\0\0\0\0\0\0\0\0"
        );
        let tick = b"CRAB\x01\0\0\0\0\0\0\0\0";
        assert_eq!(core.tick(tick), b"CRAB\x01\0\0\0\0\0\x01\0\0\0\x08\0");
        assert_eq!(core.deliver(&request)[5], 1);
        assert_eq!(core.tick(tick), b"CRAB\x01\0\0\0\0\0\0\0\0\0");
    }
}
