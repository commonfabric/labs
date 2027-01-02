//! CRAB v1 session messages and the browser export payloads.

use std::{collections::BTreeMap, sync::Arc};

use commonfabric_core_exec::{
    Datum, Refusal, Value,
    client::{
        Allocation, BrowserPolicy, BrowserSession, BrowserSubscription, ConfirmedDelta,
        ConfirmedRow, Event, First, Frame, Gesture, GestureMode, Outcome, PlanBytes, Provenance,
        RowEdit, SessionFields, Settlement, TabLists, TabValues, Unanswered,
        lookups::{Found, LookedUp, Lookup},
        tab_lists::TabRow,
        views::Links,
    },
    render::{Change, InstanceRef},
    subs::ViewWindow,
};
use commonfabric_core_ir::plan::*;
use commonfabric_core_protocol::{MAX_SESSION_VALUES, payload, place, statement};
use commonfabric_core_store::{
    image,
    schema::projection::{AllocationCause, Place},
};

use crate::{
    Core, Error, Result, reply,
    wire::{self, Reader, Writer},
};

mod collaborative;
mod evidence;
mod presence;
pub use commonfabric_core_protocol::payload::outcome;
mod render;
pub(super) mod server;
#[cfg(feature = "tooling")]
pub use commonfabric_core_protocol::payload::source;
pub(super) mod views;
use commonfabric_core_protocol::payload::*;

impl Core {
    /// Checks a guest delivery against two bounded CRAB labels and the
    /// destination's witness requirement.
    pub fn guest_can_write(&mut self, bytes: &[u8]) -> Vec<u8> {
        reply(guest_write(bytes))
    }

    /// Sends each press at once, as the page of an older build does.
    #[cfg(not(target_arch = "wasm32"))]
    #[doc(hidden)]
    pub fn never_waits(&mut self) {
        self.browser.never_waits = true;
    }

    /// Why this core did not compute the last press.
    #[cfg(not(target_arch = "wasm32"))]
    #[doc(hidden)]
    pub fn unpredicted(&self) -> Option<commonfabric_core_exec::client::Unpredicted> {
        self.browser.unpredicted
    }

    /// Applies a server message using the row-client CRAB envelope.
    pub fn deliver(&mut self, bytes: &[u8]) -> Vec<u8> {
        let result = self.deliver_message(bytes);
        self.page_reply(result)
    }

    /// Names the bound that refused a call of the page, as "fuel 1048576". A plan
    /// that this core does not admit has a code of its own, because the page can
    /// then load a newer build (CONN-21).
    fn page_reply(&mut self, result: Result<Writer>) -> Vec<u8> {
        let unreadable = self.browser.take_unreadable_plan();
        match (result, self.browser.take_limit()) {
            (Err(Error::Limit), Some((name, value))) => {
                Writer::error("limit_exceeded", &format!("{name} {value}"))
            }
            (Err(_), _) if unreadable => reply(Err(Error::Plan)),
            (result, _) => reply(result),
        }
    }

    /// Resolves and runs one browser gesture.
    pub fn submit(&mut self, bytes: &[u8]) -> Vec<u8> {
        let result = (|| {
            let mut read = Reader::new(bytes)?;
            if bytes[wire::HEADER.len()..].starts_with(&u64::MAX.to_le_bytes()) {
                read.u64()?;
                return collaborative::map(read);
            }
            if bytes[wire::HEADER.len()..].starts_with(&(u64::MAX - 2).to_le_bytes()) {
                read.u64()?;
                return self.locate(read);
            }
            // A reserved non-finite prefix distinguishes a reviewed preview
            // from a committing gesture, even for a zero host clock.
            let preview = bytes[wire::HEADER.len()..].starts_with(&(u64::MAX - 1).to_le_bytes());
            if preview {
                read.u64()?;
            }
            let now_ms = time(&mut read)?;
            let gesture = Gesture {
                instance: render::read_instance(&mut read, 0)?,
                binding: read.u32()?,
                event_type: read_text(&mut read)?,
                handles: handles(&mut read)?,
                payload: named_values(&mut read)?,
            };
            let behind = read.u32()?;
            let waited = read.u32()?;
            read.finish()?;
            let mode = if preview {
                GestureMode::Preview
            } else {
                GestureMode::Commit { behind, waited }
            };
            let mut output = self
                .browser
                .gesture_with(gesture, now_ms, mode, |result| {
                    encode_reply(|| {
                        let mut output = Writer::success();
                        render::commands(&mut output, &result.render, &result.children)?;
                        if let Some(event) = result.event {
                            output.byte(1)?;
                            output.u32(event.subscription)?;
                            blob_out(&mut output, &event_message(&event)?)?;
                            output.len(result.independent_of.len())?;
                            for id in &result.independent_of {
                                blob_out(&mut output, id)?;
                            }
                            output.byte(u8::from(!event.session_values.after.is_empty()))?;
                        } else if let Some(wait) = result.wait {
                            output.byte(2)?;
                            output.u32(wait.subscription)?;
                            output.u32(wait.number)?;
                            blob_out(&mut output, &wait.id)?;
                            output.byte(u8::from(wait.repeats))?;
                            count(&mut output, wait.earlier.len())?;
                            for id in &wait.earlier {
                                blob_out(&mut output, id)?;
                            }
                        } else {
                            output.byte(0)?;
                        }
                        Ok(output)
                    })
                })
                .or_else(|error| match error {
                    Refusal::Refused | Refusal::Missing => {
                        let mut output = Writer::success();
                        let mut batch = commonfabric_core_exec::render::RenderBatch::default();
                        batch.changes.push(Change::Refused {
                            event: None,
                            reason: outcome::Reason::new(if error == Refusal::Missing {
                                outcome::ReasonClass::NotFound
                            } else {
                                outcome::ReasonClass::Policy
                            }),
                        });
                        render::plain(&mut output, &batch)?;
                        output.byte(0)?;
                        Ok(output)
                    }
                    other => Err(refusal(other)),
                })?;
            if !preview {
                presence::append(self, &mut output, None);
            }
            Ok(output)
        })();
        self.page_reply(result)
    }

    /// Renders the first screen that the host has already drawn from `drawn`,
    /// the server's changes, so that the next frame has nothing to add. A
    /// server of another version can draw a screen in another way. The next
    /// frame then starts with an `Unmount`, which has the host remove what it
    /// drew, and contains this render.
    fn take_over(&mut self, drawn: &[u8], now_ms: f64) -> Result<()> {
        let mut differs = false;
        let taken = self.browser.tick_with(now_ms, |batch| {
            let mut rendered = Writer::payload();
            // The next frame encodes this render again and reports an error
            // that keeps it from being encoded.
            differs = render::batch(&mut rendered, &batch).is_err() || rendered.finish() != drawn;
            // A refused publication leaves the render for the next frame.
            if differs {
                Err(Refusal::Refused)
            } else {
                Ok(())
            }
        });
        if differs {
            self.retired.push(Change::Unmount {
                instance: InstanceRef::Explicit(0),
            });
            return Ok(());
        }
        taken.map_err(refusal)
    }

