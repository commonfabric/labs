//! Deterministic operations on dense local values.

use crate::{Fault, Fuel, value::ScalarValue};

mod array;
pub(crate) use array::ArrayOp;
mod callback;
mod json;
mod keyed;
#[cfg(all(feature = "browser", not(feature = "server")))]
mod order;
mod prefix;
pub use prefix::sorted_prefix;
#[cfg(feature = "text")]
mod normalization;
mod record;
#[cfg(feature = "text")]
mod regexp;
mod rows;
#[cfg(all(feature = "search", any(not(feature = "browser"), feature = "server")))]
mod search;
mod truth;

#[cfg(all(feature = "browser", not(feature = "server")))]
pub use order::{sort_unique_by, stable_sort_by};

crate::select_build! {
    browser {
        use order::Positions;
    }
    full {
        type Positions<K> = std::collections::BTreeMap<K, usize>;
    }
}

/// Sorts a table and returns whether its keys are distinct.
#[cfg(any(not(feature = "browser"), feature = "server"))]
pub fn sort_unique_by<T>(values: &mut [T], compare: impl Fn(&T, &T) -> std::cmp::Ordering) -> bool {
    values.sort_by(&compare);
    values
        .windows(2)
        .all(|pair| !compare(&pair[0], &pair[1]).is_eq())
}

/// Retains the input order of values that compare equal.
#[cfg(any(not(feature = "browser"), feature = "server"))]
pub fn stable_sort_by<T>(values: &mut [T], compare: impl Fn(&T, &T) -> std::cmp::Ordering) {
    values.sort_by(compare);
}

pub use callback::run_array_with_callback;
pub use json::{Forms, canonical_json, parse_json, read_json, read_json_as, steps, stringify_json};
#[cfg(feature = "text")]
pub use regexp::{
    RegExpGroup, RegExpReplacement, regexp_groups, replace_regexp_with, validate_regexp,
};

pub const MAX_VALUE_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_ELEMENTS: usize = 4096;
/// The bytes of the longest media type that a stored file can have.
pub const MAX_MEDIA_TYPE: usize = 255;
/// The elements that an array moves in memory for one unit of fuel.
pub const MOVED_ELEMENTS: usize = 64;
pub const MAX_DEPTH: usize = 32;
const VALUE_HEADER: usize = 32;

/// A local data value with the same scalar representation as verified functions.
/// A record holds entries in creation order before enumeration rules apply.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Data {
    Scalar(ScalarValue),
    Null,
    Bytes(Vec<u8>),
    Array(Vec<Data>),
    Record(Vec<(Vec<u16>, Data)>),
}

pub const UNDEFINED: Data = Data::Scalar(ScalarValue::Unit);

#[derive(Clone, Copy)]
pub enum Family {
    Boolean,
    Json,
    Array,
    Map,
    Set,
    Record,
    Rows,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Fault(Fault),
    InvalidOperands,
    UnknownOperation,
    /// The value cannot be converted, for the reason that its sender reads.
    Refused(&'static str),
}

impl From<Fault> for Error {
    fn from(value: Fault) -> Self {
        Self::Fault(value)
    }
}

type Result<T> = std::result::Result<T, Error>;

impl Data {
    pub fn text(text: &str) -> Self {
        Self::Scalar(ScalarValue::String(text.encode_utf16().collect()))
    }

    pub fn number(value: f64) -> Self {
        Self::Scalar(ScalarValue::Number(value.to_bits()))
    }

    /// Bounds recursive values and the total storage represented in an operation.
    pub fn weight(&self) -> Result<usize> {
        self.measure(0, &mut |_| Ok(()))
    }

