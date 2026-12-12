//! CRAB v1 session messages and the browser export payloads.

use std::collections::{BTreeMap, BTreeSet};

use commonfabric_core_exec::{
    Datum, Refusal, Value,
    client::{
        Allocation, BrowserSession, BrowserSubscription, ConfirmedDelta, ConfirmedRow, Event,
        First, Frame, Gesture, Outcome, PlanBytes, RowEdit, Settlement,
    },
    subs::ViewWindow,
};
use commonfabric_core_ir::plan::*;
use commonfabric_core_store::{image, schema};

use crate::{
    Core, Error, Result, reply,
    wire::{self, Reader, Writer},
};

mod render;
pub(super) mod server;

const MAX_ITEMS: usize = 65_536;

impl Core {
    /// Applies a server message using the row-client CRAB envelope.
    pub fn deliver(&mut self, bytes: &[u8]) -> Vec<u8> {
        reply(self.deliver_message(bytes))
    }

    /// Resolves and runs one browser gesture.
    pub fn submit(&mut self, bytes: &[u8]) -> Vec<u8> {
        reply((|| {
            let mut read = Reader::new(bytes)?;
            let now_ms = time(&mut read)?;
            let gesture = Gesture {
                instance: render::read_instance(&mut read, 0)?,
                binding: read.u32()?,
                event_type: read_text(&mut read)?,
                handles: named_values(&mut read)?,
                payload: named_values(&mut read)?,
            };
            read.finish()?;
            self.browser
                .submit_with(gesture, now_ms, |result| {
                    encode_reply(|| {
                        let mut output = Writer::success();
                        render::batch(&mut output, &result.render)?;
                        output.byte(u8::from(result.event.is_some()))?;
                        if let Some(event) = result.event {
                            output.u32(event.subscription)?;
                            blob_out(&mut output, &event_message(&event)?)?;
                        }
                        Ok(output)
                    })
                })
                .map_err(refusal)
        })())
    }

    /// Flushes the browser's staged changes for the next frame.
    pub fn tick(&mut self, bytes: &[u8]) -> Vec<u8> {
        reply((|| {
            let mut read = Reader::new(bytes)?;
            let now_ms = time(&mut read)?;
            read.finish()?;
            self.browser
                .tick_with(now_ms, |batch| {
                    encode_reply(|| {
                        let mut output = Writer::success();
                        render::batch(&mut output, &batch)?;
                        Ok(output)
                    })
                })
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
            render::batch(&mut output, &batch)?;
            Ok(output)
        })())
    }

