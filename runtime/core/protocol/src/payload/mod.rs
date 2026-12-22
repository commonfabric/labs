//! Shared client payload codecs, including view edits and labeled values.
use crate::{
    Error, MAX_IDENTIFIER_BYTES, Result,
    wire::{self, Reader, Writer},
};
use commonfabric_core_ir::plan::*;
use commonfabric_core_store::schema;
use std::{borrow::Cow, cell::RefCell, collections::BTreeMap, ops::Range};
pub mod evidence;
pub mod outcome;
pub mod server;
#[cfg(feature = "tooling")]
pub mod source;

pub const MAX_ITEMS: usize = 65_536;

/// A count outside the policy limit introduces row bindings before browser policies.
pub const MIXED_FRAME: [u8; 4] = u32::MAX.to_le_bytes();
pub const ROW_BINDING_BYTES: usize = 4 + 32 + 32 + 4 + 1;

/// The public interface and window bound to one exported projection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RowBinding {
    pub instance: [u8; 32],
    pub plan_hash: PlanHash,
    pub view: u32,
    pub has_more: bool,
}

impl RowBinding {
    /// Reads one fixed-width record from a flat or counted binding block.
    pub fn read(read: &mut Reader<'_>) -> Result<(u32, Self)> {
        Ok((
            read.u32()?,
            Self {
                instance: read.fixed()?,
                plan_hash: PlanHash(read.fixed()?),
                view: read.u32()?,
                has_more: boolean(read)?,
            },
        ))
    }
}

pub fn count(write: &mut Writer, n: usize) -> Result<()> {
    if n > MAX_ITEMS {
        return Err(Error::Limit);
    }
    write.len(n)
}

pub fn boolean(read: &mut Reader<'_>) -> Result<bool> {
    match read.byte()? {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(Error::Encoding),
    }
}

pub fn optional<T>(
    read: &mut Reader<'_>,
    f: impl FnOnce(&mut Reader<'_>) -> Result<T>,
) -> Result<Option<T>> {
    boolean(read)?.then(|| f(read)).transpose()
}

#[cfg_attr(target_arch = "wasm32", inline(never))]
pub fn optional_blob<'a>(read: &mut Reader<'a>) -> Result<Option<&'a [u8]>> {
    boolean(read)?.then(|| blob(read)).transpose()
}

#[cfg_attr(target_arch = "wasm32", inline(never))]
pub fn positions(read: &mut Reader<'_>) -> Result<(u64, Option<u64>)> {
    Ok((read.u64()?, optional(read, |read| read.u64())?))
}

#[cfg_attr(target_arch = "wasm32", inline(never))]
pub fn identifier<'a>(read: &mut Reader<'a>) -> Result<&'a [u8]> {
    let count = read.count(MAX_IDENTIFIER_BYTES, 1)?;
    if count == 0 {
        return Err(Error::Encoding);
    }
    read.take(count)
}

pub fn id_from_bytes(bytes: &[u8; 32]) -> commonfabric_core_ir::identity::Id {
    commonfabric_core_ir::identity::Id::from_bytes(*bytes)
}