    pub(crate) fn measure(
        &self,
        depth: usize,
        charge: &mut impl FnMut(u64) -> Result<()>,
    ) -> Result<usize> {
        if depth > MAX_DEPTH {
            return Err(Fault::Range.into());
        }
        charge(VALUE_HEADER as u64)?;
        let data = match self {
            Self::Scalar(ScalarValue::String(units)) => {
                let bytes = text_bytes(units)?;
                charge(bytes as u64)?;
                bytes
            }
            Self::Bytes(value) => {
                charge(value.len() as u64)?;
                value.len()
            }
            Self::Array(values) => {
                elements(values.len())?;
                values.iter().try_fold(0, |bytes, value| {
                    bytes_add(bytes, value.measure(depth + 1, charge)?)
                })?
            }
            Self::Record(fields) => {
                elements(fields.len())?;
                fields.iter().try_fold(0, |bytes, (key, value)| {
                    let key_bytes = text_bytes(key)?;
                    charge(key_bytes as u64)?;
                    let with_key = bytes_add(bytes, key_bytes)?;
                    bytes_add(with_key, value.measure(depth + 1, charge)?)
                })?
            }
            _ => 0,
        };
        bytes_add(VALUE_HEADER, data)
    }
}

/// Collection families callable by the bootstrap profile.
#[derive(Clone, Copy)]
pub(crate) enum ProfileCollection {
    Array(ArrayOp),
    Record(&'static str),
}

impl ProfileCollection {
    pub(crate) fn run(self, args: Vec<Data>, fuel: &mut Fuel) -> Result<Data> {
        checked(self, args, fuel, |family, args, fuel| match family {
            Self::Array(op) => array::run(op, args, fuel),
            Self::Record(op) => record::run(op, args, fuel),
        })
    }
}

/// The positions of the elements of an array in the order of `toSorted`.
pub fn sorted_positions(array: Data, fuel: &mut Fuel) -> Result<Data> {
    checked((), vec![array], fuel, |(), args, fuel| {
        let Some(Data::Array(values)) = args.into_iter().next() else {
            return Err(Error::InvalidOperands);
        };
        let order = array::sort_order(&values, false, fuel)?;
        Ok(Data::Array(
            order.into_iter().map(|i| Data::number(i as f64)).collect(),
        ))
    })
}

/// Runs a local operation and charges work before copying counted bytes.
pub fn run(family: Family, op: &str, args: Vec<Data>, fuel: &mut Fuel) -> Result<Data> {
    checked(op, args, fuel, |op, args, fuel| match family {
        Family::Boolean => truth::run(op, args),
        Family::Json => json::run(op, args, fuel),
        Family::Array => array::run(ArrayOp::named(op), args, fuel),
        Family::Map => keyed::map(op, args, fuel),
        Family::Set => keyed::set(op, args, fuel),
        Family::Record => record::run(op, args, fuel),
        Family::Rows => rows::run(op, args, fuel),
    })
}

#[cfg(all(feature = "search", any(not(feature = "browser"), feature = "server")))]
/// Executes search over a detached value payload.
pub fn run_search(op: &str, args: Vec<Data>, fuel: &mut Fuel) -> Result<Data> {
    checked(op, args, fuel, search::run)
}

#[cfg(feature = "text")]
pub fn run_text(op: &str, args: Vec<Data>, fuel: &mut Fuel) -> Result<Data> {
    checked(op, args, fuel, |op, args, fuel| {
        match (op, args.as_slice()) {
            ("normalize", [source, form]) => normalization::run(source, form, fuel),
            ("normalize", _) => Err(Error::InvalidOperands),
            ("test" | "exec" | "match" | "search" | "split" | "matchAll", [_, _, _])
            | ("split" | "replace" | "replaceAll", [_, _, _, _]) => regexp::run(op, &args, fuel),
            (
                "test" | "exec" | "match" | "search" | "split" | "matchAll" | "replace"
                | "replaceAll",
                _,
            ) => Err(Error::InvalidOperands),
            _ => Err(Error::UnknownOperation),
        }
    })
}

fn checked<O>(
    op: O,
    args: Vec<Data>,
    fuel: &mut Fuel,
    execute: impl FnOnce(O, Vec<Data>, &mut Fuel) -> Result<Data>,
) -> Result<Data> {
    if args.is_empty() {
        fuel.charge(1)?;
    }
    let mut charge = |bytes| Ok(fuel.charge(bytes)?);
    args.iter().try_fold(0, |bytes, value| {
        bytes_add(bytes, value.measure(0, &mut charge)?)
    })?;
    let output = execute(op, args, fuel)?;
    output.weight()?;
    Ok(output)
}

fn text_bytes(units: &[u16]) -> Result<usize> {
    if units.len() > crate::text::MAX_STRING_UNITS {
        return Err(Fault::Range.into());
    }
    Ok(units.len() * 2)
}

fn bytes_add(left: usize, right: usize) -> Result<usize> {
    left.checked_add(right)
        .filter(|bytes| *bytes <= MAX_VALUE_BYTES)
        .ok_or(Fault::Range.into())
}

fn elements(length: usize) -> Result<()> {
    if length <= MAX_ELEMENTS {
        Ok(())
    } else {
        Err(Fault::Range.into())
    }
}

fn boolean(value: bool) -> Data {
    Data::Scalar(ScalarValue::Bool(value))
}

fn record<const N: usize>(entries: [(&str, Data); N]) -> Data {
    Data::Record(
        entries
            .map(|(key, value)| (key.encode_utf16().collect(), value))
            .into(),
    )
}

fn number(value: &Data) -> Result<f64> {
    match value {
        Data::Scalar(ScalarValue::Number(bits)) => Ok(f64::from_bits(*bits)),
        _ => Err(Error::InvalidOperands),
    }
}

fn text(value: &Data) -> Result<&[u16]> {
    match value {
        Data::Scalar(ScalarValue::String(units)) => Ok(units),
        _ => Err(Error::InvalidOperands),
    }
}

/// Compares two JavaScript numbers with optional SameValueZero NaN equality.
pub fn number_equal(a: f64, b: f64, nan: bool) -> bool {
    a == b || nan && a.is_nan() && b.is_nan()
}

fn scalar_equal(a: &Data, b: &Data, nan: bool) -> bool {
    match (a, b) {
        (Data::Scalar(ScalarValue::Number(a)), Data::Scalar(ScalarValue::Number(b))) => {
            let (a, b) = (f64::from_bits(*a), f64::from_bits(*b));
            number_equal(a, b, nan)
        }
        (Data::Scalar(_), Data::Scalar(_)) | (Data::Null, Data::Null) => a == b,
        _ => false,
    }
}

fn array_with_part(parts: Vec<Data>, result: Data, name: &str) -> Data {
    record([("result", result), (name, Data::Array(parts))])
}
