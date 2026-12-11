//! Evaluates transient handler strings and arrays before projection to row JSON.

use std::borrow::Cow;

use commonfabric_core_oplib::text::{
    SplitPart, Text, TrimEnds, Utf8Match, utf8_code_at, utf8_length, utf8_match, utf8_range,
    utf8_trim,
};
use serde_json::Value;

use crate::LocalArray;

use super::{
    ArrayInput, ArrayMethod, Context, Expr, LocalValue, Result, TextAccess, TextOperation, boolean,
    eval, failure, invalid, numbers, scalar, string_budget, string_position, text,
};

impl ArrayInput {
    fn read<'a>(&self, context: &Context<'a>) -> Result<ArrayValues<'a>> {
        let value = match self {
            Self::Event(access) => access.read(context.args, context.item, context.callback),
            Self::Local(slot) => match &context.locals[*slot] {
                LocalValue::Array(LocalArray::Json(values)) => {
                    return Ok(ArrayValues::Json(Cow::Borrowed(values)));
                }
                LocalValue::Array(LocalArray::Extended(values)) => {
                    return Ok(ArrayValues::Local(Cow::Borrowed(values)));
                }
                value => value.as_json(),
            },
            Self::Computed(value) => {
                let LocalValue::Array(items) = eval_local(context, value)? else {
                    return Err(invalid("Expected computed array"));
                };
                return Ok(match items {
                    LocalArray::Json(items) => ArrayValues::Json(Cow::Owned(items)),
                    LocalArray::Extended(items) => ArrayValues::Local(Cow::Owned(items)),
                });
            }
        };
        value
            .and_then(Value::as_array)
            .map(|items| ArrayValues::Json(Cow::Borrowed(items.as_slice())))
            .ok_or_else(|| failure("invalid_value", "Expected a checked array"))
    }
}

enum ArrayValues<'a> {
    Json(Cow<'a, [Value]>),
    Local(Cow<'a, [LocalValue]>),
}

#[derive(Clone, Copy)]
pub(crate) enum LocalRef<'a> {
    Json(&'a Value),
    Local(&'a LocalValue),
}

impl<'a> LocalRef<'a> {
    pub(crate) fn as_json(self) -> Option<&'a Value> {
        match self {
            Self::Json(value) => Some(value),
            Self::Local(value) => value.as_json(),
        }
    }

    pub(crate) fn as_text(self) -> Option<&'a Text> {
        match self {
            Self::Local(LocalValue::Text(text)) => Some(text),
            _ => None,
        }
    }

    fn cloned(self, context: &Context) -> Result<LocalValue> {
        if let Some(value) = self.as_json() {
            return clone_expression_value(context, value).map(LocalValue::Json);
        }
        let Self::Local(value) = self else {
            unreachable!("JSON reference")
        };
        spend_callback_fuel(context, value.retained_text_bytes() as u64)?;
        Ok(value.clone())
    }

    fn as_utf8(self) -> Option<&'a str> {
        self.as_json().and_then(Value::as_str)
    }

    fn text_bytes(self) -> Result<&'a [u8]> {
        if let Some(value) = self.as_text() {
            return Ok(value.index_key());
        }
        self.as_utf8()
            .map(str::as_bytes)
            .ok_or_else(|| failure("invalid_value", "Expected a string"))
    }

    fn to_text(self) -> Result<Cow<'a, Text>> {
        if let Some(value) = self.as_text() {
            return Ok(Cow::Borrowed(value));
        }
        let text = self
            .as_json()
            .and_then(Value::as_str)
            .ok_or_else(|| failure("invalid_value", "Expected a string"))?;
        Ok(Cow::Owned(Text::from(text)))
    }

    fn extend_units(self, units: &mut Vec<u16>) -> Result<()> {
        if let Some(value) = self.as_text() {
            units.extend(value.to_utf16());
        } else {
            let value = self
                .as_json()
                .and_then(Value::as_str)
                .ok_or_else(|| failure("invalid_value", "Expected a string"))?;
            units.extend(value.encode_utf16());
        }
        Ok(())
    }

    pub(super) fn matches(self, other: Self, same_value_zero: bool) -> bool {
        match (self.as_text(), other.as_text()) {
            (Some(left), Some(right)) => left == right,
            (None, None) => match (self.as_json(), other.as_json()) {
                (Some(left), Some(right)) => {
                    if same_value_zero && let (Some(a), Some(b)) = (left.as_f64(), right.as_f64()) {
                        return commonfabric_core_oplib::collections::number_equal(a, b, true);
                    }
                    left == right
                }
                _ => false,
            },
            // Text holds extended strings exclusively.
            _ => false,
        }
    }
}

