//! Encodes view edits inside the subscription's opaque row payload.

use super::*;
use commonfabric_core_exec::client::views::{Changes, Edit, Field};
use commonfabric_core_kernel::Label;

pub(super) fn write(out: &mut Writer, views: &Changes) -> Result<()> {
    let mut classes = Vec::new();
    let mut label = |out: &mut Writer, value: &Label| {
        if let Some(index) = classes.iter().position(|l| l == value) {
            return out.u32(index as u32);
        }
        count(out, classes.len())?;
        classes.push(value.clone());
        evidence::encode(out, value)
    };
    count(out, views.len())?;
    for ((view, slot), edits) in views {
        out.u32(view.0)?;
        out.u32(*slot)?;
        count(out, edits.len())?;
        for edit in edits {
            match edit {
                Edit::Existence(v) => {
                    out.byte(3)?;
                    label(out, v)?;
                }
                Edit::Remove(id) => {
                    out.byte(0)?;
                    out.bytes(id.as_bytes())?;
                }
                Edit::Place { id, at } => {
                    out.byte(1)?;
                    out.bytes(id.as_bytes())?;
                    out.u32(*at)?;
                }
                Edit::Update {
                    support,
                    id,
                    label: row,
                    fields,
                } => {
                    out.byte(if support.is_some() { 4 } else { 2 })?;
                    out.bytes(id.as_bytes())?;
                    if let Some(relation) = support {
                        out.u32(relation.0)?;
                    }
                    out.byte(u8::from(row.is_some()))?;
                    if let Some(v) = row {
                        label(out, v)?;
                    }
                    count(out, fields.len())?;
                    for (id, field) in fields {
                        out.u32(*id)?;
                        out.byte(u8::from(field.is_some()))?;
                        if let Some(field) = field {
                            out.byte(u8::from(field.wrapped))?;
                            server::optional_value(out, field.value.as_ref(), 0)?;
                            count(out, field.labels.len())?;
                            for v in &field.labels {
                                label(out, v)?;
                            }
                            count(out, field.references.len())?;
                            for (id, r) in &field.references {
                                out.bytes(id)?;
                                out.u32(r.0)?;
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

pub(super) fn read(input: &mut Reader) -> Result<Changes> {
    let mut classes = Vec::<Label>::new();
    let mut label = |input: &mut Reader| {
        let index = input.u32()? as usize;
        if index == classes.len() && index <= MAX_ITEMS {
            classes.push(evidence::decode(input)?);
        }
        classes.get(index).cloned().ok_or(Error::Encoding)
    };
    table(input, 12, |input| {
        let view = (ViewId(input.u32()?), input.u32()?);
        let edits = list(input, |r| {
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
                            let references = list(r, |r| Ok((r.fixed()?, RelationId(r.u32()?))))?
                                .into_iter()
                                .collect();
                            Ok(Field {
                                wrapped,
                                value,
                                labels,
                                references,
                            })
                        })?;
                        Ok((key, value))
                    })?;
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