    fn deliver_message(&mut self, bytes: &[u8]) -> Result<Writer> {
        let mut read = Reader::new(bytes)?;
        let tag = read.byte()?;
        let sequence = read.u64()?;
        if sequence == 0 {
            return Err(Error::Arguments);
        }
        match tag {
            4 => {
                let id = read.u32()?;
                if read.u32()? == 0 {
                    return Err(Error::Arguments);
                }
                let (space_position, user_position) = positions(&mut read)?;
                let plans = plans(blob(&mut read)?)?;
                let mut metadata = Reader::payload(blob(&mut read)?);
                let label_bytes = blob(&mut read)?;
                let mut rows = first_rows(blob(&mut read)?)?;
                rows.extend(first_rows(blob(&mut read)?)?);
                let _changes = optional_blob(&mut read)?;
                read.finish()?;
                let session = BrowserSession {
                    id: identifier(&mut metadata)?.to_vec(),
                    principal: String::from_utf16(&read_text(&mut metadata)?.to_utf16())
                        .map_err(|_| Error::Encoding)?,
                };
                let space = identifier(&mut metadata)?.to_vec();
                let instance = identifier(&mut metadata)?.to_vec();
                let plan = PlanHash(metadata.fixed()?);
                let view = ViewId(metadata.u32()?);
                let params = list(&mut metadata, |read| literal(read, 0))?;
                let after = optional(&mut metadata, |read| read.fixed::<32>())?;
                let count = optional(&mut metadata, |read| read.u32())?;
                metadata.finish()?;
                let after = after.as_ref().map(id_from_bytes);
                self.browser
                    .first_with_labels(
                        First {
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
                        },
                        labels(label_bytes)?,
                    )
                    .map_err(refusal)?;
            }
            5 => {
                let plans = plans(blob(&mut read)?)?;
                let _identifiers = blob(&mut read)?;
                let label_bytes = blob(&mut read)?;
                let deltas = list(&mut read, |read| {
                    let subscription = read.u32()?;
                    let _request = read.u32()?;
                    let (space_position, user_position) = positions(read)?;
                    let bytes = blob(read)?;
                    let edits = if bytes.is_empty() {
                        Vec::new()
                    } else {
                        let mut data = Reader::payload(bytes);
                        let edits = list(&mut data, |read| match read.byte()? {
                            0 => Ok(RowEdit::Put(Box::new(row(read)?))),
                            1 => Ok(RowEdit::Remove {
                                relation: RelationId(read.u32()?),
                                id: read.fixed()?,
                            }),
                            _ => Err(Error::Encoding),
                        })?;
                        data.finish()?;
                        edits
                    };
                    Ok(ConfirmedDelta {
                        subscription,
                        space_position,
                        user_position,
                        edits,
                    })
                })?;
                if deltas
                    .iter()
                    .map(|delta| delta.subscription)
                    .collect::<BTreeSet<_>>()
                    .len()
                    != deltas.len()
                {
                    return Err(Error::Encoding);
                }
                let settlements = list(&mut read, |read| {
                    let id = identifier(read)?.to_vec();
                    let mut allocations = Vec::new();
                    let outcome = match read.byte()? {
                        0 => {
                            let bytes = blob(read)?;
                            if !bytes.is_empty() {
                                let mut reader = Reader::payload(bytes);
                                allocations = list(&mut reader, |read| {
                                    Ok(Allocation {
                                        provisional: read.fixed()?,
                                        confirmed: read.fixed()?,
                                    })
                                })?;
                                reader.finish()?;
                            }
                            Outcome::Committed
                        }
                        1 => {
                            let _reason = read.text_bytes()?;
                            Outcome::Refused
                        }
                        2 => Outcome::Fault,
                        3 => {
                            read.u32()?;
                            Outcome::Busy
                        }
                        4 => Outcome::PlanChanged,
                        _ => return Err(Error::Encoding),
                    };
                    Ok(Settlement {
                        id,
                        outcome,
                        allocations,
                    })
                })?;
                read.finish()?;
                self.browser
                    .frame_with_labels(
                        Frame {
                            sequence,
                            plans,
                            deltas,
                            settlements,
                        },
                        labels(label_bytes)?,
                    )
                    .map_err(refusal)?;
            }
            6 => {
                let sub = read.u32()?;
                if read.u32()? == 0 {
                    return Err(Error::Arguments);
                }
                let busy = boolean(&mut read)?;
                if busy {
                    read.u32()?;
                }
                read.finish()?;
                self.browser.refusal(sequence, sub, busy).map_err(refusal)?;
            }
            7 => {
                let sub = read.u32()?;
                let mut hole = Reader::payload(blob(&mut read)?);
                let instance = render::read_instance(&mut hole, 0)?;
                let id = HoleId(hole.u32()?);
                hole.finish()?;
                let text = read_text(&mut read)?;
                read.finish()?;
                self.browser
                    .stream(sequence, sub, instance, id, text)
                    .map_err(refusal)?;
            }
            _ => return Err(Error::Encoding),
        }
        let hashes: Vec<_> = self.browser.held_plan_hashes().collect();
        let mut output = Writer::success();
        output.len(hashes.len())?;
        for hash in hashes {
            output.bytes(&hash.0)?;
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

fn optional_blob<'a>(read: &mut Reader<'a>) -> Result<Option<&'a [u8]>> {
    boolean(read)?.then(|| blob(read)).transpose()
}

fn positions(read: &mut Reader<'_>) -> Result<(u64, Option<u64>)> {
    Ok((read.u64()?, optional(read, |read| read.u64())?))
}

fn identifier<'a>(read: &mut Reader<'a>) -> Result<&'a [u8]> {
    let count = read.count(4096, 1)?;
    if count == 0 {
        return Err(Error::Encoding);
    }
    read.take(count)
}

