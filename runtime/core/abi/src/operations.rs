//! Versioned byte adapter for the bounded local collection operation library.

use std::{collections::BTreeSet, io::Write};

use commonfabric_core_oplib::{
    Fault, Fuel,
    collections::{self, Data, Error, Family, MAX_DEPTH, MAX_ELEMENTS},
    value::ScalarValue,
};
use serde::{
    Deserialize, Serialize, Serializer,
    ser::{SerializeMap, SerializeSeq},
};
use serde_json::Value;

pub const MAX_OPERATION_REQUEST_BYTES: usize = 128 * 1024;
const MAX_REPLY_BYTES: usize = 4 * 1024 * 1024;
const MAX_FUEL: u64 = 32 * 1024 * 1024;
const MAX_ARGUMENTS: usize = 64;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Domain {
    Boolean,
    Json,
    Search,
    Text,
    Callback,
    Array,
    Map,
    Set,
    Record,
    Rows,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Request {
    version: u8,
    family: Domain,
    operation: String,
    inputs: Vec<Value>,
    fuel: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Reply {
    ok: bool,
    #[serde(serialize_with = "serialize_data")]
    output: Data,
    fuel_used: u64,
}

/// Executes the native operation suite or the browser's eager local operations.
pub fn run_operation(bytes: &[u8]) -> Vec<u8> {
    exchange::<
        true,
        { !cfg!(target_arch = "wasm32") },
        { !cfg!(target_arch = "wasm32") },
        { !cfg!(target_arch = "wasm32") },
    >(bytes)
}

/// Executes the lazy browser search operations using the same canonical frame.
pub fn run_search(bytes: &[u8]) -> Vec<u8> {
    exchange::<false, true, false, false>(bytes)
}

#[cfg(feature = "text")]
pub fn run_text(bytes: &[u8]) -> Vec<u8> {
    exchange::<false, false, true, { cfg!(feature = "callback") }>(bytes)
}

#[cfg(feature = "callback")]
pub fn run_callback(bytes: &[u8]) -> Vec<u8> {
    exchange::<false, false, false, true>(bytes)
}

fn exchange<const LOCAL: bool, const SEARCH: bool, const TEXT: bool, const CALLBACK: bool>(
    bytes: &[u8],
) -> Vec<u8> {
    let result = run::<LOCAL, SEARCH, TEXT, CALLBACK>(bytes).and_then(|reply| {
        let mut output = Limited(Vec::new());
        serde_json::to_writer(&mut output, &reply).map_err(|_| "output_too_large")?;
        Ok(output.0)
    });
    result.unwrap_or_else(|code| {
        // Operation faults use fixed protocol codes containing only ASCII identifier characters.
        let mut reply = br#"{"error":{"code":""#.to_vec();
        reply.extend_from_slice(code.as_bytes());
        reply.extend_from_slice(br#""},"ok":false}"#);
        reply
    })
}

fn run<const LOCAL: bool, const SEARCH: bool, const TEXT: bool, const CALLBACK: bool>(
    bytes: &[u8],
) -> Result<Reply, &'static str> {
    if bytes.len() > MAX_OPERATION_REQUEST_BYTES {
        return Err("request_too_large");
    }
    let request: Request = serde_json::from_slice(bytes).map_err(|_| "invalid_request")?;
    if request.version != 1 {
        return Err("unsupported_version");
    }
    if request.inputs.len() > MAX_ARGUMENTS
        || request.operation.len() > 64
        || request.fuel > MAX_FUEL
    {
        return Err("request_too_large");
    }
    if serde_json::to_vec(&request).map_err(|_| "invalid_request")? != bytes {
        return Err("non_canonical");
    }
    let inputs = request
        .inputs
        .into_iter()
        .map(|value| data(value, 0))
        .collect::<Result<_, _>>()?;
    let mut fuel = Fuel::new(request.fuel);
    if matches!(request.family, Domain::Callback) {
        #[cfg(feature = "callback")]
        {
            if !CALLBACK {
                return Err("unknown_operation");
            }
            let value = if request.operation == "structured" {
                crate::structured::run(inputs, &mut fuel)?
            } else {
                crate::callback::run(&request.operation, inputs, &mut fuel)?
            };
            value.weight().map_err(|_| "range_error")?;
            return Ok(Reply {
                ok: true,
                output: value,
                fuel_used: request.fuel - fuel.remaining(),
            });
        }
        #[cfg(not(feature = "callback"))]
        return Err("unknown_operation");
    }
    let result = if matches!(request.family, Domain::Search) {
        if !SEARCH {
            return Err("unknown_operation");
        }
        collections::run_search(&request.operation, inputs, &mut fuel)
    } else if matches!(request.family, Domain::Text) {
        #[cfg(feature = "text")]
        {
            if !TEXT {
                return Err("unknown_operation");
            }
            collections::run_text(&request.operation, inputs, &mut fuel)
        }
        #[cfg(not(feature = "text"))]
        return Err("unknown_operation");
    } else {
        if !LOCAL {
            return Err("unknown_operation");
        }
        let family = match request.family {
            Domain::Boolean => Family::Boolean,
            Domain::Json => Family::Json,
            Domain::Array => Family::Array,
            Domain::Map => Family::Map,
            Domain::Set => Family::Set,
            Domain::Record => Family::Record,
            Domain::Rows => Family::Rows,
            Domain::Search | Domain::Text | Domain::Callback => unreachable!(),
        };
        collections::run(family, &request.operation, inputs, &mut fuel)
    };
    let value = result.map_err(|error| match error {
        Error::InvalidOperands => "invalid_operands",
        Error::UnknownOperation => "unknown_operation",
        Error::Fault(Fault::Fuel) => "fuel_exhausted",
        Error::Fault(Fault::Range) => "range_error",
        Error::Fault(Fault::Syntax) => "syntax_error",
    })?;
    Ok(Reply {
        ok: true,
        output: value,
        fuel_used: request.fuel - fuel.remaining(),
    })
}

fn data(value: Value, depth: usize) -> Result<Data, &'static str> {
    if depth > MAX_DEPTH {
        return Err("request_too_large");
    }
    let Value::Object(mut node) = value else {
        return Err("invalid_value");
    };
    let Some(Value::String(kind)) = node.remove("kind") else {
        return Err("invalid_value");
    };
    let value = node.remove("value");
    if !node.is_empty() {
        return Err("invalid_value");
    }
    Ok(match (kind.as_str(), value) {
        ("null", None) => Data::Null,
        ("undefined", None) => collections::UNDEFINED,
        ("boolean", Some(Value::Bool(value))) => Data::Scalar(ScalarValue::Bool(value)),
        ("utf16", Some(Value::Array(values))) => Data::Scalar(ScalarValue::String(units(values)?)),
        ("int", Some(Value::String(value))) => {
            let integer = value.parse::<i64>().map_err(|_| "invalid_value")?;
            if value != integer.to_string() {
                return Err("invalid_value");
            }
            Data::Scalar(ScalarValue::Int(integer))
        }
        ("f64", Some(Value::String(value))) => {
            if value.len() != 16
                || !value
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            {
                return Err("invalid_value");
            }
            let bits = u64::from_str_radix(&value, 16).map_err(|_| "invalid_value")?;
            if f64::from_bits(bits).is_nan() && bits != 0x7ff8_0000_0000_0000 {
                return Err("invalid_value");
            }
            Data::Scalar(ScalarValue::Number(bits))
        }
        ("array", Some(Value::Array(values))) => {
            if values.len() > MAX_ELEMENTS {
                return Err("request_too_large");
            }
            Data::Array(
                values
                    .into_iter()
                    .map(|value| data(value, depth + 1))
                    .collect::<Result<_, _>>()?,
            )
        }
        ("record", Some(Value::Array(entries))) => {
            if entries.len() > MAX_ELEMENTS {
                return Err("request_too_large");
            }
            let mut ordered = Vec::with_capacity(entries.len());
            let mut seen = BTreeSet::new();
            for entry in entries {
                let Value::Array(entry) = entry else {
                    return Err("invalid_value");
                };
                let [Value::Array(key), value] =
                    <[Value; 2]>::try_from(entry).map_err(|_| "invalid_value")?
                else {
                    return Err("invalid_value");
                };
                let key = units(key)?;
                if !seen.insert(key.clone()) {
                    return Err("invalid_value");
                }
                ordered.push((key, data(value, depth + 1)?));
            }
            Data::Record(ordered)
        }
        _ => return Err("invalid_value"),
    })
}

fn units(values: Vec<Value>) -> Result<Vec<u16>, &'static str> {
    values
        .iter()
        .map(|unit| {
            unit.as_u64()
                .and_then(|unit| u16::try_from(unit).ok())
                .ok_or("invalid_value")
        })
        .collect()
}