impl ArrayValues<'_> {
    fn len(&self) -> usize {
        match self {
            Self::Json(items) => items.len(),
            Self::Local(items) => items.len(),
        }
    }

    fn get(&self, index: usize) -> Option<LocalRef<'_>> {
        match self {
            Self::Json(items) => items.get(index).map(LocalRef::Json),
            Self::Local(items) => items.get(index).map(LocalRef::Local),
        }
    }

    fn iter(&self) -> impl Iterator<Item = LocalRef<'_>> {
        let (json, extended) = match self {
            Self::Json(items) => (items.as_ref(), &[][..]),
            Self::Local(items) => (&[][..], items.as_ref()),
        };
        json.iter()
            .map(LocalRef::Json)
            .chain(extended.iter().map(LocalRef::Local))
    }
}

#[inline(never)]
pub(super) fn array_includes(
    context: &Context,
    source: &ArrayInput,
    needle: &Expr,
    position: Option<&Expr>,
) -> Result<Value> {
    let values = source.read(context)?;
    let owned;
    let needle = if let Expr::Input {
        access,
        presence: false,
    } = needle
    {
        if let Some(value) = access.read(context.args, context.item, context.callback) {
            Some(LocalRef::Json(value))
        } else if let Some(value) = access.callback_text(context.callback) {
            owned = LocalValue::Text(value.clone());
            Some(LocalRef::Local(&owned))
        } else {
            None
        }
    } else {
        owned = number_json(eval_local(context, needle)?)?;
        Some(LocalRef::Local(&owned))
    };
    let start = if let Some(position) = position {
        let offset = eval(context, position)?
            .as_f64()
            .ok_or_else(|| failure("invalid_value", "Expected a numeric array position"))?;
        commonfabric_core_oplib::text::relative_index(offset, values.len())
    } else {
        0
    };
    let Some(needle) = needle else {
        return Ok(Value::Bool(false));
    };
    if needle
        .as_json()
        .is_some_and(|value| value.is_object() || value.is_array())
    {
        return Err(failure("invalid_value", "Expected a scalar array needle"));
    }
    let matched = values
        .iter()
        .skip(start)
        .any(|member| member.matches(needle, true));
    Ok(Value::Bool(matched))
}

fn spend_callback_fuel(context: &Context, amount: u64) -> Result<()> {
    let budget = context
        .fold_fuel
        .ok_or_else(|| invalid("Event callback outside handler"))?;
    let remaining = budget.get().checked_sub(amount).ok_or_else(|| {
        failure(
            "fuel_exhausted",
            "Event array callback exceeds its fuel bound",
        )
    })?;
    budget.set(remaining);
    Ok(())
}

pub(super) fn clone_expression_value(context: &Context, value: &Value) -> Result<Value> {
    if context.callback.is_some() {
        if !scalar(value) {
            return Err(failure(
                "invalid_value",
                "Expected a scalar array predicate operand",
            ));
        }
        spend_callback_fuel(context, value.as_str().map_or(0, |text| text.len() as u64))?;
    }
    Ok(value.clone())
}

fn array_callback(
    context: &Context,
    source: &ArrayInput,
    predicate: &Expr,
    slot: u8,
    method: ArrayMethod,
) -> Result<LocalValue> {
    use crate::event_inputs::Callback;
    let values = source.read(context)?;
    let all = matches!(method, ArrayMethod::Every);
    let mut output = LocalArray::new(if method.returns_array() {
        values.len()
    } else {
        0
    });
    for value in values.iter() {
        spend_callback_fuel(context, 1)?;
        let callback = Callback {
            slot,
            value: &value,
            outer: context.callback,
        };
        let scoped = Context {
            callback: Some(&callback),
            ..*context
        };
        let result = number_json(eval_local(&scoped, predicate)?)?;
        match method {
            ArrayMethod::Some | ArrayMethod::Every => {
                if crate::boolean(&result.into_json()?)? != all {
                    return Ok(LocalValue::Json(Value::Bool(!all)));
                }
            }
            ArrayMethod::Map => {
                if !result.is_scalar() {
                    return Err(failure(
                        "invalid_value",
                        "Array callbacks must retain scalar values",
                    ));
                }
                spend_callback_fuel(context, result.retained_text_bytes() as u64)?;
                output.push(result);
            }
            ArrayMethod::Filter if crate::boolean(&result.into_json()?)? => {
                output.push(value.cloned(&scoped)?);
            }
            ArrayMethod::Filter => {}
        }
    }
    Ok(if method.returns_array() {
        LocalValue::Array(output)
    } else {
        LocalValue::Json(Value::Bool(all))
    })
}

