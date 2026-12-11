//! Local Map and Set operations with scalar keys and insertion order.

use std::collections::BTreeMap;

use crate::{Fuel, value::ScalarValue};

use super::{Data, Error, Result, UNDEFINED, array_with_part, boolean, elements};

fn key(value: &mut Data, fuel: &mut Fuel) -> Result<Vec<u16>> {
    fuel.charge((value.weight()? * 64) as u64)?;
    let mut key = Vec::new();
    let encoded = match value {
        Data::Null => vec![0],
        Data::Scalar(ScalarValue::Unit) => vec![1],
        Data::Scalar(ScalarValue::Bool(value)) => vec![2, u16::from(*value)],
        Data::Scalar(ScalarValue::Int(value)) => {
            key.push(3);
            append_bits(&mut key, *value as u64);
            key
        }
        Data::Scalar(ScalarValue::String(value)) => {
            key.push(4);
            key.extend_from_slice(value);
            key
        }
        Data::Scalar(ScalarValue::Number(bits)) => {
            let number = f64::from_bits(*bits);
            if number == 0.0 {
                *bits = 0;
            } else if number.is_nan() {
                *bits = 0x7ff8_0000_0000_0000;
            }
            key.push(5);
            append_bits(&mut key, *bits);
            key
        }
        _ => return Err(Error::InvalidOperands),
    };
    Ok(encoded)
}

fn append_bits(key: &mut Vec<u16>, bits: u64) {
    key.extend([48, 32, 16, 0].map(|shift| (bits >> shift) as u16));
}

struct Entries {
    ordered: Vec<Option<(Data, Data)>>,
    index: BTreeMap<Vec<u16>, usize>,
}

impl Entries {
    fn new() -> Self {
        Self {
            ordered: Vec::new(),
            index: BTreeMap::new(),
        }
    }

    fn put(&mut self, mut name: Data, value: Data, fuel: &mut Fuel) -> Result<()> {
        let key = key(&mut name, fuel)?;
        if let Some(&position) = self.index.get(&key) {
            self.ordered[position] = Some((name, value));
        } else {
            elements(self.ordered.len() + 1)?;
            self.index.insert(key, self.ordered.len());
            self.ordered.push(Some((name, value)));
        }
        Ok(())
    }

    fn values(self, map: bool) -> Vec<Data> {
        self.ordered
            .into_iter()
            .flatten()
            .map(|(name, value)| {
                if map {
                    Data::Array(vec![name, value])
                } else {
                    name
                }
            })
            .collect()
    }
}

pub(super) fn map(op: &str, arguments: Vec<Data>, fuel: &mut Fuel) -> Result<Data> {
    execute(op, arguments, true, fuel)
}

pub(super) fn set(op: &str, arguments: Vec<Data>, fuel: &mut Fuel) -> Result<Data> {
    execute(op, arguments, false, fuel)
}

fn execute(op: &str, arguments: Vec<Data>, map: bool, fuel: &mut Fuel) -> Result<Data> {
    let mut args = arguments.into_iter();
    let Some(Data::Array(initial)) = args.next() else {
        return Err(Error::InvalidOperands);
    };
    let mut entries = Entries::new();
    for entry in initial {
        if map {
            let Data::Array(pair) = entry else {
                return Err(Error::InvalidOperands);
            };
            let [name, value]: [Data; 2] = pair.try_into().map_err(|_| Error::InvalidOperands)?;
            entries.put(name, value, fuel)?;
        } else {
            entries.put(entry, UNDEFINED, fuel)?;
        }
    }
    Ok(match (map, op, args.len()) {
        (_, "iteration", 0) => Data::Array(entries.values(map)),
        (_, "size", 0) => Data::number(entries.index.len() as f64),
        (true, "set", 2) => {
            entries.put(args.next().unwrap(), args.next().unwrap(), fuel)?;
            Data::Array(entries.values(true))
        }
        (false, "add", 1) => {
            entries.put(args.next().unwrap(), UNDEFINED, fuel)?;
            Data::Array(entries.values(false))
        }
        (_, "has" | "delete" | "get", 1) if map || op != "get" => {
            let name = key(&mut args.next().unwrap(), fuel)?;
            match op {
                "get" => entries
                    .index
                    .get(&name)
                    .and_then(|&position| entries.ordered[position].take())
                    .map_or(UNDEFINED, |(_, value)| value),
                "has" => boolean(entries.index.contains_key(&name)),
                _ => {
                    let removed = entries
                        .index
                        .remove(&name)
                        .is_some_and(|position| entries.ordered[position].take().is_some());
                    let part = if map { "entries" } else { "values" };
                    array_with_part(entries.values(map), boolean(removed), part)
                }
            }
        }
        (_, "iteration" | "size" | "get" | "has" | "delete" | "set" | "add", _) => {
            return Err(Error::InvalidOperands);
        }
        _ => return Err(Error::UnknownOperation),
    })
}