fn serialize_data<S: Serializer>(value: &Data, encoder: S) -> Result<S::Ok, S::Error> {
    enum Payload<'a> {
        None,
        Bool(bool),
        Text(String),
        Units(&'a [u16]),
        Array(&'a [Data]),
        Record(&'a [(Vec<u16>, Data)]),
    }
    let (kind, payload) = match value {
        Data::Null => ("null", Payload::None),
        Data::Scalar(ScalarValue::Unit) => ("undefined", Payload::None),
        Data::Scalar(ScalarValue::Bool(value)) => ("boolean", Payload::Bool(*value)),
        Data::Scalar(ScalarValue::Int(value)) => ("int", Payload::Text(value.to_string())),
        Data::Scalar(ScalarValue::Number(bits)) => ("f64", Payload::Text(format!("{bits:016x}"))),
        Data::Scalar(ScalarValue::String(units)) => ("utf16", Payload::Units(units)),
        Data::Array(values) => ("array", Payload::Array(values)),
        Data::Record(entries) => ("record", Payload::Record(entries)),
    };
    let mut map = encoder.serialize_map(Some(if matches!(payload, Payload::None) {
        1
    } else {
        2
    }))?;
    map.serialize_entry("kind", kind)?;
    match payload {
        Payload::None => {}
        Payload::Bool(value) => map.serialize_entry("value", &value)?,
        Payload::Text(value) => map.serialize_entry("value", &value)?,
        Payload::Units(units) => map.serialize_entry("value", units)?,
        Payload::Array(values) => map.serialize_entry("value", &WireArray(values))?,
        Payload::Record(entries) => map.serialize_entry("value", &WireRecord(entries))?,
    }
    map.end()
}

struct WireValue<'a>(&'a Data);

impl Serialize for WireValue<'_> {
    fn serialize<S: Serializer>(&self, encoder: S) -> Result<S::Ok, S::Error> {
        serialize_data(self.0, encoder)
    }
}