fn id_from_bytes(bytes: &[u8; 32]) -> commonfabric_core_ir::identity::Id {
    use std::fmt::Write;
    let mut text = String::from("cfrow1:");
    for byte in bytes {
        write!(text, "{byte:02x}").expect("string write");
    }
    text.parse().expect("canonical identifier")
}

fn list<T>(
    read: &mut Reader<'_>,
    mut f: impl FnMut(&mut Reader<'_>) -> Result<T>,
) -> Result<Vec<T>> {
    let count = read.count(MAX_ITEMS, 1)?;
    (0..count).map(|_| f(read)).collect()
}

fn blob<'a>(read: &mut Reader<'a>) -> Result<&'a [u8]> {
    let count = read.u32()?;
    read.take(count as usize)
}

fn blob_out(write: &mut Writer, bytes: &[u8]) -> Result<()> {
    write.len(bytes.len())?;
    write.bytes(bytes)
}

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
    if result
        .iter()
        .map(|entry| entry.hash)
        .collect::<BTreeSet<_>>()
        .len()
        != result.len()
    {
        return Err(Error::Encoding);
    }
    read.finish()?;
    Ok(result)
}

fn labels(bytes: &[u8]) -> Result<Vec<(u32, commonfabric_core_kernel::Label)>> {
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    let mut read = Reader::payload(bytes);
    let result = list(&mut read, |read| Ok((read.u32()?, read.policy()?.0)))?;
    read.finish()?;
    Ok(result)
}

fn first_rows(bytes: &[u8]) -> Result<Vec<ConfirmedRow>> {
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    let mut read = Reader::payload(bytes);
    let result = list(&mut read, row)?;
    read.finish()?;
    Ok(result)
}