    /// Flushes the browser's staged changes for the next frame.
    pub fn tick(&mut self, bytes: &[u8]) -> Vec<u8> {
        let result = (|| {
            let mut read = Reader::new(bytes)?;
            let now_ms = time(&mut read)?;
            let behind = if read.remaining().is_empty() {
                0
            } else {
                read.u32()?
            };
            read.finish()?;
            self.browser.wait_for(behind);
            let deadline = self.browser.next_deadline(now_ms);
            let mut output = self
                .browser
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
                .map_err(refusal)?;
            presence::append(self, &mut output, Some(deadline.is_some()));
            Ok(output)
        })();
        self.page_reply(result)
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
        if fragment == 0x46 {
            return presence::receive(self, read).or_else(|_| Ok(Writer::success()));
        }
        if fragment == 0x48 {
            // An event names earlier ones only beside the values of instances.
            let (called, unanswered) = match read.byte()? {
                0 => (false, false),
                1 => (true, false),
                3 => (true, true),
                _ => return Err(Error::Encoding),
            };
            // No optional field follows.
            if read.u32()? != 0 {
                return Err(Error::Encoding);
            }
            read.finish()?;
            self.browser.send_called_values(called);
            self.browser.name_unanswered_events(unanswered);
            return Ok(Writer::success());
        }
        if fragment == 0x47 {
            // A number names one view, whose session goes on.
            let ended = read.remaining().is_empty();
            let resumed = if ended {
                self.browser.resume_session()
            } else {
                Vec::from_iter(self.browser.resume_view(read.u32()?))
            };
            read.finish()?;
            let mut edits = Vec::new();
            for (sub, values) in resumed {
                let values = resumed_values(values)?;
                let fields = self.browser.stated_fields(&values);
                let provenance = statement::Provenance {
                    fields,
                    ..Default::default()
                };
                let values = session_values(&values, &Default::default())?;
                edits.push((sub, values, provenance.encode()?));
            }
            if ended {
                self.browser.reconnect();
            }
            let mut output = Writer::success();
            if !edits.is_empty() {
                count(&mut output, edits.len())?;
                for (sub, values, provenance) in &edits {
                    output.u32(*sub)?;
                    blob_out(&mut output, values)?;
                    blob_out(&mut output, provenance)?;
                }
            }
            return Ok(output);
        }
        let tag = match fragment {
            4..=7 | 0x14 | 0x25 | 0x36 | 0x44 | 0x55 | 0x65 | 0x75 => fragment & 15,
            0..=3 | 8..=12 => return Err(Error::Encoding),
            // An opaque kind consumes neither a delivery ordinal nor an acknowledgment.
            _ => return Ok(Writer::success()),
        };
        let sequence = read.u64()?;
        if sequence == 0 {
            return Err(Error::Arguments);
        }
        let mut shown = None;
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
                let mut policy = read_policy(&mut metadata, None, &mut |_| {})?;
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
                // The host applies a change list only with the first delivery.
                let adopted = changes.filter(|_| sequence == 1);
                let time = first.policy.time;
                // A host-local history reset retires rows and predictions before
                // applying a baseline whose counters may have moved backward.
                if fragment == 0x44 {
                    self.retired.extend(self.browser.unsubscribe(id).changes);
                }
                self.browser
                    .first_with_views(first, support, classes, projected)
                    .map_err(refusal)?;
                shown = Some(id);
                if let Some(changes) = adopted {
                    self.take_over(changes, time as f64 * 1000.)?;
                }
            }
            5 => {
                let recovered = if matches!(fragment, 0x65 | 0x75) {
                    Some(list(&mut read, boolean)?)
                } else {
                    None
                };
                let plans = plans(blob(&mut read)?)?;
                let mut identifiers = Reader::payload(blob(&mut read)?);
                let bindings = if identifiers.remaining().starts_with(&MIXED_FRAME) {
                    identifiers.take(4)?;
                    table(&mut identifiers, ROW_BINDING_BYTES, |r| {
                        Ok((RowBinding::read(r)?.0, ()))
                    })?
                } else {
                    PlanTable::new()
                };
                let table = identifiers.rest();
                let label_bytes = blob(&mut read)?;
                let prior = reusable_subscription(fragment, table, read.remaining())
                    .and_then(|id| self.browser.confirmed_mounts(id));
                let mut policies = frame_policies(table, prior)?;
                if bindings.keys().any(|id| policies.contains_key(id)) {
                    return Err(Error::Encoding);
                }
                let mut projected = Vec::new();
                let mut deltas = list(&mut read, |read| {
                    let subscription = read.u32()?;
                    let request = read.u32()?;
                    let (space_position, user_position) = positions(read)?;
                    let bytes = blob(read)?;
                    let mut window = None;
                    let mut session = Vec::new();
                    // The host reads exported projections separately. Only
                    // browser subscriptions have a snapshot in this core.
                    let edits = if bytes.is_empty() || bindings.contains_key(&subscription) {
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
                                tag @ (4 | 5) => {
                                    session.push(views::read_session(tag, read)?);
                                    continue;
                                }
                                views::CALLED => {
                                    session.push(views::read_called(read)?);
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
                        session,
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
                deltas.retain(|delta| !bindings.contains_key(&delta.subscription));
                let projected = unique(projected)?;
                let settlements = list(&mut read, |read| {
                    let id = identifier(read)?.to_vec();
                    use outcome::{Disposition, Response};
                    let mut allocations = Vec::new();
                    let response =
                        Response::decode(Some(id.clone()), blob(read)?).ok_or(Error::Encoding)?;
                    let outcome = match response {
                        Response::Busy { .. } => Outcome::Busy,
                        Response::Rejected { reason } => Outcome::NotRun(reason),
                        // The event may have taken effect, so it refuses no other.
                        Response::Unknown => Outcome::Undisclosed,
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
                            Disposition::Refused { reason } => Outcome::Refused(reason),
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
                    .frame_from_host(
                        Frame {
                            sequence,
                            plans,
                            deltas,
                            settlements,
                        },
                        labels(label_bytes)?,
                        projected,
                        recovered.as_deref(),
                    )
                    .map_err(refusal)?;
            }
            6 => {
                let (sub, request) = subscription_request(&mut read)?;
                let reason = read.byte()?;
                // Not-found has distinct codes for directory and subscription requests.
                let busy = reason == 1;
                match reason {
                    1 => {
                        read.u32()?;
                    }
                    2 | 3 if reason != 2 + u8::from(sub != 0) => return Err(Error::Encoding),
                    // A bound and its value.
                    4 => {
                        read.take(9)?;
                    }
                    _ => {}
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
        output.len(self.browser.held_plan_hashes(shown).count())?;
        for hash in self.browser.held_plan_hashes(shown) {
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

#[cfg_attr(target_arch = "wasm32", inline(never))]
fn subscription_request(read: &mut Reader) -> Result<(u32, u32)> {
    let subscription = read.u32()?;
    let request = read.u32()?;
    if request == 0 {
        return Err(Error::Arguments);
    }
    Ok((subscription, request))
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

/// Stands in place of a window's parent and precedes an ordinal of the policy before.
/// That window follows here unchanged.
pub const SAME_WINDOW: u32 = u32::MAX;

/// As [`SAME_WINDOW`], but the ordinal of its parent precedes that of the window.
pub const MOVED_WINDOW: u32 = u32::MAX - 1;

// Only the trusted host marks a negotiated live frame. Match both tables
// before allowing a reference to allocate a copy of a confirmed window.
fn reusable_subscription(fragment: u8, table: &[u8], deltas: &[u8]) -> Option<u32> {
    if !matches!(fragment, 0x55 | 0x75)
        || !table.starts_with(&1u32.to_le_bytes())
        || deltas.get(..8)? != table.get(..8)?
        || deltas.get(8..12)? != [0; 4]
    {
        return None;
    }
    Some(u32::from_le_bytes(table[4..8].try_into().ok()?))
}

#[test]
fn compact_windows_require_one_matching_negotiated_live_delta() {
    let table = [1u32, 7, 0].map(u32::to_le_bytes).concat();
    assert_eq!(reusable_subscription(0x55, &table, &table), Some(7));
    assert_eq!(reusable_subscription(0x75, &table, &table), Some(7));
    for tag in [5, 0x25, 0x65] {
        assert_eq!(reusable_subscription(tag, &table, &table), None);
    }
    for header in [[2u32, 7, 0], [1, 8, 0], [1, 7, 2]] {
        assert_eq!(
            reusable_subscription(0x55, &table, &header.map(u32::to_le_bytes).concat()),
            None
        );
    }
}

fn frame_policies(
    table: &[u8],
    prior: Option<&[commonfabric_core_exec::client::views::Mount]>,
) -> Result<PlanTable<u32, Option<BrowserPolicy>>> {
    if table.is_empty() {
        return Ok(PlanTable::new());
    }
    unique(policy_entries(table, prior)?)
}

fn policy_entries(
    table: &[u8],
    prior: Option<&[commonfabric_core_exec::client::views::Mount]>,
) -> Result<Vec<(u32, Option<BrowserPolicy>)>> {
    let mut read = Reader::payload(table);
    let mut entries = list(&mut read, |r| {
        let id = r.u32()?;
        Ok((id, Some(read_policy(r, prior, &mut |_| {})?)))
    })?;
    // Extension tables follow the subscription order on the wire. Attach
    // them before indexing the policies by subscription ID.
    if !read.remaining().is_empty() {
        for (_, policy) in &mut entries {
            read_slots(&mut read, policy.as_mut().ok_or(Error::Encoding)?)?;
        }
        if !read.remaining().is_empty() {
            for (_, policy) in &mut entries {
                read_targets(&mut read, policy.as_mut().ok_or(Error::Encoding)?)?;
            }
        }
    }
    read.finish()?;
    Ok(entries)
}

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

/// How an address ends that names a row, before the identifier of the row.
const ROW_ADDRESS: &str = "cfrow1:";

/// Reads the addresses of links, grouped by address. An address that lacks its
/// row names the row of each link.
fn read_links(read: &mut Reader) -> Result<Links> {
    let places = list(read, |r| {
        let to = std::str::from_utf8(blob(r)?).map_err(|_| Error::Encoding)?;
        let rows = list(r, |r| r.fixed::<32>())?;
        Ok((to.to_owned(), rows))
    })?;
    let links = places.iter().flat_map(|(to, rows)| {
        rows.iter().map(move |row| {
            let id = id_from_bytes(row);
            let place = to.strip_suffix(ROW_ADDRESS);
            (id, place.map_or(to.clone(), |place| format!("{place}{id}")))
        })
    });
    unique(links.collect())
}

/// Reads the looked-up values, those of the wishes first.
fn read_looked_up(read: &mut Reader) -> Result<LookedUp> {
    use commonfabric_core_exec::client::views::Field;
    let mut input = Reader::payload(blob(read)?);
    let mut labels = payload::Labels::default();
    let mut fields = |r: &mut Reader| {
        list(r, |r| {
            let id = r.u32()?;
            let form = r.byte()?;
            if form == 0 {
                return Ok((id, None));
            }
            let (wrapped, reason, value) = payload::field_value(r)?;
            let mut labels = list(r, |r| labels.read(r))?;
            let readable = match form {
                1 => None,
                2 => Some(labels.pop().ok_or(Error::Encoding)?),
                _ => return Err(Error::Encoding),
            };
            if reason.is_some() && labels.len() != 1 {
                return Err(Error::Encoding);
            }
            let value = Field {
                wrapped,
                reason,
                value,
                labels,
                references: Default::default(),
            };
            Ok((id, Some(Arc::new(Found { value, readable }))))
        })
    };
    let wishes = fields(&mut input)?.into_iter();
    let wishes = wishes.map(|(id, found)| (Lookup::Wish(InputId(id)), found));
    let mut values: Vec<_> = wishes.collect();
    let instances = list(&mut input, |r| {
        let (id, interface) = (id_from_bytes(&r.fixed()?), InterfaceId(r.u32()?));
        Ok((id, interface, fields(r)?))
    })?;
    input.finish()?;
    for (id, interface, fields) in instances {
        let member = |field| Lookup::Member(id, interface, ExportFieldId(field));
        values.extend(
            fields
                .into_iter()
                .map(|(field, found)| (member(field), found)),
        );
    }
    unique(values)
}

fn read_policy(
    read: &mut Reader,
    prior: Option<&[commonfabric_core_exec::client::views::Mount]>,
    record: &mut impl FnMut(usize),
) -> Result<BrowserPolicy> {
    let position = commonfabric_core_kernel::MemoPosition {
        policy: read.u64()?,
        grants: read.u64()?,
    };
    let time = read.u64()?;
    let partition = read.u32()?;
    let evidence::Policy(access) = decode_binary(read)?;
    let bindings = table(read, 8, |r| Ok((PolicyId(r.u32()?), r.u32()?)))?;
    let floors = table(read, 8, |r| Ok((PolicyId(r.u32()?), decode_binary(r)?)))?;
    let read_role = |read: &mut Reader| {
        use commonfabric_core_store::schema::Role;
        Ok(match read.byte()? {
            0 => Role::Sender,
            1 => Role::Reader,
            2 => Role::Writer,
            3 => Role::Owner,
            _ => return Err(Error::Encoding),
        })
    };
    let viewer_role = if read.remaining().starts_with(&(u32::MAX - 1).to_le_bytes()) {
        read.u32()?;
        Some(read_role(read)?)
    } else {
        None
    };
    use commonfabric_core_exec::runtime::MemberSubject;
    let space_members = if read.remaining().starts_with(&(u32::MAX - 2).to_le_bytes()) {
        read.u32()?;
        list(read, |r| {
            Ok(commonfabric_core_exec::runtime::SpaceMember {
                id: id_from_bytes(&r.fixed()?),
                role: read_role(r)?,
                subject: match r.byte()? {
                    0 => MemberSubject::Everyone,
                    1 => MemberSubject::Principal(r.fixed()?),
                    2 => MemberSubject::Group(read_text(r)?),
                    _ => return Err(Error::Encoding),
                },
            })
        })?
    } else {
        vec![]
    };
    let undrawn = if read.remaining().starts_with(&(u32::MAX - 3).to_le_bytes()) {
        read.u32()?;
        list(read, |r| {
            Ok(commonfabric_core_exec::client::views::Undrawn {
                parent: r.u32()?,
                template: TemplateId(r.u32()?),
                row: id_from_bytes(&r.fixed()?),
                slot: r.u32()?,
            })
        })?
    } else {
        vec![]
    };
    let removed = if read.remaining().starts_with(&(u32::MAX - 4).to_le_bytes()) {
        read.u32()?;
        let rows = list(read, |r| Ok(id_from_bytes(&r.fixed()?)))?;
        if !rows.is_sorted_by(|a, b| a < b) {
            return Err(Error::Encoding);
        }
        rows
    } else {
        vec![]
    };
    let computed = if read.remaining().starts_with(&(u32::MAX - 5).to_le_bytes()) {
        read.u32()?;
        list(read, |r| Ok(ViewId(r.u32()?)))?.into_iter().collect()
    } else {
        Default::default()
    };
    let links = if read.remaining().starts_with(&(u32::MAX - 6).to_le_bytes()) {
        read.u32()?;
        read_links(read)?
    } else {
        Default::default()
    };
    let looked_up = if read.remaining().starts_with(&(u32::MAX - 7).to_le_bytes()) {
        read.u32()?;
        read_looked_up(read)?
    } else {
        Default::default()
    };
    let mounts = if read.remaining().starts_with(&u32::MAX.to_le_bytes()) {
        read.u32()?;
        record(read.remaining().len());
        // A retained ordinal consumes its prefix. This bounds expansion by
        // one copy of the preceding window even for a malformed frame.
        let mut next = 0;
        Some(list(read, |r| {
            let parent = r.u32()?;
            if parent == SAME_WINDOW || parent == MOVED_WINDOW {
                let moved = (parent == MOVED_WINDOW).then(|| r.u32()).transpose()?;
                let index = r.u32()? as usize;
                if index < next {
                    return Err(Error::Encoding);
                }
                let mount = prior.and_then(|p| p.get(index)).ok_or(Error::Encoding)?;
                next = index + 1;
                let mut mount = mount.clone();
                mount.parent = moved.unwrap_or(mount.parent);
                return Ok(mount);
            }
            let mount = commonfabric_core_exec::client::views::Mount {
                parent,
                template: TemplateId(r.u32()?),
                row: id_from_bytes(&r.fixed()?),
                slot: r.u32()?,
                instance: id_from_bytes(&r.fixed()?),
                plan: PlanHash(r.fixed()?),
                view: ViewId(r.u32()?),
                changes: views::read(r)?.into(),
            };
            record(r.remaining().len());
            Ok(mount)
        })?)
    } else {
        None
    };
    let inputs = policy_inputs(read)?;
    Ok(BrowserPolicy {
        mounts,
        undrawn,
        removed,
        computed,
        links,
        looked_up,
        space_members,
        viewer_role,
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

fn guest_write(bytes: &[u8]) -> Result<Writer> {
    use commonfabric_core_kernel::{Atom, Label, trusted::Guest};

    fn label(read: &mut Reader) -> Result<Label> {
        let label: Label = decode_binary(read)?;
        commonfabric_core_kernel::validate_clauses(&label.confidentiality)
            .map_err(|_| Error::Encoding)?;
        for clause in &label.confidentiality {
            if !matches!(clause.as_slice(), [Atom::Expires(_) | Atom::Caveat { .. }])
                && (clause.is_empty()
                    || !clause
                        .iter()
                        .all(|atom| matches!(atom, Atom::User(s) if !s.is_empty())))
            {
                return Err(Error::Encoding);
            }
        }
        Ok(label)
    }

    let mut read = Reader::new(bytes)?;
    let observed = label(&mut read)?;
    let destination = label(&mut read)?;
    let requires_integrity = boolean(&mut read)?;
    read.finish()?;
    let mut out = Writer::success();
    out.byte(Guest::can_write(&observed, &destination, requires_integrity).into())?;
    Ok(out)
}

#[test]
fn a_guest_write_checks_caveat_encoding_on_both_sides() {
    use commonfabric_core_kernel::{Atom, Label, PROMPT_RISK};
    let request = |source: &str, target: &str| {
        let mut bytes = Writer::payload();
        bytes.bytes(wire::HEADER).unwrap();
        for kind in [source, target] {
            let label = Label {
                confidentiality: vec![vec![Atom::Caveat {
                    kind: kind.into(),
                    source: [42; 32],
                }]],
                ..Default::default()
            };
            evidence::encode(&mut bytes, &label).unwrap();
        }
        bytes.byte(0).unwrap();
        guest_write(&bytes.finish())
    };
    assert!(request(PROMPT_RISK, PROMPT_RISK).is_ok());
    assert!(matches!(request("", PROMPT_RISK), Err(Error::Encoding)));
    assert!(matches!(
        request(PROMPT_RISK, "short"),
        Err(Error::Encoding)
    ));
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

fn named_values(
    read: &mut Reader<'_>,
) -> Result<PlanTable<Text, commonfabric_core_exec::client::GesturePayload>> {
    use commonfabric_core_exec::client::GesturePayload;
    table(read, 1, |r| {
        let name = read_text(r)?;
        let tag = r.byte()?;
        let value = if name.index_key() == b"files" && tag == 8 {
            GesturePayload::Files(list(r, |r| {
                if r.byte()? != 9 || r.u32()? != 2 || r.u32()? != 0 || r.byte()? != 28 {
                    return Err(Error::Encoding);
                }
                let file = read_file(r)?;
                let receipt = blob(r)?.to_vec();
                if r.u32()? != 1 || r.byte()? != 4 {
                    return Err(Error::Encoding);
                }
                Ok((file, receipt, read_text(r)?))
            })?)
        } else {
            GesturePayload::Literal(literal_tag(r, 0, tag)?)
        };
        Ok((name, value))
    })
}

fn literal(read: &mut Reader<'_>, depth: usize) -> Result<Literal> {
    let tag = read.byte()?;
    literal_tag(read, depth, tag)
}

// Tags through 26 are shared with typed event values, including null at 6.
const UNIT_LITERAL: u8 = 27;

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
            value: read_number(read)?,
        },
        4 => Literal::String {
            value: read_text(read)?,
        },
        5 => Literal::Bytes {
            value: Bytes(blob(read)?.to_vec()),
        },
        6 => Literal::Null,
        UNIT_LITERAL => Literal::Unit,
        8 => Literal::Array {
            elements: list(read, |read| literal(read, depth + 1))?,
        },
        9 => {
            let fields = list(read, |read| {
                Ok(LiteralField {
                    field: read.u32()?,
                    value: literal(read, depth + 1)?,
                })
            })?;
            if fields.windows(2).any(|pair| pair[0].field >= pair[1].field) {
                return Err(Error::Encoding);
            }
            Literal::Record { fields }
        }
        _ => return Err(Error::Encoding),
    })
}

type Causes = PlanTable<commonfabric_core_ir::identity::Id, AllocationCause>;

fn cause(write: &mut Writer, cause: &AllocationCause) -> Result<()> {
    let made = &cause.creation;
    blob_out(write, &cause.event)?;
    write.bytes(&made.site.0)?;
    write.u64(Place::join(made.place, made.ordinal))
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

/// Encodes the tab's values for an event. It names all the fields and lists in
/// `spare_values`, and has as many of their values as fit. The handler's own
/// values come first.
fn event_values(event: &Event, fields: &mut [commonfabric_core_kernel::Stated]) -> Result<Vec<u8>> {
    let mut kept = event.session_values.clone();
    let spare = &event.spare_values;
    kept.given = spare.given.clone();
    for (instance, lists) in &spare.called {
        let named = lists.keys().map(|&id| (id, None)).collect();
        kept.called.insert(*instance, named);
    }
    let mut used = tab_values(&kept, &event.causes)?
        .len()
        .max(size_of::<u32>());
    for named in [true, false] {
        for (slot, value) in &spare.fields {
            if event.session_values.fields.contains_key(slot) {
                continue;
            }
            let mut value = value.clone();
            if named {
                value.value = Value::Reason(UnavailableReason::Refused).into();
            }
            fit(
                &mut kept.fields,
                &mut used,
                slot.clone(),
                value,
                &event.causes,
                named,
            )?;
        }
    }
    for (instance, lists) in &spare.called {
        for (id, rows) in lists.iter().filter(|(_, rows)| rows.is_some()) {
            let lists = kept.called.get_mut(instance).expect("a named instance");
            let added = list_rows(rows, &event.causes)?.len() - 1;
            if used + added <= MAX_SESSION_VALUES {
                used += added;
                lists.insert(*id, rows.clone());
            }
        }
    }
    // A refusal still carries the limits of the field, but nobody typed
    // it or copied it from the row of a control.
    for (value, field) in kept.fields.values().zip(fields) {
        if matches!(*value.value, Value::Reason(UnavailableReason::Refused)) {
            field.typed = false;
            field.from = None;
        }
    }
    tab_values(&kept, &event.causes)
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
    let mut origins = event.provenance.fields.clone();
    blob_out(&mut output, &event_values(event, &mut origins)?)?;
    count(&mut output, event.dependencies.len())?;
    for dependency in &event.dependencies {
        blob_out(&mut output, dependency)?;
    }
    output.byte(0)?; // Evidence.
    // Tag 1 carries the executable the client used to bind this gesture.
    output.u32(2)?;
    output.byte(1)?;
    blob_out(&mut output, &event.plan.0)?;
    output.byte(statement::FIELD)?;
    blob_out(&mut output, &stated(&event.provenance, origins)?)?;
    let mut bytes = output.finish();
    let body = wire::HEADER.len() + 1 + 4;
    let length = (bytes.len() - body) as u32;
    bytes[body - 4..body].copy_from_slice(&length.to_le_bytes());
    Ok(bytes)
}

/// Encodes what the page states about an event. The host adds the number of the
/// delivery, because it numbers the deliveries to this core itself.
fn stated(page: &Provenance, fields: Vec<commonfabric_core_kernel::Stated>) -> Result<Vec<u8>> {
    let handle = |bytes: &[u8]| <[u8; 32]>::try_from(bytes).ok();
    let control = page.control.as_ref().and_then(|control| {
        // A press on a control inside more patterns than that says nothing
        // about its place.
        if control.path.len() > place::MAX_PATH {
            return None;
        }
        let steps = control.path.iter().map(|step| place::Step {
            template: step.template.0,
            row: *step.row.as_bytes(),
            slot: step.slot,
        });
        Some(statement::Control {
            sub_id: control.subscription,
            node: control.node,
            at: place::Occurrence {
                space: handle(&control.space)?,
                instance: handle(&control.instance)?,
                path: steps.collect(),
                plan: control.plan.0,
                template: control.template.0,
                row: control.row.map(|row| *row.as_bytes()),
                mount: control.mount,
            },
        })
    });
    statement::Statement {
        delivery: None,
        control,
        provenance: statement::Provenance {
            trigger: page.trigger.clone(),
            arguments: page.arguments.clone(),
            fields,
        },
    }
    .encode()
}

/// The count at the start of the fields costs four bytes once, even if the
/// message already has lists. A replacement pays only for what it adds.
fn fit(
    kept: &mut SessionFields,
    used: &mut usize,
    slot: (commonfabric_core_exec::RowKey, FieldId),
    value: Datum,
    causes: &Causes,
    always: bool,
) -> Result<()> {
    let length = |value: &Datum| -> Result<usize> {
        let mut output = Writer::payload();
        session_field(&mut output, &slot.0, slot.1, value, causes)?;
        Ok(output.finish().len())
    };
    let previous = kept.get(&slot).map(length).transpose()?.unwrap_or(0);
    let next = *used - previous + length(&value)?;
    if always || next <= MAX_SESSION_VALUES {
        *used = next;
        kept.insert(slot, value);
    }
    Ok(())
}

/// Selects the values that a subscription gets. One that the message cannot hold
/// stays in this tab alone.
fn resumed_values(values: SessionFields) -> Result<SessionFields> {
    let causes = Causes::new();
    let mut used = size_of::<u32>();
    let mut kept = SessionFields::new();
    for (slot, value) in values {
        // One that has no form in a message stays out too.
        fit(&mut kept, &mut used, slot, value, &causes, false).ok();
    }
    Ok(kept)
}

/// Encodes the values of a tab that an event carries. The lists follow the
/// fields, those of other instances follow the lists, and the names of the fields
/// that called verbs wrote come next. The earlier events without an answer come
/// last.
fn tab_values(values: &TabValues, causes: &Causes) -> Result<Vec<u8>> {
    let fields = session_values(&values.fields, causes)?;
    let after = !values.after.is_empty();
    let given = after || !values.given.is_empty();
    if values.lists.is_empty() && values.called.is_empty() && !given {
        return Ok(fields);
    }
    let mut output = Writer::payload();
    if fields.is_empty() {
        output.u32(0)?;
    }
    output.bytes(&fields)?;
    count(&mut output, values.lists.len())?;
    for (relation, rows) in &values.lists {
        output.u32(relation.0)?;
        tab_rows(&mut output, rows, causes)?;
    }
    if !values.called.is_empty() || given {
        count(&mut output, values.called.len())?;
        for (instance, lists) in &values.called {
            output.bytes(instance)?;
            count(&mut output, lists.len())?;
            for (relation, rows) in lists {
                output.u32(relation.0)?;
                output.bytes(&list_rows(rows, causes)?)?;
            }
        }
    }
    if given {
        count(&mut output, values.given.len())?;
        for (instance, fields) in &values.given {
            output.bytes(instance)?;
            count(&mut output, fields.len())?;
            for use_ in fields {
                output.u32(use_.relation.0)?;
                output.u32(use_.field.0)?;
            }
        }
    }
    if after {
        count(&mut output, values.after.len())?;
        for named in &values.after {
            blob_out(&mut output, &named.event)?;
            count(&mut output, named.fields.len())?;
            for (row, field) in &named.fields {
                output.u32(row.relation.0)?;
                output.bytes(row.id.as_bytes())?;
                output.u32(field.0)?;
            }
            count(&mut output, named.lists.len())?;
            for (instance, relation) in &named.lists {
                output.bytes(instance)?;
                output.u32(relation.0)?;
            }
        }
    }
    Ok(output.finish())
}

fn tab_rows(output: &mut Writer, rows: &[TabRow], causes: &Causes) -> Result<()> {
    count(output, rows.len())?;
    for row in rows {
        output.bytes(row.id.as_bytes())?;
        count(output, row.fields.len())?;
        for (field, value) in &row.fields {
            output.u32(field.0)?;
            encode_value(output, &value.value, 0, causes, true)?;
        }
    }
    Ok(())
}

/// Encodes the rows of a list of another instance, or a zero byte if the event
/// only names the list.
fn list_rows(rows: &Option<Vec<TabRow>>, causes: &Causes) -> Result<Vec<u8>> {
    let mut output = Writer::payload();
    output.byte(u8::from(rows.is_some()))?;
    if let Some(rows) = rows {
        tab_rows(&mut output, rows, causes)?;
    }
    Ok(output.finish())
}

fn session_field(
    output: &mut Writer,
    row: &commonfabric_core_exec::RowKey,
    field: FieldId,
    value: &Datum,
    causes: &Causes,
) -> Result<()> {
    row_target(output, row, causes)?;
    output.u32(field.0)?;
    encode_value(output, &value.value, 0, causes, true)
}

fn session_values(values: &SessionFields, causes: &Causes) -> Result<Vec<u8>> {
    let mut output = Writer::payload();
    if !values.is_empty() {
        count(&mut output, values.len())?;
        for ((row, field), value) in values {
            session_field(&mut output, row, *field, value, causes)?;
        }
    }
    Ok(output.finish())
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
        Blob(_) | Upload(_) => 28,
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
        Reference(commonfabric_core_exec::Reference::ExternalInstance(target)) if typed => {
            write.byte(29)?;
            write.bytes(&target.0)?;
            return write.bytes(target.1.as_bytes());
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
        Blob(file) => {
            write_file(write, file)?;
            blob_out(write, &[])
        }
        Upload(input) if typed => {
            write_file(write, &input.0)?;
            blob_out(write, &input.1)
        }
        Upload(_) => Err(Error::Arguments),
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
        Reason(why) => reason(write, *why),
        _ => Ok(()),
    }
}

fn reason(write: &mut Writer, reason: UnavailableReason) -> Result<()> {
    write.byte(match reason {
        UnavailableReason::Pending => 0,
        UnavailableReason::Syncing => 1,
        UnavailableReason::Refused => 2,
        UnavailableReason::Error => 3,
        UnavailableReason::Obsolete => 4,
    })
}

fn optional_reason(write: &mut Writer, value: Option<UnavailableReason>) -> Result<()> {
    write.byte(u8::from(value.is_some()))?;
    value.map_or(Ok(()), |value| reason(write, value))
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
    Core::resolved_arguments(bytes, label, &NewRows::default())
}

/// The one row that an event created in each place, or none for several.
type Places = BTreeMap<(SiteId, Place), Option<[u8; 32]>>;

/// The rows that earlier events of a session created, for the later events that
/// name them. A name holds the place where the session predicted the row, and
/// reaches no row that the server's run created in another place (CLIENT-46).
#[derive(Default)]
pub struct NewRows {
    events: BTreeMap<Vec<u8>, Places>,
    missed: std::cell::Cell<bool>,
}

impl NewRows {
    /// Adds the rows that the outcome of `event` lists.
    pub fn insert(&mut self, event: &[u8], minted: Vec<outcome::Minted>) {
        let rows = self.events.entry(event.to_vec()).or_default();
        for row in minted {
            if let Some(place) = row.place {
                rows.entry((SiteId(row.site), place))
                    // Nothing tells two rows of one place apart.
                    .and_modify(|id| *id = None)
                    .or_insert(Some(row.id));
            }
        }
    }

    pub fn get(&self, cause: &AllocationCause) -> Option<[u8; 32]> {
        let rows = self.events.get(&cause.event)?;
        let made = &cause.creation;
        let id = made.place.and_then(|place| *rows.get(&(made.site, place))?);
        if id.is_none() {
            self.missed.set(true);
        }
        id
    }

    /// Whether a name stood for a row that its event did not create in the place.
    pub fn missed(&self) -> bool {
        self.missed.get()
    }
}

/// The identifier of a row that an earlier event creates.
enum Created<'a> {
    Known(&'a NewRows),
    /// The row has a zero identifier until the event has run.
    #[cfg(not(target_arch = "wasm32"))]
    Unknown,
    /// The row has a stand-in, under which its name is kept.
    #[cfg(not(target_arch = "wasm32"))]
    Named(&'a std::cell::RefCell<Causes>),
}

/// How to read the values of an event, and whether they can have uploads.
struct Inputs<'a>(Created<'a>, bool);

impl Inputs<'_> {
    fn row(&self, read: &mut Reader, tag: u8) -> Result<commonfabric_core_exec::RowKey> {
        let relation = RelationId(read.u32()?);
        let id = match tag {
            10 => read.fixed()?,
            20 => {
                let cause = read_cause(read)?;
                match &self.0 {
                    Created::Known(created) => created.get(&cause).ok_or(Error::Arguments)?,
                    #[cfg(not(target_arch = "wasm32"))]
                    Created::Unknown => [0; 32],
                    #[cfg(not(target_arch = "wasm32"))]
                    Created::Named(causes) => {
                        let mut name = Writer::payload();
                        self::cause(&mut name, &cause)?;
                        let id = commonfabric_core_ir::bundle::content_hash(&name.finish());
                        causes.borrow_mut().insert(id_from_bytes(&id), cause);
                        id
                    }
                }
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
            29 if self.1 => Value::Reference(commonfabric_core_exec::Reference::ExternalInstance(
                Box::new((read.fixed()?, id_from_bytes(&read.fixed()?))),
            )),
            23 => Value::Principal(read_text(read)?),
            24 => Value::Opaque(Bytes(blob(read)?.to_vec())),
            25 => Value::Set(list(read, child)?),
            26 => Value::Some(child(read)?),
            28 if self.1 => Value::Upload(Box::new((read_file(read)?, blob(read)?.to_vec()))),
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

    fn tab_values(
        &self,
        read: &mut Reader,
        label: &commonfabric_core_kernel::TimedLabel,
    ) -> Result<TabValues> {
        // Only a field outside a list can lack its value.
        let datum = |read: &mut Reader, lacking: bool| {
            let field = FieldId(read.u32()?);
            let value = match read.byte()? {
                18 if lacking => match read.byte()? {
                    2 => Value::Reason(UnavailableReason::Refused),
                    _ => return Err(Error::Encoding),
                },
                tag => self.input_value(read, 0, tag, label)?,
            };
            Ok((field, Datum::new(value, label.clone())))
        };
        let mut fields = SessionFields::new();
        for _ in 0..read.count(MAX_ITEMS, 42)? {
            let tag = read.byte()?;
            let row = self.row(read, tag)?;
            let (field, value) = datum(read, true)?;
            if fields.insert((row, field), value).is_some() {
                return Err(Error::Encoding);
            }
        }
        let rows = |read: &mut Reader| {
            entries(read, 36, |read| {
                Ok(TabRow {
                    id: id_from_bytes(&read.fixed()?),
                    fields: table(read, 5, |read| datum(read, false))?,
                })
            })
        };
        let mut lists = TabLists::new();
        if !read.remaining().is_empty() {
            lists = table(read, 8, |read| Ok((RelationId(read.u32()?), rows(read)?)))?;
        }
        let mut called = PlanTable::new();
        if !read.remaining().is_empty() {
            called = table(read, 36, |read| {
                let instance = read.fixed()?;
                let lists = table(read, 5, |read| {
                    let relation = RelationId(read.u32()?);
                    let known = boolean(read)?;
                    Ok((relation, known.then(|| rows(read)).transpose()?))
                })?;
                Ok((instance, lists))
            })?;
        }
        let mut given = PlanTable::new();
        if !read.remaining().is_empty() {
            given = table(read, 36, |read| {
                let instance = read.fixed()?;
                let fields = table(read, 8, |read| {
                    let (relation, field) = (RelationId(read.u32()?), FieldId(read.u32()?));
                    Ok((FieldUse { relation, field }, ()))
                })?;
                Ok((instance, fields.into_keys().collect::<PlanSet<_>>()))
            })?;
        }
        let mut after = vec![];
        if !read.remaining().is_empty() {
            after = list(read, |read| {
                let event = identifier(read)?.to_vec();
                let fields = list(read, |read| {
                    let relation = RelationId(read.u32()?);
                    let id = id_from_bytes(&read.fixed()?);
                    let row = commonfabric_core_exec::RowKey { relation, id };
                    Ok((row, FieldId(read.u32()?)))
                })?;
                let lists = list(read, |read| Ok((read.fixed()?, RelationId(read.u32()?))))?;
                Ok(Unanswered {
                    event,
                    fields: fields.into_iter().collect(),
                    lists: lists.into_iter().collect(),
                })
            })?;
            let events: PlanSet<_> = after.iter().map(|named| &named.event).collect();
            if after.is_empty() || events.len() != after.len() {
                return Err(Error::Encoding);
            }
        }
        Ok(TabValues {
            fields,
            lists,
            called,
            given,
            after,
        })
    }
}

impl Core {
    /// Encodes a resolved browser invocation in the session protocol.
    pub fn encode_event(event: &Event) -> Option<Vec<u8>> {
        event_message(event).ok()
    }

    pub fn allocation_cause(bytes: &[u8]) -> Option<AllocationCause> {
        allocation_cause(bytes)
    }

    /// Resolves row references only through authenticated predecessor outcomes.
    pub fn resolved_arguments(
        bytes: &[u8],
        label: &commonfabric_core_kernel::TimedLabel,
        created: &NewRows,
    ) -> Option<Datum> {
        Self::decode_arguments(bytes, label, created, false)
    }

    /// Preserves untrusted receipts for a host that provides upload admission.
    pub fn pending_arguments(
        bytes: &[u8],
        label: &commonfabric_core_kernel::TimedLabel,
    ) -> Option<Datum> {
        Self::decode_arguments(bytes, label, &NewRows::default(), true)
    }

    fn decode_arguments(
        bytes: &[u8],
        label: &commonfabric_core_kernel::TimedLabel,
        created: &NewRows,
        uploads: bool,
    ) -> Option<Datum> {
        let mut read = Reader::payload(bytes);
        let value = Inputs(Created::Known(created), uploads)
            .fields_value(&mut read, 0, label)
            .ok()?;
        read.finish().ok()?;
        Some(Datum::new(value, label.clone()))
    }

    /// Gives each argument of an event the number that `slot` returns for its
    /// number in the event. The bytes of the values stay the same.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn renumbered_arguments(
        bytes: &[u8],
        label: &commonfabric_core_kernel::TimedLabel,
        slot: impl Fn(u32) -> Option<u32>,
    ) -> Option<Vec<u8>> {
        // A row that a waiting event creates has no identifier yet.
        let inputs = Inputs(Created::Unknown, true);
        let mut read = Reader::payload(bytes);
        let mut fields = BTreeMap::new();
        for _ in 0..read.count(MAX_ITEMS, 5).ok()? {
            let id = read.u32().ok()?;
            let start = read.remaining();
            let tag = read.byte().ok()?;
            inputs.input_value(&mut read, 0, tag, label).ok()?;
            let value = &start[..start.len() - read.remaining().len()];
            if fields.insert(slot(id)?, value).is_some() {
                return None;
            }
        }
        read.finish().ok()?;
        let mut write = Writer::payload();
        count(&mut write, fields.len()).ok()?;
        for (id, value) in fields {
            write.u32(id).ok()?;
            write.bytes(value).ok()?;
        }
        Some(write.finish())
    }

    /// Replaces predicted row names with stored IDs before the host checks
    /// references and logs the arguments and tab values for replay.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn resolve_rows(
        arguments: &[u8],
        session: &[u8],
        created: &NewRows,
    ) -> Option<(Vec<u8>, Vec<u8>)> {
        let label = commonfabric_core_kernel::LabelDictionary::new().public();
        let argument = Self::decode_arguments(arguments, &label, created, true)?;
        let Value::Record(fields) = &*argument.value else {
            return None;
        };
        let values = Self::tab_values(session, &label, created)?;
        let mut writer = Writer::payload();
        output_record(&mut writer, fields, &Causes::new()).ok()?;
        Some((writer.finish(), tab_values(&values, &Causes::new()).ok()?))
    }

    /// Decodes the tab's fields and lists that an event carries, with the
    /// host-supplied label. Each field and each list occurs once.
    pub fn tab_values(
        bytes: &[u8],
        label: &commonfabric_core_kernel::TimedLabel,
        created: &NewRows,
    ) -> Option<TabValues> {
        if bytes.is_empty() {
            return Some(TabValues::default());
        }
        let mut read = Reader::payload(bytes);
        let values = Inputs(Created::Known(created), false)
            .tab_values(&mut read, label)
            .ok()?;
        read.finish().ok()?;
        Some(values)
    }

    /// As `tab_values`, before the rows of earlier events have their identifiers.
    /// The second table has the names of these rows, for `encode_tab_values`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn unresolved_tab_values(
        bytes: &[u8],
        label: &commonfabric_core_kernel::TimedLabel,
    ) -> Option<(
        TabValues,
        PlanTable<commonfabric_core_ir::identity::Id, AllocationCause>,
    )> {
        let causes = Default::default();
        let mut read = Reader::payload(bytes);
        let values = Inputs(Created::Named(&causes), false)
            .tab_values(&mut read, label)
            .ok()?;
        read.finish().ok()?;
        Some((values, causes.into_inner()))
    }

    /// Encodes the tab's fields and lists as an event carries them.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn encode_tab_values(
        values: &TabValues,
        causes: &PlanTable<commonfabric_core_ir::identity::Id, AllocationCause>,
    ) -> Option<Vec<u8>> {
        tab_values(values, causes).ok()
    }

    /// As `tab_values`, for a message that has no lists.
    pub fn session_inputs(
        bytes: &[u8],
        label: &commonfabric_core_kernel::TimedLabel,
        created: &NewRows,
    ) -> Option<SessionFields> {
        let values = Self::tab_values(bytes, label, created)?;
        let TabValues {
            lists,
            called,
            given,
            after,
            fields,
        } = values;
        let empty = lists.is_empty() && called.is_empty() && given.is_empty() && after.is_empty();
        empty.then_some(fields)
    }
}

/// Extracts typed identifiers from the child windows on the socket's
/// selected delivery, after backpressure and subscription cancellation.
#[cfg(feature = "tooling")]
pub fn released_mounts(bytes: &[u8], delta: bool) -> Option<Vec<[u8; 32]>> {
    mount_delivery(bytes, delta).map(|delivery| delivery.ids)
}

/// Returns identifier provenance and the exact redacted byte ranges of
/// complete child windows for a single policy selected for transmission.
#[cfg(feature = "tooling")]
#[derive(Default)]
pub struct MountDelivery {
    pub ids: Vec<[u8; 32]>,
    pub windows: Vec<std::ops::Range<usize>>,
    pub policy: Option<std::ops::Range<usize>>,
}

#[cfg(feature = "tooling")]
pub fn mount_delivery(bytes: &[u8], delta: bool) -> Option<MountDelivery> {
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
    let mut offsets = vec![];
    let policy = (count == 1)
        .then(|| (bytes.len() - input.remaining().len() + if delta { 4 } else { 0 })..bytes.len());
    for _ in 0..count {
        if delta {
            input.u32().ok()?;
        }
        let policy = read_policy(&mut input, None, &mut |remaining| {
            if count == 1 {
                offsets.push(bytes.len() - remaining);
            }
        })
        .ok()?;
        for m in policy.mounts.unwrap_or_default() {
            ids.push(*m.instance.as_bytes());
            for edit in m.changes.values().flatten() {
                if let Edit::Update { id, fields, .. } = edit {
                    ids.push(*id.as_bytes());
                    for field in fields.values().flatten() {
                        ids.extend(field.references.keys().copied());
                        if let Some(commonfabric_core_store::schema::Value::Ref(target)) =
                            field.value
                        {
                            ids.push(target);
                        }
                    }
                }
            }
        }
    }
    if let Some(start) = offsets.first_mut() {
        *start += 4; // Skip the list count before the first mount.
    }
    let ranges = offsets.windows(2).map(|w| w[0]..w[1]).collect();
    Some(MountDelivery {
        ids,
        windows: ranges,
        policy,
    })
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

    /// Opens a view of the plan `main` in a new page, with `plans` from the server.
    fn opened(main: PlanHash, plans: Vec<PlanBytes>) -> (Core, Option<Refusal>) {
        let mut core = Core::default();
        let refused = core.browser.first(First {
            policy: Default::default(),
            request_id: 1,
            sequence: 1,
            session: BrowserSession {
                id: vec![1],
                principal: "reader".into(),
            },
            subscription: BrowserSubscription {
                id: 1,
                space: vec![1],
                instance: vec![2],
                plan: main,
                view: ViewId(0),
                params: vec![],
                window: Default::default(),
            },
            space_position: 1,
            user_position: None,
            rows: vec![],
            plans,
        });
        (core, refused.err())
    }

    /// Returns a page that has just refused more plans than it can hold.
    fn overfull() -> Core {
        let plan = |i: u16| PlanBytes {
            hash: PlanHash(i.to_le_bytes().repeat(16).try_into().unwrap()),
            bytes: vec![],
        };
        let (core, refused) = opened(PlanHash([0; 32]), (0..257).map(plan).collect());
        assert_eq!(refused, Some(Refusal::Limit));
        core
    }

    #[test]
    fn a_page_says_that_it_cannot_read_a_plan_of_a_newer_server() {
        let plan = crate::tests::plan(1, commonfabric_core_verify::BOOTSTRAP_EXECUTION_PROFILE);
        let hash = executable_hash(&plan).unwrap();
        let bytes = encode_executable(&plan).unwrap();
        let mut newer = bytes.clone();
        newer.push(1); // A section that this core does not know.

        let (mut core, refused) = opened(hash, vec![PlanBytes { hash, bytes: newer }]);
        assert_eq!(refused, Some(Refusal::InvalidInput));
        assert_eq!(core.page_reply(Err(Error::Arguments)), Error::Plan.reply());
        // Only the call that brought the plan says so.
        assert_eq!(
            core.page_reply(Err(Error::Arguments)),
            Error::Arguments.reply()
        );

        // The view is missing here, which a newer core would not repair.
        let (mut core, refused) = opened(hash, vec![PlanBytes { hash, bytes }]);
        assert!(refused.is_some());
        assert_eq!(
            core.page_reply(Err(Error::Arguments)),
            Error::Arguments.reply()
        );
    }

    #[test]
    fn a_refused_call_names_a_limit_of_the_page_once() {
        let mut core = overfull();
        assert_eq!(
            core.page_reply(Err(Error::Limit)),
            Writer::error("limit_exceeded", "plans 256")
        );
        assert_eq!(core.page_reply(Err(Error::Limit)), Error::Limit.reply());
    }

    #[test]
    fn a_call_that_fails_for_another_reason_names_no_limit() {
        for call in [Core::deliver, Core::submit, Core::tick] {
            let mut core = overfull();
            assert_eq!(call(&mut core, &[]), Error::Version.reply());
            assert_eq!(core.page_reply(Err(Error::Limit)), Error::Limit.reply());
        }
    }

    #[test]
    fn only_a_session_field_can_lack_its_value() {
        let label = commonfabric_core_kernel::LabelDictionary::new().public();
        let mut arguments = 1u32.to_le_bytes().to_vec();
        arguments.extend(7u32.to_le_bytes());
        arguments.extend([18, 2]);
        assert!(event_arguments(&arguments, &label).is_none());

        let mut fields = 1u32.to_le_bytes().to_vec();
        fields.push(10);
        fields.extend(3u32.to_le_bytes());
        fields.extend([9; 32]);
        fields.extend(1u32.to_le_bytes());
        fields.extend([18, 2]);
        let read = |bytes: &[u8]| Core::session_inputs(bytes, &label, &Default::default());
        let values = read(&fields).unwrap();
        let refused = Value::Reason(UnavailableReason::Refused);
        assert_eq!(*values.values().next().unwrap().value, refused);
        // The browser names no other reason.
        *fields.last_mut().unwrap() = 3;
        assert!(read(&fields).is_none());
    }

    #[test]
    fn an_event_names_spare_values_that_do_not_fit() {
        use commonfabric_core_exec::RowKey;
        let label = commonfabric_core_kernel::LabelDictionary::new().public();
        let text = Value::Text("d".repeat(1024).as_str().into());
        let spare_values = (0..100).map(|n| {
            let row = RowKey {
                relation: RelationId(1),
                id: id_from_bytes(&[n; 32]),
            };
            let value = Datum::new(text.clone(), label.clone());
            ((row, FieldId(2)), value)
        });
        // The handler's own value stays, also if it is among the others.
        let slot = (
            RowKey {
                relation: RelationId(1),
                id: id_from_bytes(&[99; 32]),
            },
            FieldId(2),
        );
        let own = (slot, Datum::new(Value::Bool(true), label.clone()));
        let mut event = Event {
            subscription: 1,
            id: vec![1],
            space: vec![1],
            instance: vec![2],
            plan: PlanHash([3; 32]),
            handler: HandlerId(4),
            target: None,
            causes: Default::default(),
            session_values: TabValues {
                fields: SessionFields::from([own.clone()]),
                ..Default::default()
            },
            provenance: Default::default(),
            spare_values: TabValues {
                fields: spare_values.collect(),
                ..Default::default()
            },
            created_at: 0.0,
            owning_row: None,
            arguments: PlanTable::new(),
            dependencies: vec![],
        };
        let typed = commonfabric_core_kernel::Stated {
            typed: true,
            ..Default::default()
        };
        let mut origins = vec![typed; event.spare_values.fields.len()];
        let bytes = event_values(&event, &mut origins).unwrap();
        assert!(bytes.len() <= MAX_SESSION_VALUES);
        let sent = Core::session_inputs(&bytes, &label, &Default::default()).unwrap();
        let whole = sent.values().filter(|value| *value.value == text).count();
        assert!((25..50).contains(&whole), "{whole}");
        let refused = Value::Reason(UnavailableReason::Refused);
        assert_eq!(*sent[&own.0].value, Value::Bool(true));
        for (n, slot) in event.spare_values.fields.keys().enumerate().take(99) {
            let expected = if n < whole { &text } else { &refused };
            assert_eq!(*sent[slot].value, *expected, "{n}");
            assert_eq!(origins[n].typed, n < whole);
        }

        // The count, the required boolean and the second field's header
        // take 93 bytes. The second value replaces its refusal in place.
        let second = (own.0.0.clone(), FieldId(3));
        for extra in [0, 1] {
            let value = Value::Bytes(Bytes(vec![0; MAX_SESSION_VALUES - 93 + extra]));
            event.spare_values.fields =
                SessionFields::from([(second.clone(), Datum::new(value.clone(), label.clone()))]);
            let bytes = event_values(&event, &mut []).unwrap();
            let sent = Core::session_inputs(&bytes, &label, &Default::default()).unwrap();
            if extra == 0 {
                assert_eq!(bytes.len(), MAX_SESSION_VALUES);
                assert_eq!(*sent[&second].value, value);
                assert_eq!(
                    session_values(&resumed_values(sent).unwrap(), &Causes::new()).unwrap(),
                    bytes
                );
            } else {
                assert_eq!(*sent[&second].value, refused);
            }
        }

        // The event names a list whose rows do not fit.
        let list = |bytes| {
            let value = Datum::new(Value::Bytes(Bytes(vec![0; bytes])), label.clone());
            Some(vec![TabRow {
                id: id_from_bytes(&[5; 32]),
                fields: [(FieldId(1), value)].into(),
            }])
        };
        let (fits, long) = (
            (RelationId(6), list(9)),
            (RelationId(7), list(MAX_SESSION_VALUES)),
        );
        event.spare_values = TabValues {
            called: [([4; 32], [fits.clone(), long].into())].into(),
            ..Default::default()
        };
        let bytes = event_values(&event, &mut []).unwrap();
        let sent = Core::tab_values(&bytes, &label, &Default::default()).unwrap();
        assert_eq!(sent.called[&[4; 32]], [fits, (RelationId(7), None)].into());
    }

    #[test]
    fn the_next_frame_replaces_a_first_drawing_only_if_the_core_renders_another() {
        let nothing = [0; 8];
        let unmount = [0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0];
        let time = [b"CRAB\x01".as_slice(), &0f64.to_le_bytes()].concat();
        let cases: [(&[u8], &[u8]); 3] =
            [(&nothing, &nothing), (&[0; 9], &unmount), (&[], &unmount)];
        for (drawn, frame) in cases {
            // A core without views renders nothing.
            let mut core = Core::default();
            core.take_over(drawn, 0.).unwrap();
            for expected in [frame, &nothing] {
                let reply = core.tick(&time);
                let payload = reply.strip_prefix(b"CRAB\x01\x00").unwrap();
                assert!(payload.starts_with(expected), "{payload:?}");
            }
        }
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
            spare_values: Default::default(),
            created_at: 123.5,
            owning_row: None,
            arguments: PlanTable::new(),
            dependencies: vec![vec![0xdd]],
            provenance: Default::default(),
        })
        .unwrap();
        let mut expected = vec![
            0x43, 0x52, 0x41, 0x42, 1, 3, 121, 0, 0, 0, 1, 0, 0, 0, 0xaa, 1, 0, 0, 0, 0xbb, 1, 0,
            0, 0, 0xcc, 9, 0, 0, 0, 0, 0, 0, 0, 0, 0xe0, 0x5e, 0x40, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0xdd, 0, 2, 0, 0, 0, 1, 32, 0, 0, 0,
        ];
        expected.extend([0x12; 32]);
        // Nothing is known about the control or the values.
        expected.extend([12, 25, 0, 0, 0]);
        expected.extend([0; 25]);
        assert_eq!(bytes, expected);
    }

    #[test]
    fn a_name_finds_the_one_row_of_its_place_whatever_its_ordinal() {
        use commonfabric_core_exec::client::Creation;
        let [here, there, shared] = [1, 2, 3].map(|n| Some(Place::new([n; 32])));
        let minted = |ordinal, place| outcome::Minted {
            site: [7; 32],
            ordinal,
            place,
            id: [ordinal as u8; 32],
        };
        let mut rows = NewRows::default();
        let list = [here, there, shared, shared, None];
        rows.insert(&[4], (0..).zip(list).map(|(n, p)| minted(n, p)).collect());
        let cause = |event, ordinal, place| AllocationCause {
            event: vec![event],
            creation: Creation {
                site: SiteId([7; 32]),
                ordinal,
                place,
            },
        };
        assert_eq!(rows.get(&cause(4, 0, there)), Some([1; 32]));
        // The message does not list this event among its dependencies.
        assert_eq!(rows.get(&cause(5, 0, here)), None);
        assert!(!rows.missed());
        for (ordinal, place) in [(2, shared), (4, None), (0, Some(Place::new([9; 32])))] {
            rows.missed.set(false);
            assert_eq!(rows.get(&cause(4, ordinal, place)), None);
            assert!(rows.missed(), "{ordinal}");
        }
    }

    /// CALL-8. The bytes of a value stay, also of one that names a row by the
    /// waiting event that creates it.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn an_event_gets_the_numbers_of_another_plan_for_its_arguments() {
        use commonfabric_core_exec::client::Creation;
        let label = commonfabric_core_kernel::LabelDictionary::new().public();
        let waiting = AllocationCause {
            event: vec![4],
            creation: Creation {
                site: SiteId([7; 32]),
                ordinal: 1,
                place: None,
            },
        };
        let arguments = |numbers: [u32; 2]| {
            let mut write = Writer::payload();
            write.u32(2).unwrap();
            write.u32(numbers[0]).unwrap();
            write.byte(20).unwrap();
            write.u32(9).unwrap();
            cause(&mut write, &waiting).unwrap();
            write.u32(numbers[1]).unwrap();
            write.bytes(&[1, 1]).unwrap();
            write.finish()
        };
        let sent = arguments([0, 1]);
        let moved = |bytes: &[u8], slot: fn(u32) -> Option<u32>| {
            Core::renumbered_arguments(bytes, &label, slot)
        };
        assert_eq!(moved(&sent, |n| Some(n + 1)), Some(arguments([1, 2])));
        // One argument has no number in the other plan, or two have the same.
        assert_eq!(moved(&sent, |n| (n == 0).then_some(0)), None);
        assert_eq!(moved(&sent, |_| Some(0)), None);
        // A message that ends too early or too late is no list of arguments.
        assert_eq!(moved(&sent[..sent.len() - 1], Some), None);
        assert_eq!(moved(&[&sent[..], &[0]].concat(), Some), None);
        // The handler gets the row only once the other event has run.
        let resolved = Core::resolved_arguments(&sent, &label, &NewRows::default());
        assert!(resolved.is_none());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_predicted_row_resolves_in_arguments_and_tab_values_together() {
        use commonfabric_core_exec::{Reference, RowKey, client::Creation};
        let label = commonfabric_core_kernel::LabelDictionary::new().public();
        let row = |id| RowKey {
            relation: RelationId(3),
            id: id_from_bytes(&[id; 32]),
        };
        let place = Some(Place::new([4; 32]));
        let cause = AllocationCause {
            event: vec![1],
            creation: Creation {
                site: SiteId([5; 32]),
                ordinal: 0,
                place,
            },
        };
        let causes = Causes::from([(row(6).id, cause)]);
        let slot = |relation, field| FieldUse {
            relation: RelationId(relation),
            field: FieldId(field),
        };
        let encode = |owner: RowKey| {
            let field = Datum::new(
                Value::Reference(Reference::Field {
                    row: owner.clone(),
                    field: FieldId(2),
                    writable: true,
                }),
                label.clone(),
            );
            let mut arguments = Writer::payload();
            output_record(&mut arguments, &[(0, field.clone())].into(), &causes).unwrap();
            let rows = vec![TabRow {
                id: row(9).id,
                fields: [(FieldId(1), field.clone())].into(),
            }];
            let values = TabValues {
                fields: [((owner, FieldId(7)), field)].into(),
                lists: [(RelationId(8), rows.clone())].into(),
                called: [([7; 32], [(RelationId(8), Some(rows))].into())].into(),
                given: [([7; 32], [slot(8, 1)].into())].into(),
                after: vec![],
            };
            (arguments.finish(), values)
        };
        let (arguments, mut values) = encode(row(6));
        let tab = tab_values(&values, &causes).unwrap();
        // Values can be added before the row has its identifier.
        let (unresolved, names) = Core::unresolved_tab_values(&tab, &label).unwrap();
        assert_eq!(names.len(), 1);
        assert_eq!(
            Core::encode_tab_values(&unresolved, &names),
            Some(tab.clone())
        );
        let mut rows = NewRows::default();
        assert_eq!(Core::resolve_rows(&arguments, &tab, &rows), None);
        rows.insert(
            &[1],
            vec![outcome::Minted {
                site: [5; 32],
                ordinal: 1,
                place,
                id: [10; 32],
            }],
        );
        let (stored, expected) = encode(row(10));
        let resolved = Core::resolve_rows(&arguments, &tab, &rows).unwrap();
        assert_eq!(resolved.0, stored);
        assert_eq!(
            Core::tab_values(&resolved.1, &label, &NewRows::default()),
            Some(expected)
        );

        // The two names now denote the same field. Neither value may win.
        values
            .fields
            .insert((row(10), FieldId(7)), Datum::new(Value::Null, label));
        let duplicate = tab_values(&values, &causes).unwrap();
        assert_eq!(Core::resolve_rows(&arguments, &duplicate, &rows), None);
    }

    #[test]
    fn outbound_provisional_owner_and_nested_reference_use_the_same_cause() {
        use commonfabric_core_exec::{Reference, RowKey, client::Creation};
        let provisional = [0x55; 32];
        let id = id_from_bytes(&provisional);
        let site = SiteId([0x77; 32]);
        let cause = AllocationCause {
            event: vec![0x44],
            creation: Creation {
                site,
                ordinal: 7,
                place: Some(Place::new([0xee; 32])),
            },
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
            spare_values: Default::default(),
            created_at: 1.,
            owning_row: Some(provisional),
            arguments: [(0, nested)].into(),
            dependencies: vec![vec![0x44]],
            provenance: Default::default(),
        };
        let bytes = event_message(&event).unwrap();
        assert_eq!(bytes, event_message(&event).unwrap());
        assert!(!bytes.windows(32).any(|bytes| bytes == provisional));
        let mut expected = vec![1, 0, 0, 0, 0x44];
        expected.extend(site.0);
        // The low bits hold the ordinal, and the place has the others.
        expected.extend([7, 0, 0, 0xee, 0xee, 0xee, 0xee, 0xee]);
        assert_eq!(
            bytes
                .windows(expected.len())
                .filter(|bytes| *bytes == expected)
                .count(),
            2
        );
    }

    #[test]
    fn the_lists_of_a_tab_follow_its_fields_in_an_event() {
        use commonfabric_core_exec::RowKey;
        let label = commonfabric_core_kernel::LabelDictionary::new().public();
        let row = |id: u8, fields: &[(u32, i64)]| TabRow {
            id: id_from_bytes(&[id; 32]),
            fields: fields
                .iter()
                .map(|&(field, n)| (FieldId(field), Datum::new(Value::Int(n), label.clone())))
                .collect(),
        };
        let own = RowKey {
            relation: RelationId(3),
            id: id_from_bytes(&[8; 32]),
        };
        let fields = SessionFields::from([(
            (own, FieldId(1)),
            Datum::new(Value::Bool(true), label.clone()),
        )]);
        let lists = TabLists::from([
            (RelationId(4), vec![]),
            (
                RelationId(5),
                vec![row(2, &[(0, 7), (6, 8)]), row(1, &[(0, 9)])],
            ),
        ]);
        let decode = |bytes: &[u8]| Core::tab_values(bytes, &label, &NewRows::default());
        for fields in [SessionFields::new(), fields] {
            let without = TabValues {
                fields: fields.clone(),
                ..Default::default()
            };
            let bytes = tab_values(&without, &Causes::new()).unwrap();
            assert_eq!(bytes, session_values(&fields, &Causes::new()).unwrap());
            assert_eq!(decode(&bytes), Some(without));

            // The last list has a name and no rows.
            let named = lists.iter().map(|(&id, rows)| (id, Some(rows.clone())));
            let named = named.chain([(RelationId(6), None)]).collect();
            let of_others = PlanTable::from([([7; 32], named)]);
            let field = |field| FieldUse {
                relation: RelationId(3),
                field: FieldId(field),
            };
            let given = PlanTable::from([
                ([6; 32], PlanSet::from([field(1), field(4)])),
                ([7; 32], PlanSet::from([field(2)])),
            ]);
            let row = RowKey {
                relation: RelationId(3),
                id: id_from_bytes(&[8; 32]),
            };
            let named = |event| Unanswered {
                event: vec![event; 24],
                fields: [(row.clone(), FieldId(1)), (row.clone(), FieldId(2))].into(),
                lists: [([7; 32], RelationId(5))].into(),
            };
            let after = vec![named(9), named(1)];
            for (lists, called, given, after) in [
                (lists.clone(), PlanTable::new(), PlanTable::new(), vec![]),
                (TabLists::new(), of_others.clone(), PlanTable::new(), vec![]),
                (lists.clone(), of_others.clone(), given.clone(), vec![]),
                (TabLists::new(), PlanTable::new(), given.clone(), vec![]),
                (
                    TabLists::new(),
                    PlanTable::new(),
                    PlanTable::new(),
                    after.clone(),
                ),
                (lists.clone(), of_others, given, after),
            ] {
                let values = TabValues {
                    fields: fields.clone(),
                    lists,
                    called,
                    given,
                    after,
                };
                let bytes = tab_values(&values, &Causes::new()).unwrap();
                assert_eq!(decode(&bytes), Some(values));
                assert_eq!(decode(&bytes[..bytes.len() - 1]), None);
                // A message that can have no list refuses one.
                let session = Core::session_inputs(&bytes, &label, &NewRows::default());
                assert_eq!(session, None);
            }
            // An event names an earlier one once.
            let twice = TabValues {
                after: vec![named(9), named(9)],
                ..Default::default()
            };
            assert_eq!(decode(&tab_values(&twice, &Causes::new()).unwrap()), None);
        }
    }

    #[test]
    fn t_conn_1_checks_the_envelope_before_advancing_delivery() {
        let mut core = Core::default();
        let mut unknown = *b"CRAB\x01\xfe\x03\0\0\0\x01\xff\x02";
        assert_eq!(core.deliver(&unknown), b"CRAB\x01\0");
        unknown[6..10].fill(255);
        assert_eq!(core.deliver(&unknown)[5], 1);

        // A reconnect has an empty body and consumes no delivery ordinal.
        assert_eq!(core.deliver(b"CRAB\x01\x47\x01\0\0\0\0")[5], 1);
        assert_eq!(core.deliver(b"CRAB\x01\x47\0\0\0\0"), b"CRAB\x01\0");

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

    fn refused_request(sub: u32, reason: u8, detail: &[u8]) -> Vec<u8> {
        let mut request = b"CRAB\x01\x06".to_vec();
        request.extend((21 + detail.len() as u32).to_le_bytes());
        request.extend(1u64.to_le_bytes());
        request.extend(sub.to_le_bytes());
        request.extend(1u32.to_le_bytes());
        request.push(reason);
        request.extend(detail);
        request.extend([0; 4]);
        request
    }

    /// A mounted view can be refused at a limit, or for a plan that the server
    /// cannot run. The host says which.
    #[test]
    fn accepts_each_refusal_reason() {
        let limit = [1, 0, 0, 0, 1, 0, 0, 0, 0];
        let retry = 250u32.to_le_bytes();
        for (sub, reason, detail) in [
            (7, 0, &[][..]),
            (7, 1, &retry),
            (0, 2, &[]),
            (7, 3, &[]),
            (7, 4, &limit),
            (7, 5, &[]),
            (7, 6, &[]),
            (7, 7, &[]),
        ] {
            let reply = Core::default().deliver(&refused_request(sub, reason, detail));
            assert_eq!(reply, b"CRAB\x01\0\x01\0\0\0\0\0\0\0\0\0\0\0");
        }
    }

    #[test]
    fn a_malformed_refusal_leaves_the_delivery_number_free() {
        let mut core = Core::default();
        // A busy reply carries its delay. A limit carries its kind and value.
        // The two missing-target codes belong to different requests.
        for (sub, code, detail) in [
            (7, 1, &[0; 3][..]),
            (7, 2, &[]),
            (0, 3, &[]),
            (7, 4, &[0; 8]),
        ] {
            let reply = core.deliver(&refused_request(sub, code, detail));
            assert_eq!(reply[5], 1, "subscription {sub}, reason {code}");
        }
        let mut missing = refused_request(7, 5, &[]);
        missing[22..26].fill(0);
        assert_eq!(core.deliver(&missing)[5], 1);
        assert_eq!(core.deliver(&refused_request(7, 5, &[]))[5], 0);
        // A reason that this build does not know is whole without a detail.
        assert_eq!(Core::default().deliver(&refused_request(7, 8, &[]))[5], 0);
    }

    #[test]
    fn a_refused_subscription_ends_once_with_its_id() {
        let mut core = Core::default();
        let request = [
            0x43, 0x52, 0x41, 0x42, 1, 6, 21, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 7, 0, 0, 0, 1, 0, 0,
            0, 0, 0, 0, 0, 0,
        ];
        assert_eq!(
            core.deliver(&request),
            b"CRAB\x01\0\x01\0\0\0\0\0\0\0\0\0\0\0"
        );
        let tick = b"CRAB\x01\0\0\0\0\0\0\0\0\0\0\0\0";
        assert_eq!(
            core.tick(tick),
            b"CRAB\x01\0\0\0\0\0\x01\0\0\0\x11\x07\0\0\0\xff\xff\xff\xff\xff\xff\xff\xff\0\0\0\0"
        );
        assert_eq!(core.deliver(&request)[5], 1);
        assert_eq!(
            core.tick(tick),
            b"CRAB\x01\0\0\0\0\0\0\0\0\0\xff\xff\xff\xff\xff\xff\xff\xff\0\0\0\0"
        );
    }

    #[test]
    fn t_conn_19_an_unknown_reason_refuses_only_its_subscription() {
        let refuse = |reason| {
            let mut core = Core::default();
            let mut request =
                *b"CRAB\x01\x06\x15\0\0\0\x01\0\0\0\0\0\0\0\x07\0\0\0\x01\0\0\0\0\0\0\0\0";
            request[26] = reason;
            let delivered = core.deliver(&request);
            (delivered, core.tick(b"CRAB\x01\0\0\0\0\0\0\0\0"))
        };
        let refused = refuse(0);
        assert_eq!(refused.0[5], 0);
        for unknown in [8, 200, 255] {
            assert_eq!(refuse(unknown), refused);
        }
        // This reason is for a request that names no subscription.
        assert_eq!(refuse(2).0[5], 1);
    }
}