fn transient_text(value: Text) -> LocalValue {
    match std::str::from_utf8(value.index_key()) {
        Ok(text) => LocalValue::Json(Value::from(text)),
        Err(_) => LocalValue::Text(value),
    }
}

pub(crate) fn number_json(value: LocalValue) -> Result<LocalValue> {
    match value {
        LocalValue::Number(value) => numbers::project(value).map(LocalValue::Json),
        other => Ok(other),
    }
}

fn text_split(
    context: &Context,
    receiver: &Expr,
    separator: Option<&Expr>,
    limit: Option<&Expr>,
) -> Result<LocalValue> {
    use crate::event_inputs::MAX_ARRAY;
    let receiver = eval_local(context, receiver)?;
    let delimiter = separator
        .map(|expr| eval_local(context, expr))
        .transpose()?;
    let limit = limit
        .map(|expr| numbers::raw_operand(context, expr))
        .transpose()?;
    let limit = limit.map_or(u32::MAX, |limit| {
        if limit.is_finite() {
            limit.trunc().rem_euclid(4294967296.0) as u32
        } else {
            0
        }
    });

    let receiver = LocalRef::Local(&receiver);
    let delimiter = delimiter.as_ref().map(LocalRef::Local);
    let bytes = receiver.text_bytes()?;
    let separator = delimiter.map(LocalRef::text_bytes).transpose()?;
    spend_callback_fuel(
        context,
        (bytes.len() + separator.map_or(0, <[u8]>::len)) as u64,
    )?;
    let mut parts = LocalArray::new(0);
    let mut append = |value| {
        if parts.len() >= MAX_ARRAY {
            return Err(failure(
                "invalid_value",
                "String split exceeds the array bound",
            ));
        }
        spend_callback_fuel(context, 1)?;
        parts.push(value);
        Ok(())
    };
    if receiver.as_text().is_none() && delimiter.and_then(LocalRef::as_text).is_none() {
        commonfabric_core_oplib::text::utf8_split(
            receiver.as_utf8().expect("checked UTF-8"),
            delimiter.and_then(LocalRef::as_utf8),
            limit as usize,
            |part| {
                append(match part {
                    SplitPart::Utf8(part) => LocalValue::Json(Value::from(part)),
                    SplitPart::Surrogate(unit) => LocalValue::Text(Text::from_utf16(&[unit])),
                })
            },
        )?;
    } else {
        let receiver = receiver.to_text()?;
        let delimiter = delimiter.map(LocalRef::to_text).transpose()?;
        let budget = (bytes.len() + separator.map_or(0, <[u8]>::len) + MAX_ARRAY + 4) as u64;
        let pieces = receiver
            .split(
                delimiter.as_deref(),
                Some(limit.min(MAX_ARRAY as u32 + 1)),
                &mut commonfabric_core_oplib::Fuel::new(budget),
            )
            .map_err(|_| failure("invalid_value", "Cannot split extended text"))?;
        for piece in pieces {
            append(transient_text(piece))?;
        }
    }
    Ok(LocalValue::Array(parts))
}

fn text_join(
    context: &Context,
    source: &ArrayInput,
    separator: Option<&Expr>,
) -> Result<LocalValue> {
    let values = source.read(context)?;
    let separator = separator
        .map(|expr| eval_local(context, expr))
        .transpose()?;
    let separator = separator.as_ref().map(LocalRef::Local);
    let separator_bytes = separator
        .map(LocalRef::text_bytes)
        .transpose()?
        .unwrap_or(b",");
    let mut size = separator_bytes
        .len()
        .saturating_mul(values.len().saturating_sub(1));
    let mut extended = separator.and_then(LocalRef::as_text).is_some();
    for value in values.iter() {
        size = size.saturating_add(value.text_bytes()?.len());
        extended |= value.as_text().is_some();
    }
    string_budget(size)?;
    spend_callback_fuel(context, (size + values.len()) as u64)?;
    if extended {
        let mut units = Vec::with_capacity(size);
        for (index, value) in values.iter().enumerate() {
            if index != 0 {
                if let Some(separator) = separator {
                    separator.extend_units(&mut units)?;
                } else {
                    units.push(u16::from(b','));
                }
            }
            value.extend_units(&mut units)?;
        }
        return Ok(transient_text(Text::from_utf16(&units)));
    }
    let mut result = String::with_capacity(size);
    let separator = separator.and_then(LocalRef::as_utf8).unwrap_or(",");
    for (index, value) in values.iter().enumerate() {
        if index != 0 {
            result.push_str(separator);
        }
        result.push_str(value.as_utf8().expect("checked UTF-8"));
    }
    Ok(LocalValue::Json(Value::String(result)))
}

