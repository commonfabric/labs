//! Detached ordered-row edits with explicit, distinct identities.

use std::collections::BTreeMap;

use crate::Fuel;

use super::{Data, Error, Result, VALUE_HEADER, elements, text};

fn field(row: &Data, name: &[u16], fuel: &mut Fuel) -> Result<usize> {
    let Data::Record(fields) = row else {
        return Err(Error::InvalidOperands);
    };
    fuel.charge(fields.len() as u64 * (name.len() as u64 * 2 + 1))?;
    fields
        .iter()
        .position(|(key, _)| key == name)
        .ok_or(Error::InvalidOperands)
}

fn row_id<'a>(row: &'a Data, name: &[u16], fuel: &mut Fuel) -> Result<&'a [u16]> {
    let field = field(row, name, fuel)?;
    let Data::Record(fields) = row else {
        unreachable!()
    };
    text(&fields[field].1)
}

fn charge_key(key: &[u16], fuel: &mut Fuel) -> Result<()> {
    Ok(fuel.charge(((key.len() * 2 + VALUE_HEADER) * 64) as u64)?)
}

pub(super) fn run(op: &str, args: Vec<Data>, fuel: &mut Fuel) -> Result<Data> {
    let mut args = args.into_iter();
    let (Some(identity), Some(Data::Array(mut rows))) = (args.next(), args.next()) else {
        return Err(Error::InvalidOperands);
    };
    let identity = text(&identity)?;
    let mut positions = BTreeMap::new();
    for (index, row) in rows.iter().enumerate() {
        let id = row_id(row, identity, fuel)?;
        charge_key(id, fuel)?;
        if id.is_empty() || positions.insert(id, index).is_some() {
            return Err(Error::InvalidOperands);
        }
    }
    let position = |id: &Data, fuel: &mut Fuel| -> Result<usize> {
        let id = text(id)?;
        charge_key(id, fuel)?;
        positions.get(id).copied().ok_or(Error::InvalidOperands)
    };
    match (op, args.len()) {
        ("push" | "insertBefore" | "insertAfter", count)
            if count == if op == "push" { 1 } else { 2 } =>
        {
            let row = args.next().unwrap();
            let id = row_id(&row, identity, fuel)?;
            charge_key(id, fuel)?;
            if id.is_empty() || positions.contains_key(id) {
                return Err(Error::InvalidOperands);
            }
            elements(rows.len() + 1)?;
            let index = match args.next() {
                None => rows.len(),
                Some(anchor) => position(&anchor, fuel)? + usize::from(op == "insertAfter"),
            };
            rows.insert(index, row);
        }
        ("remove", 1) => {
            rows.remove(position(&args.next().unwrap(), fuel)?);
        }
        ("moveBefore" | "moveAfter", 2) => {
            let row = args.next().unwrap();
            let anchor = args.next().unwrap();
            let index = position(&row, fuel)?;
            let anchor_index = position(&anchor, fuel)?;
            if index != anchor_index {
                let moved = rows.remove(index);
                let to = anchor_index - usize::from(index < anchor_index)
                    + usize::from(op == "moveAfter");
                rows.insert(to, moved);
            }
        }
        ("assign field", 3) => {
            let index = position(&args.next().unwrap(), fuel)?;
            let key = args.next().unwrap();
            let name = text(&key)?;
            if name == identity {
                return Err(Error::InvalidOperands);
            }
            let slot = field(&rows[index], name, fuel)?;
            let Data::Record(fields) = &mut rows[index] else {
                unreachable!()
            };
            fields[slot].1 = args.next().unwrap();
        }
        (
            "push" | "insertBefore" | "insertAfter" | "remove" | "moveBefore" | "moveAfter"
            | "assign field",
            _,
        ) => return Err(Error::InvalidOperands),
        _ => return Err(Error::UnknownOperation),
    }
    Ok(Data::Array(rows))
}