pub fn list<T>(
    read: &mut Reader<'_>,
    entry: impl FnMut(&mut Reader<'_>) -> Result<T>,
) -> Result<Vec<T>> {
    entries(read, 1, entry)
}

/// Grows with successfully decoded entries, keeping the input bounds check
/// ahead of allocation even when the count covers variable-length values.
pub fn entries<T>(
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
        pub fn unique<K: Ord, V>(pairs: Vec<(K, V)>) -> Result<PlanTable<K, V>> {
            PlanMap::from_unique(pairs).ok_or(Error::Encoding)
        }
    }
    full {
        pub fn unique<K: Ord, V>(pairs: Vec<(K, V)>) -> Result<PlanTable<K, V>> {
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
pub fn unique_keys<K: Ord>(keys: impl Iterator<Item = K>) -> Result<()> {
    let mut keys: Vec<_> = keys.collect();
    commonfabric_core_oplib::collections::sort_unique_by(&mut keys, Ord::cmp)
        .then_some(())
        .ok_or(Error::Encoding)
}

pub fn table<K: Ord, V>(
    read: &mut Reader<'_>,
    min_bytes: usize,
    entry: impl FnMut(&mut Reader<'_>) -> Result<(K, V)>,
) -> Result<PlanTable<K, V>> {
    unique(entries(read, min_bytes, entry)?)
}

#[cfg_attr(target_arch = "wasm32", inline(never))]
pub fn blob<'a>(read: &mut Reader<'a>) -> Result<&'a [u8]> {
    let count = read.u32()?;
    read.take(count as usize)
}

pub fn blob_out(write: &mut Writer, bytes: &[u8]) -> Result<()> {
    write.len(bytes.len())?;
    write.bytes(bytes)
}

#[cfg_attr(target_arch = "wasm32", inline(never))]
pub fn read_text(read: &mut Reader<'_>) -> Result<Text> {
    Ok(Text::from_utf16(&wire::text(read.text_bytes()?)))
}

/// Reads the single wire representation of each plan number.
pub fn read_number(read: &mut Reader<'_>) -> Result<Number> {
    let bits = read.u64()?;
    let number = Number::new(f64::from_bits(bits));
    if number.bits() != bits {
        return Err(Error::Encoding);
    }
    Ok(number)
}

pub fn read_file(read: &mut Reader<'_>) -> Result<schema::BlobRef> {
    let space = read.fixed()?;
    let hash = read.fixed()?;
    let size = read.u64()?;
    let media = blob(read)?;
    if media.is_empty() || media.len() > 255 || !media.is_ascii() {
        return Err(Error::Encoding);
    }
    Ok(schema::BlobRef {
        space,
        hash,
        size,
        upload: None,
        media_type: String::from_utf8(media.to_vec()).map_err(|_| Error::Encoding)?,
    })
}

pub fn write_file(write: &mut Writer, file: &schema::BlobRef) -> Result<()> {
    write.bytes(&file.space)?;
    write.bytes(&file.hash)?;
    write.u64(file.size)?;
    blob_out(write, file.media_type.as_bytes())
}

pub fn stored(read: &mut Reader<'_>, depth: usize) -> Result<schema::Value> {
    if depth >= 32 {
        return Err(Error::Limit);
    }
    use schema::Value as S;
    Ok(match read.byte()? {
        0 => S::Unit,
        1 => S::Bool(boolean(read)?),
        2 => S::Int(i64::from_le_bytes(read.fixed()?)),
        3 => S::Number(read_number(read)?.bits()),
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
        14 => S::Blob(Box::new(read_file(read)?)),
        _ => return Err(Error::Encoding),
    })
}

pub fn read_cause(read: &mut Reader) -> Result<schema::projection::AllocationCause> {
    Ok(schema::projection::AllocationCause {
        event: identifier(read)?.to_vec(),
        site: SiteId(read.fixed()?),
        ordinal: read.u64()?,
    })
}

/// Decodes a provisional owning row using the same cause as a row argument.
pub fn allocation_cause(bytes: &[u8]) -> Option<schema::projection::AllocationCause> {
    let mut read = Reader::payload(bytes);
    let cause = read_cause(&mut read).ok()?;
    read.finish().ok()?;
    Some(cause)
}

use commonfabric_core_kernel::Label;
pub use schema::projection::Edit;

pub use schema::projection::Field;
pub type Changes<F> = PlanTable<(ViewId, u32), Vec<Edit<F>>>;
pub fn read_edits<F: From<Field>>(input: &mut Reader) -> Result<Changes<F>> {
    read_edits_with(input, None, |_, _| Ok(()))
}

/// Decodes edits, defining each label at its first use. With `defined` the
/// input holds only indexes into that list. Calls `part` with the range of
/// each label and its class, and of each complete update with no class.
/// Ranges start at the first byte of the edit list.
pub(crate) fn read_edits_with<F: From<Field>>(
    input: &mut Reader,
    defined: Option<&[Label]>,
    part: impl FnMut(Range<usize>, Option<usize>) -> Result<()>,
) -> Result<Changes<F>> {
    let len = input.remaining().len();
    let part = RefCell::new(part);
    let mut classes = Cow::Borrowed(defined.unwrap_or_default());
    let mut seen = std::collections::BTreeSet::new();
    let mut label = |input: &mut Reader| {
        let start = len - input.remaining().len();
        let index = input.u32()? as usize;
        if index == classes.len() && defined.is_none() {
            if index >= MAX_ITEMS {
                return Err(Error::Limit);
            }
            let value: Label = evidence::decode(input)?;
            if !seen.insert(value.clone()) {
                return Err(Error::Encoding);
            }
            classes.to_mut().push(value);
        }
        let value = classes.get(index).cloned().ok_or(Error::Encoding)?;
        part.borrow_mut()(start..len - input.remaining().len(), Some(index))?;
        Ok(value)
    };
    table(input, 12, |input| {
        let view = (ViewId(input.u32()?), input.u32()?);
        let edits = list(input, |r| {
            let start = len - r.remaining().len();
            let tag = r.byte()?;
            if tag == 3 {
                return Ok(Edit::Existence(label(r)?));
            }
            let id = id_from_bytes(&r.fixed()?);
            Ok(match tag {
                0 => Edit::Remove(id),
                1 => Edit::Place { id, at: r.u32()? },
                2 | 4 => {
                    let support = if tag == 4 {
                        Some(RelationId(r.u32()?))
                    } else {
                        None
                    };
                    let row = optional(r, &mut label)?;
                    let fields = table(r, 5, |r| {
                        let key = r.u32()?;
                        let value = optional(r, |r| {
                            let wrapped = match r.byte()? {
                                0 => false,
                                1 => true,
                                _ => return Err(Error::Encoding),
                            };
                            let value = optional(r, |r| stored(r, 0))?;
                            let labels = list(r, &mut label)?;
                            let mut previous = None;
                            let references = table(r, 36, |r| {
                                let id = r.fixed::<32>()?;
                                if previous.is_some_and(|last| last >= id) {
                                    return Err(Error::Encoding);
                                }
                                previous = Some(id);
                                Ok((id, RelationId(r.u32()?)))
                            })?;
                            Ok(F::from(Field {
                                wrapped,
                                value,
                                labels,
                                references,
                            }))
                        })?;
                        Ok((key, value))
                    })?;
                    part.borrow_mut()(start..len - r.remaining().len(), None)?;
                    Edit::Update {
                        support,
                        id,
                        label: row,
                        fields,
                    }
                }
                _ => return Err(Error::Encoding),
            })
        })?;
        Ok((view, edits))
    })
}
/// The client projection excludes the browser's prediction rows.
#[cfg(all(feature = "tooling", not(target_arch = "wasm32")))]
pub fn decode_projection(bytes: &[u8], delta: bool) -> Option<Changes<Field>> {
    decode_projection_as(bytes, delta)
}
pub fn decode_projection_as<F: From<Field>>(bytes: &[u8], delta: bool) -> Option<Changes<F>> {
    if bytes.is_empty() {
        return Some(Default::default());
    }
    let mut input = Reader::payload(bytes);
    if input.u32().ok()? != u32::from(delta) || (delta && input.byte().ok()? != 3) {
        return None;
    }
    let changes = read_edits(&mut input).ok()?;
    input.finish().ok()?;
    Some(changes)
}