fn row(read: &mut Reader<'_>) -> Result<ConfirmedRow> {
    let relation = RelationId(read.u32()?);
    let id = read.fixed()?;
    let version = read.u64()?.try_into().map_err(|_| Error::Arguments)?;
    let existence = read.u32()?;
    let occurrence = optional(read, |read| read.u64())?.map(|value| value.to_be_bytes().to_vec());
    let mut fields = BTreeMap::new();
    let mut field_labels = BTreeMap::new();
    for (field, label, value) in list(read, |read| {
        Ok((
            read.u32()?,
            read.u32()?,
            optional(read, |read| stored(read, 0))?,
        ))
    })? {
        if field_labels.insert(field, label).is_some() {
            return Err(Error::Encoding);
        }
        if let Some(value) = value {
            fields.insert(field, value);
        }
    }
    Ok(ConfirmedRow {
        relation,
        row: image::Row {
            id,
            version,
            occurrence,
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

fn stored(read: &mut Reader<'_>, depth: usize) -> Result<schema::Value> {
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
        12 => S::Vector(list(read, |read| read.u32())?),
        13 => S::Opaque(blob(read)?.to_vec()),
        _ => return Err(Error::Encoding),
    })
}

fn named_values(read: &mut Reader<'_>) -> Result<BTreeMap<Text, Literal>> {
    let mut values = BTreeMap::new();
    for (key, value) in list(read, |read| Ok((read_text(read)?, literal(read, 0)?)))? {
        if values.insert(key, value).is_some() {
            return Err(Error::Encoding);
        }
    }
    Ok(values)
}

fn literal(read: &mut Reader<'_>, depth: usize) -> Result<Literal> {
    if depth >= 32 {
        return Err(Error::Limit);
    }
    Ok(match read.byte()? {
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

fn event_message(event: &Event) -> Result<Vec<u8>> {
    let mut output = Writer::frame();
    output.byte(3)?;
    blob_out(&mut output, &event.id)?;
    blob_out(&mut output, &event.space)?;
    blob_out(&mut output, &event.instance)?;
    output.u32(event.verb.0)?;
    output.u64(event.created_at.to_bits())?;
    output.byte(u8::from(event.owning_row.is_some()))?;
    if let Some(row) = event.owning_row {
        blob_out(&mut output, &row)?;
    }
    let mut args = Writer::payload();
    output_record(&mut args, &event.arguments)?;
    blob_out(&mut output, &args.finish())?;
    output.u32(0)?; // Session values.
    output.len(event.dependencies.len())?;
    for dependency in &event.dependencies {
        blob_out(&mut output, dependency)?;
    }
    output.byte(0)?; // Evidence.
    Ok(output.finish())
}

fn output_record(write: &mut Writer, fields: &BTreeMap<u32, Datum>) -> Result<()> {
    write.len(fields.len())?;
    for (field, value) in fields {
        write.u32(*field)?;
        output_value(write, &value.value, 0)?;
    }
    Ok(())
}

fn output_value(write: &mut Writer, value: &Value, depth: usize) -> Result<()> {
    use Value::*;
    if depth >= 32 {
        return Err(Error::Limit);
    }
    let tag = match value {
        Undefined => 0,
        Bool(_) => 1,
        Int(_) => 2,
        Number(_) => 3,
        Text(_) | Principal(_) => 4,
        Bytes(_) | Opaque(_) => 5,
        Null => 6,
        Enum(_) => 7,
        Array(_) | Set(_) => 8,
        Record(_) => 9,
        Reference(commonfabric_core_exec::Reference::Row(row)) => {
            write.byte(10)?;
            write.u32(row.relation.0)?;
            return write.bytes(row.id.as_bytes());
        }
        Some(datum) => return output_value(write, &datum.value, depth + 1),
        Object(_) => 11,
        Union { .. } => 12,
        Decimal { .. } => 13,
        Time(_) => 14,
        Date(_) => 15,
        Map(_) => 16,
        Vector { .. } => 17,
        Reason(_) => 18,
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
            write.len(values.len())?;
            for value in values {
                output_value(write, &value.value, depth + 1)?;
            }
            Ok(())
        }
        Record(fields) => {
            write.len(fields.len())?;
            for (field, value) in fields {
                write.u32(*field)?;
                output_value(write, &value.value, depth + 1)?;
            }
            Ok(())
        }
        Object(fields) => {
            write.len(fields.len())?;
            for (name, value) in fields {
                write.text(&name.to_utf16())?;
                output_value(write, &value.value, depth + 1)?;
            }
            Ok(())
        }
        Union { tag, payload } => {
            write.u32(*tag)?;
            output_value(write, &payload.value, depth + 1)
        }
        Decimal { coefficient, scale } => {
            write.bytes(&coefficient.to_le_bytes())?;
            write.u32(*scale)
        }
        Time(value) | Date(value) => write.bytes(&value.to_le_bytes()),
        Map(entries) => {
            write.len(entries.len())?;
            for (key, value) in entries {
                output_value(write, &key.value, depth + 1)?;
                output_value(write, &value.value, depth + 1)?;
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
            write.len(components.len())?;
            for component in components {
                write.u32(component.bits())?;
            }
            Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emits_the_row_client_event_vector() {
        let bytes = event_message(&Event {
            subscription: 42,
            id: vec![0xaa],
            space: vec![0xbb],
            instance: vec![0xcc],
            verb: VerbId(9),
            created_at: 123.5,
            owning_row: None,
            arguments: BTreeMap::new(),
            dependencies: vec![vec![0xdd]],
        })
        .unwrap();
        let expected = [
            0x43, 0x52, 0x41, 0x42, 1, 3, 1, 0, 0, 0, 0xaa, 1, 0, 0, 0, 0xbb, 1, 0, 0, 0, 0xcc, 9,
            0, 0, 0, 0, 0, 0, 0, 0, 0xe0, 0x5e, 0x40, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0,
            0, 0, 1, 0, 0, 0, 0xdd, 0,
        ];
        assert_eq!(bytes, expected);
    }

    #[test]
    fn accepts_a_row_client_refusal_and_releases_once() {
        let mut core = Core::default();
        let request = [
            0x43, 0x52, 0x41, 0x42, 1, 6, 1, 0, 0, 0, 0, 0, 0, 0, 7, 0, 0, 0, 1, 0, 0, 0, 0,
        ];
        assert_eq!(core.deliver(&request), b"CRAB\x01\0\0\0\0\0");
        let tick = b"CRAB\x01\0\0\0\0\0\0\0\0";
        assert_eq!(core.tick(tick), b"CRAB\x01\0\0\0\0\0\x01\0\0\0\x08\0");
        assert_eq!(core.deliver(&request), b"CRAB\x01\0\0\0\0\0");
        assert_eq!(core.tick(tick), b"CRAB\x01\0\0\0\0\0\0\0\0\0");
    }
}
