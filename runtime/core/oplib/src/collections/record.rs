//! Ordered own-property access and enumeration without prototype behavior.

use crate::{Fuel, value::ScalarValue};

use super::{Data, Error, Positions, Result, UNDEFINED, VALUE_HEADER, bytes_add, elements, text};

pub(super) type Fields = Vec<(Vec<u16>, Data)>;

pub(super) fn array_index(key: &[u16]) -> Option<u32> {
    if key.is_empty() || key.len() > 10 || key[0] == u16::from(b'0') && key.len() > 1 {
        return None;
    }
    let index = key.iter().try_fold(0_u32, |index, &unit| {
        let digit = unit
            .checked_sub(u16::from(b'0'))
            .filter(|&digit| digit < 10)?;
        index.checked_mul(10)?.checked_add(u32::from(digit))
    })?;
    (index < u32::MAX).then_some(index)
}

pub(super) fn enumerate(fields: &mut Fields, fuel: &mut Fuel) -> Result<()> {
    fuel.charge((fields.len() * 256) as u64)?;
    order(fields);
    Ok(())
}

/// Puts the fields in the order in which JavaScript enumerates them.
pub(super) fn order<T>(fields: &mut [(Vec<u16>, T)]) {
    super::stable_sort_by(fields, |(a, _), (b, _)| {
        array_index(a)
            .unwrap_or(u32::MAX)
            .cmp(&array_index(b).unwrap_or(u32::MAX))
    });
}

pub(super) fn run(op: &str, args: Vec<Data>, fuel: &mut Fuel) -> Result<Data> {
    let mut args = args.into_iter();
    let Some(Data::Record(mut fields)) = args.next() else {
        return Err(Error::InvalidOperands);
    };
    Ok(match (op, args.len()) {
        ("literal" | "spread", 0) => {
            enumerate(&mut fields, fuel)?;
            Data::Record(fields)
        }
        ("read" | "destructure", 1) => {
            let key = args.next().unwrap();
            let name = text(&key)?;
            fuel.charge(fields.len() as u64 * key.weight()? as u64)?;
            let value = fields
                .iter()
                .position(|(candidate, _)| candidate == name)
                .map_or(UNDEFINED, |index| fields.remove(index).1);
            if op == "read" {
                value
            } else {
                enumerate(&mut fields, fuel)?;
                super::record([("value", value), ("rest", Data::Record(fields))])
            }
        }
        ("Object.keys" | "Object.values" | "Object.entries", 0) => {
            enumerate(&mut fields, fuel)?;
            if op == "Object.entries" {
                let weight = fields
                    .iter()
                    .try_fold(VALUE_HEADER, |weight, (name, value)| {
                        bytes_add(bytes_add(weight, name.len() * 2)?, value.weight()?)
                    })?;
                let expansion = fields.len() * 2 * VALUE_HEADER;
                bytes_add(weight, expansion)?;
                fuel.charge(expansion as u64)?;
            }
            Data::Array(
                fields
                    .into_iter()
                    .map(|(key, value)| {
                        let name = Data::Scalar(ScalarValue::String(key));
                        match op {
                            "Object.keys" => name,
                            "Object.values" => value,
                            _ => Data::Array(vec![name, value]),
                        }
                    })
                    .collect(),
            )
        }
        ("Object.assign", _) => {
            let mut index = Positions::new();
            for (at, (key, _)) in fields.iter().enumerate() {
                fuel.charge(((key.len() * 2 + VALUE_HEADER) * 64) as u64)?;
                index.insert(key.clone(), at);
            }
            for record in args {
                if matches!(record, Data::Null | UNDEFINED) {
                    continue;
                }
                let Data::Record(additions) = record else {
                    return Err(Error::InvalidOperands);
                };
                for (key, value) in additions {
                    fuel.charge(((key.len() * 2 + VALUE_HEADER) * 64) as u64)?;
                    if key.iter().copied().eq("__proto__".encode_utf16())
                        && !index.contains_key(&key)
                    {
                        return Err(Error::InvalidOperands);
                    }
                    if let Some(&at) = index.get(&key) {
                        fields[at].1 = value;
                    } else {
                        elements(fields.len() + 1)?;
                        index.insert(key.clone(), fields.len());
                        fields.push((key, value));
                    }
                }
            }
            enumerate(&mut fields, fuel)?;
            Data::Record(fields)
        }
        (
            "literal" | "spread" | "read" | "destructure" | "Object.keys" | "Object.values"
            | "Object.entries",
            _,
        ) => return Err(Error::InvalidOperands),
        _ => return Err(Error::UnknownOperation),
    })
}
