//! Matches independently locked exports and translates dictionary-local values.

use std::collections::BTreeSet;

use commonfabric_core_kernel::{LabelDictionary, TimedLabel};

use crate::{
    Datum, Reference, Refusal, Value,
    instances::{FieldMap, Shape},
};

#[cfg(not(target_arch = "wasm32"))]
mod read;
#[cfg(not(target_arch = "wasm32"))]
pub use read::*;
#[cfg(not(target_arch = "wasm32"))]
pub mod page;
#[cfg(not(target_arch = "wasm32"))]
pub mod receiver;

/// Resolves DATA-34 once. A strict export can satisfy an optional reader.
pub fn bind(reader: &Shape, source: &Shape) -> Result<FieldMap, Refusal> {
    let invalid = Refusal::InvalidInput;
    if reader.parameters != source.parameters || (source.allow_skip && !reader.allow_skip) {
        return Err(invalid);
    }
    let mut used = BTreeSet::new();
    reader
        .fields
        .iter()
        .map(|(&local, want)| {
            let name = &want.name.as_ref().ok_or(invalid)?.current;
            let mut candidates = source.fields.iter().filter(|(_, f)| {
                f.name
                    .as_ref()
                    .is_some_and(|n| &n.current == name || n.former.contains(name))
            });
            let (&remote, have) = candidates.next().ok_or(invalid)?;
            if candidates.next().is_some()
                || !used.insert(remote)
                || want.kind != have.kind
                || (!want.optional && have.optional)
            {
                return Err(invalid);
            }
            Ok((local, remote))
        })
        .collect()
}

/// Re-interns the resolved expression, preserving deadlines and evidence.
pub fn translate(
    label: &TimedLabel,
    from: &LabelDictionary,
    to: &mut LabelDictionary,
) -> Result<TimedLabel, Refusal> {
    to.intern(
        from.resolve(label)
            .map_err(|_| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })?
            .clone(),
    )
    .map_err(|_| {
        eprintln!("REF {}:{}", file!(), line!());
        Refusal::Refused
    })
}

/// Whether no part of a value has a label that limits who can read it.
pub fn unrestricted(value: &Datum, labels: &LabelDictionary) -> bool {
    labels
        .resolve(&value.label)
        .is_ok_and(|label| label.confidentiality().is_empty() && label.exchange_units().is_empty())
        && value.children().all(|child| unrestricted(child, labels))
}

/// Rebuilds a value without aliases, provider fields or nested foreign IDs.
/// Only opaque occurrence IDs and their ordinal positions survive a transfer.
pub fn transfer(
    value: &Datum,
    from: &LabelDictionary,
    to: &mut LabelDictionary,
) -> Result<Datum, Refusal> {
    transfer_observing(value, from, to, &to.public())
}

/// Carries the source audience on every independently selectable value.
/// Observing an unchanged field preserves its value-bound evidence.
pub fn transfer_observing(
    value: &Datum,
    from: &LabelDictionary,
    to: &mut LabelDictionary,
    audience: &TimedLabel,
) -> Result<Datum, Refusal> {
    fn visit(
        value: &Datum,
        from: &LabelDictionary,
        to: &mut LabelDictionary,
        audience: &TimedLabel,
        depth: u8,
        remaining: &mut usize,
    ) -> Result<Datum, Refusal> {
        if depth >= 32 || *remaining == 0 {
            return Err(Refusal::Limit);
        }
        *remaining -= 1;
        let mut data = (*value.value).clone();
        let mut convert = |child: &mut Datum| -> Result<(), Refusal> {
            *child = visit(child, from, to, audience, depth + 1, remaining)?;
            Ok(())
        };
        match &mut data {
            Value::Record(fields) => fields.values_mut().try_for_each(convert)?,
            Value::Object(fields) => fields.iter_mut().map(|(_, v)| v).try_for_each(convert)?,
            Value::Array(items) | Value::Set(items) => items.iter_mut().try_for_each(convert)?,
            Value::Map(items) => {
                for (k, v) in items {
                    convert(k)?;
                    convert(v)?;
                }
            }
            Value::Union { payload, .. } | Value::Some(payload) => convert(payload)?,
            Value::Reference(Reference::Pattern { bindings, .. }) => {
                bindings.values_mut().try_for_each(convert)?
            }
            _ => {}
        }
        let mut label = translate(&value.label, from, to)?;
        if audience != &to.public() {
            label = to.observe(&label, audience).map_err(|_| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })?;
        }
        let result = Datum::new(data, label);
        // An opaque occurrence can follow the record. A cursor with provider
        // fields or sort keys can contain dictionary-local labels.
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(cursor) = value.query_cursor()
            && cursor.fields.is_empty()
            && let crate::runtime::QueryOrder::Ordinal(position) = *cursor.input_order
        {
            let mut retained = result;
            retained.set_occurrence(cursor.id, position);
            return Ok(retained);
        }
        Ok(result)
    }
    visit(value, from, to, audience, 0, &mut 1_000_000)
}
