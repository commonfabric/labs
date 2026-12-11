//! Detached ordered-row edits with explicit, distinct identities.

use std::collections::BTreeSet;

use crate::Fuel;

use super::{Data, Error, Result, elements, scalar_equal, text};

fn field(row: &Data, name: &[u16]) -> Result<usize> {
    let Data::Record(fields) = row else {
        return Err(Error::InvalidOperands);
    };
    fields
        .iter()
        .position(|(key, _)| key == name)
        .ok_or(Error::InvalidOperands)
}

fn row_id<'a>(row: &'a Data, name: &[u16]) -> Result<&'a Data> {
    let field = field(row, name)?;
    let Data::Record(fields) = row else {
        unreachable!()
    };
    let id = &fields[field].1;
    text(id)?;
    Ok(id)
}

pub(super) fn run(op: &str, args: Vec<Data>, fuel: &mut Fuel) -> Result<Data> {
    let mut args = args.into_iter();
    let (Some(identity), Some(Data::Array(mut rows))) = (args.next(), args.next()) else {
        return Err(Error::InvalidOperands);
    };
    let identity = text(&identity)?;
    let mut seen = BTreeSet::new();
    for row in &rows {
        let id = text(row_id(row, identity)?)?;
        fuel.charge(((id.len() * 2 + 32) * 64) as u64)?;
        if id.is_empty() || !seen.insert(id) {
            return Err(Error::InvalidOperands);
        }
    }
    let position = |rows: &[Data], id: &Data| -> Result<usize> {
        text(id)?;
        rows.iter()
            .position(|row| row_id(row, identity).is_ok_and(|key| scalar_equal(key, id, false)))
            .ok_or(Error::InvalidOperands)
    };
    match (op, args.len()) {
        ("push" | "insertBefore" | "insertAfter", count)
            if count == if op == "push" { 1 } else { 2 } =>
        {
            let row = args.next().unwrap();
            let id = text(row_id(&row, identity)?)?;
            if id.is_empty() || seen.contains(id) {
                return Err(Error::InvalidOperands);
            }
            elements(rows.len() + 1)?;
            let index = match args.next() {
                None => rows.len(),
                Some(anchor) => position(&rows, &anchor)? + usize::from(op == "insertAfter"),
            };
            rows.insert(index, row);
        }
        ("remove", 1) => {
            rows.remove(position(&rows, &args.next().unwrap())?);
        }
        ("moveBefore" | "moveAfter", 2) => {
            let row = args.next().unwrap();
            let anchor = args.next().unwrap();
            let index = position(&rows, &row)?;
            let anchor_index = position(&rows, &anchor)?;
            if index != anchor_index {
                let moved = rows.remove(index);
                let to = anchor_index - usize::from(index < anchor_index)
                    + usize::from(op == "moveAfter");
                rows.insert(to, moved);
            }
        }
        ("assign field", 3) => {
            let index = position(&rows, &args.next().unwrap())?;
            let key = args.next().unwrap();
            let name = text(&key)?;
            if name == identity {
                return Err(Error::InvalidOperands);
            }
            let slot = field(&rows[index], name)?;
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