pub(crate) fn eval_local(context: &Context, expression: &Expr) -> Result<LocalValue> {
    match expression {
        Expr::Numeric(number) => number.evaluate(context),
        Expr::Local(slot) => {
            let value = &context.locals[*slot];
            match value {
                LocalValue::Json(value) => {
                    clone_expression_value(context, value).map(LocalValue::Json)
                }
                LocalValue::Text(_) if context.callback.is_some() => {
                    LocalRef::Local(value).cloned(context)
                }
                _ => Ok(value.clone()),
            }
        }
        Expr::Input {
            access,
            presence: false,
        } => {
            if let Some(value) = access.callback_text(context.callback) {
                spend_callback_fuel(context, value.index_key().len() as u64)?;
                Ok(LocalValue::Text(value.clone()))
            } else {
                eval(context, expression).map(LocalValue::Json)
            }
        }
        Expr::If { test, yes, no } => eval_local(
            context,
            if boolean(&eval(context, test)?)? {
                yes
            } else {
                no
            },
        ),
        Expr::ArrayRead { source, index } => {
            let array = source.read(context)?;
            let Some((index, fallback)) = index else {
                return Ok(LocalValue::Json(Value::from(array.len())));
            };
            let position = eval(context, index)?
                .as_f64()
                .ok_or_else(|| failure("invalid_value", "Expected a numeric array index"))?;
            if position >= 0.0
                && position.fract() == 0.0
                && let Some(value) = array
                    .get(position as usize)
                    .filter(|value| !value.as_json().is_some_and(Value::is_null))
            {
                return match value {
                    LocalRef::Local(value @ LocalValue::Text(_)) => {
                        spend_callback_fuel(context, value.retained_text_bytes() as u64)?;
                        Ok(value.clone())
                    }
                    LocalRef::Json(value) => Ok(LocalValue::Json(value.clone())),
                    LocalRef::Local(value) => Ok(value.clone()),
                };
            }
            eval_local(context, fallback)
        }
        Expr::ArrayCallback {
            source,
            predicate,
            slot,
            method,
        } => array_callback(context, source, predicate, *slot, *method),
        Expr::ArrayJoin(source, separator) => text_join(context, source, separator.as_deref()),
        Expr::Text(value, TextOperation::Split(separator, limit)) => {
            text_split(context, value, separator.as_deref(), limit.as_deref())
        }
        Expr::Text(value, TextOperation::Trim(ends)) => {
            let input = eval_local(context, value)?;
            match input {
                LocalValue::Text(value) => {
                    let size = value.index_key().len();
                    spend_callback_fuel(context, size as u64)?;
                    let value = value
                        .trim(
                            *ends != TrimEnds::End,
                            *ends != TrimEnds::Start,
                            &mut commonfabric_core_oplib::Fuel::new((size as u64).max(1)),
                        )
                        .map_err(|_| failure("invalid_value", "Cannot trim extended text"))?;
                    Ok(transient_text(value))
                }
                input => {
                    let input = input.into_json()?;
                    let value = text(&input)?;
                    if *ends != TrimEnds::Both {
                        string_budget(value.len())?;
                    }
                    Ok(LocalValue::Json(Value::from(utf8_trim(value, *ends))))
                }
            }
        }
        Expr::Text(value, TextOperation::Length) => {
            let input = eval_local(context, value)?;
            let value = LocalRef::Local(&input);
            let bytes = value.text_bytes()?;
            string_budget(bytes.len())?;
            let length = match value.as_text() {
                Some(text) => text
                    .length(&mut commonfabric_core_oplib::Fuel::new(bytes.len() as u64))
                    .map_err(|_| failure("invalid_value", "Cannot measure extended text"))?,
                None => utf8_length(value.as_utf8().expect("checked UTF-8")),
            };
            Ok(LocalValue::Json(Value::from(length)))
        }
        Expr::Text(
            value,
            TextOperation::Access {
                method,
                position,
                fallback,
            },
        ) => {
            let value = eval_local(context, value)?;
            let position = string_position(eval(context, position)?)?;
            let source = LocalRef::Local(&value);
            let bytes = source.text_bytes()?;
            string_budget(bytes.len())?;
            let point = if let Some(extended) = source.as_text() {
                let mut fuel = commonfabric_core_oplib::Fuel::new(bytes.len() as u64);
                let point = if matches!(method, TextAccess::Point) {
                    extended.code_point_at(position, &mut fuel)
                } else {
                    extended
                        .char_code_at(position, &mut fuel)
                        .map(|unit| unit.map(u32::from))
                };
                point.map_err(|_| failure("invalid_value", "Cannot access extended text"))?
            } else {
                utf8_code_at(
                    source.as_utf8().expect("checked UTF-8"),
                    position,
                    matches!(method, TextAccess::Point),
                )
            };
            match (method, point) {
                (TextAccess::UnitMissing, point) => {
                    Ok(LocalValue::Json(Value::Bool(point.is_none())))
                }
                (TextAccess::Character, None) => Ok(LocalValue::Json(Value::from(""))),
                (TextAccess::Character, Some(unit)) => {
                    if let Some(character) = char::from_u32(unit) {
                        let mut bytes = [0; 4];
                        Ok(LocalValue::Json(Value::from(
                            character.encode_utf8(&mut bytes) as &str,
                        )))
                    } else {
                        Ok(LocalValue::Text(Text::from_utf16(&[unit as u16])))
                    }
                }
                (_, Some(point)) => Ok(LocalValue::Json(Value::from(point))),
                (_, None) => fallback.as_deref().map_or_else(
                    || Err(failure("invalid_value", "Missing numeric UTF-16 code unit")),
                    |fallback| eval_local(context, fallback),
                ),
            }
        }
        Expr::Text(value, TextOperation::Range { slice, start, end }) => {
            let value = eval_local(context, value)?;
            let start = string_position(eval(context, start)?)?;
            let end = end
                .as_deref()
                .map(|expr| string_position(eval(context, expr)?))
                .transpose()?;
            let source = LocalRef::Local(&value);
            let bytes = source.text_bytes()?;
            string_budget(bytes.len())?;
            if let Some(utf8) = source.as_utf8()
                && let Some(range) = utf8_range(utf8, start, end, *slice)
            {
                return Ok(LocalValue::Json(Value::from(range)));
            }
            let text = source.to_text()?;
            let mut fuel = commonfabric_core_oplib::Fuel::new((bytes.len() as u64).max(1));
            let range = if *slice {
                text.slice(start, end, &mut fuel)
            } else {
                text.substring(start, end, &mut fuel)
            };
            range
                .map(transient_text)
                .map_err(|_| failure("invalid_value", "Cannot select UTF-16 range"))
        }
        Expr::Text(
            value,
            TextOperation::Match {
                operation,
                needle,
                position,
            },
        ) => {
            let receiver = eval_local(context, value)?;
            let needle = eval_local(context, needle)?;
            let position = position
                .as_deref()
                .map(|expr| string_position(eval(context, expr)?))
                .transpose()?;
            let receiver = LocalRef::Local(&receiver);
            let needle = LocalRef::Local(&needle);
            let bytes = receiver.text_bytes()?;
            let needle_bytes = needle.text_bytes()?;
            string_budget(bytes.len().saturating_add(needle_bytes.len()))?;
            let result = if let (Some(value), Some(needle)) = (receiver.as_utf8(), needle.as_utf8())
            {
                let position = position.map_or_else(
                    || {
                        if matches!(operation, Utf8Match::Suffix | Utf8Match::Last) {
                            usize::MAX
                        } else {
                            0
                        }
                    },
                    |at| at as usize,
                );
                utf8_match(value, needle, position, *operation) as i64
            } else {
                let mut fuel = commonfabric_core_oplib::Fuel::new(
                    (bytes.len().max(1) + needle_bytes.len().max(1)) as u64,
                );
                let value = receiver.to_text()?;
                let needle = needle.to_text()?;
                let offset = position.unwrap_or(0.0);
                let result = match operation {
                    Utf8Match::Includes | Utf8Match::Find => value
                        .index_of(&needle, offset, &mut fuel)
                        .map(|index| index.map_or(-1, |index| index as i64)),
                    Utf8Match::Last => value
                        .last_index_of(&needle, position, &mut fuel)
                        .map(|index| index.map_or(-1, |index| index as i64)),
                    Utf8Match::Prefix => value
                        .starts_with(&needle, offset, &mut fuel)
                        .map(|matched| if matched { 0 } else { -1 }),
                    Utf8Match::Suffix => value
                        .ends_with(&needle, position, &mut fuel)
                        .map(|matched| if matched { 0 } else { -1 }),
                };
                result.map_err(|_| failure("invalid_value", "Cannot search extended text"))?
            };
            Ok(LocalValue::Json(
                if matches!(operation, Utf8Match::Find | Utf8Match::Last) {
                    Value::from(result)
                } else {
                    Value::Bool(result >= 0)
                },
            ))
        }
        _ => eval(context, expression).map(LocalValue::Json),
    }
}