struct WireArray<'a>(&'a [Data]);

impl Serialize for WireArray<'_> {
    fn serialize<S: Serializer>(&self, encoder: S) -> Result<S::Ok, S::Error> {
        let mut sequence = encoder.serialize_seq(Some(self.0.len()))?;
        for value in self.0 {
            sequence.serialize_element(&WireValue(value))?;
        }
        sequence.end()
    }
}

struct WireRecord<'a>(&'a [(Vec<u16>, Data)]);

impl Serialize for WireRecord<'_> {
    fn serialize<S: Serializer>(&self, encoder: S) -> Result<S::Ok, S::Error> {
        let mut sequence = encoder.serialize_seq(Some(self.0.len()))?;
        for (key, value) in self.0 {
            sequence.serialize_element(&(key, WireValue(value)))?;
        }
        sequence.end()
    }
}

struct Limited(Vec<u8>);

impl Write for Limited {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > MAX_REPLY_BYTES - self.0.len() {
            return Err(std::io::Error::other("operation response limit"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn answer(body: &str) -> Value {
        serde_json::from_slice(&run_operation(body.as_bytes())).unwrap()
    }

    #[test]
    fn refuses_noncanonical_frames_unknown_families_and_duplicate_fields() {
        let canonical = r#"{"version":1,"family":"array","operation":"length","inputs":[{"kind":"array","value":[{"kind":"null"}]}],"fuel":1000}"#;
        assert_eq!(
            answer(canonical),
            json!({"ok":true,"output":{"kind":"f64","value":"3ff0000000000000"},"fuelUsed":64})
        );
        assert_eq!(
            answer(&format!("{canonical} "))["error"]["code"],
            "non_canonical"
        );
        assert_eq!(
            answer(&canonical.replace("\"family\":\"array\"", "\"family\":\"external\""))["error"]
                ["code"],
            "invalid_request"
        );
        let duplicate = r#"{"version":1,"family":"record","operation":"Object.keys","inputs":[{"kind":"record","value":[[[97],{"kind":"null"}],[[97],{"kind":"undefined"}]]}],"fuel":1000}"#;
        assert_eq!(answer(duplicate)["error"]["code"], "invalid_value");
    }

    #[test]
    fn preflights_array_expansion_and_charges_folded_values_before_results() {
        let fill = Request {
            version: 1,
            family: Domain::Array,
            operation: "fill".into(),
            inputs: vec![
                json!({"kind":"array","value":vec![json!({"kind":"null"});3000]}),
                json!({"kind":"utf16","value":vec![97;10_000]}),
            ],
            fuel: MAX_FUEL,
        };
        let bytes = serde_json::to_string(&fill).unwrap();
        assert!(bytes.len() < MAX_OPERATION_REQUEST_BYTES);
        assert_eq!(answer(&bytes)["error"]["code"], "range_error");
        let refusal = r#"{"version":1,"family":"boolean","operation":"&&","inputs":[{"kind":"boolean","value":false},{"kind":"null"}],"fuel":0}"#;
        assert_eq!(answer(refusal)["error"]["code"], "fuel_exhausted");
    }
}
