//! Maps structural interfaces to JSON and delegates event encoding to the ABI.

use std::collections::BTreeMap;

use commonfabric_core_ir::plan::{Bytes, Number, PlanHash, Text};
use commonfabric_core_protocol::argument::{Argument as Input, encode_arguments};
use commonfabric_core_protocol::{
    describe::{Export, Field, Type},
    outcome::{self, Disposition, Shown, Value},
    space::arguments,
};

use commonfabric_core_protocol::protocol::{EventMessage, Outcome};

use crate::{Address, Entity, Id, Json, Result, at, json, now, space, usage};

fn field(f: &Field) -> Json {
    json!({"name":f.name,"id":f.id,"optional":f.optional,"label":f.label,"type":ty(&f.ty)})
}

fn ty(t: &Type) -> Json {
    match t {
        Type::Scalar(s) => json!(s),
        Type::Array(t) => json!({"array":ty(t)}),
        Type::Optional(t) => json!({"optional":ty(t)}),
        Type::Record(fs) => json!({"record":fs.iter().map(field).collect::<Vec<_>>()}),
        Type::Union(fs) => json!({"union":fs.iter().map(field).collect::<Vec<_>>()}),
        Type::Reference(n) => json!({"reference":n}),
    }
}

pub fn export(e: &Export) -> Json {
    json!({"id":e.id,"name":e.name,"kind":format!("{:?}",e.kind).to_lowercase(),
        "description":e.description,"parameters":e.parameters.iter().map(field).collect::<Vec<_>>(),
        "rows":e.rows.as_ref().map(ty),"event":e.event.as_ref().map(ty),"result":e.result.as_ref().map(ty),
        "effects":e.effects,"requirements":e.requirements,"needs_person":e.needs_person,"callable":e.callable.map(|v|format!("{v:?}"))})
}

pub(crate) fn output(value: &Value, base: &Address) -> Result<Json> {
    Ok(match value {
        Value::Unit => Json::Null,
        Value::Bool(v) => json!(v),
        Value::Number(n) => json!(f64::from_bits(*n)),
        Value::Int(n) => json!(n),
        Value::Text(bytes) => json!(String::from_utf16(
            &Text::from_index_key(bytes)
                .map_err(|_| "Invalid text")?
                .to_utf16()
        )?),
        Value::Bytes(bytes) | Value::Opaque(bytes) => json!(hex::encode(bytes)),
        Value::Ref(id) => json!(at(base, Entity::Row(*id), vec![])?.to_string()),
        Value::Enum(n) => json!(n),
        Value::Decimal { coefficient, scale } => json!({"coefficient":coefficient,"scale":scale}),
        Value::Array(a) => Json::Array(
            a.iter()
                .map(|v| {
                    Ok(v.as_ref()
                        .map(|v| output(v, base))
                        .transpose()?
                        .unwrap_or_default())
                })
                .collect::<Result<_>>()?,
        ),
        Value::Record(fields) => Json::Object(
            fields
                .iter()
                .map(|(k, v)| Ok((k.to_string(), output(v, base)?)))
                .collect::<Result<_>>()?,
        ),
        Value::Union(tag, value) => {
            json!({"tag":tag,"value":value.as_ref().map(|v|output(v,base)).transpose()?})
        }
        Value::Vector(v) => json!(v),
        Value::Blob(v) => {
            json!({"hash":hex::encode(v.hash),"mediaType":v.media_type,"size":v.size})
        }
    })
}

pub(super) fn observation(entry: &outcome::ObservationLabel) -> Json {
    json!({"id":entry.id,"label":entry.label})
}

pub fn receipt(r: &outcome::Outcome, address: &Address) -> Result<Json> {
    let mut reply = match &r.disposition {
        Disposition::Committed {
            positions,
            result,
            minted,
        } => {
            let rows = minted
                .iter()
                .map(|r| Ok(at(address, Entity::Row(r.id), vec![])?.to_string()))
                .collect::<Result<Vec<_>>>()?;
            let (status, value) = match result {
                Shown::Withheld => ("withheld", json!("withheld")),
                Shown::Value(v) => ("committed", output(v, address)?),
            };
            json!({"status":status,"result":value,"minted":rows,"position":positions.space,"user_position":positions.user})
        }
        Disposition::Refused { reason } => {
            json!({"status":"refused","class":reason.class().name(),"detail":reason.detail()})
        }
        Disposition::Undisclosed => json!({"status":"undisclosed"}),
        Disposition::PlanChanged => json!({"status":"plan-changed"}),
        Disposition::Fault => json!({"status":"fault"}),
    };
    if let Some(entry) = r.observation.as_deref() {
        let field = if matches!(r.disposition, Disposition::Committed { .. }) {
            "result_label"
        } else {
            "detail_label"
        };
        reply[field] = observation(entry);
    }
    reply["generation"] = json!(r.generation);
    Ok(reply)
}

pub fn outcome(reply: &Outcome, address: &Address) -> Result<Json> {
    Ok(match reply {
        Outcome::Receipt(r) => receipt(r, address)?,
        Outcome::Rejected { reason } => {
            json!({"status":"rejected","class":reason.class().name(),"detail":reason.detail()})
        }
        Outcome::Busy { retry_after_ms } => {
            json!({"status":"busy","retry_after_ms":retry_after_ms})
        }
        _ => return Err("Expected full event reply".into()),
    })
}

fn fields<'a>(fs: &'a [Field], args: &'a Json) -> Result<Vec<(&'a Field, &'a Json)>> {
    let object = args
        .as_object()
        .ok_or_else(|| usage("Expected JSON object"))?;
    // A numeric source name takes precedence over another field's ID.
    let names = fs
        .iter()
        .map(|field| field.name.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    let mut pairs = vec![];
    for f in fs {
        if let Some(v) = object.get(&f.name).or_else(|| {
            let id = f.id.to_string();
            object.get(&id).filter(|_| !names.contains(id.as_str()))
        }) {
            pairs.push((f, v))
        } else if !f.optional {
            return Err(usage(&format!("Missing argument {}", f.name)).into());
        }
    }
    if pairs.len() != object.len() {
        return Err(usage("Unknown or repeated argument. See describe for field IDs.").into());
    }
    Ok(pairs)
}

fn text(v: &Json) -> Result<&str> {
    Ok(v.as_str().ok_or_else(|| usage("Expected string"))?)
}

fn input(t: &Type, v: &Json, base: &Address) -> Result<Input> {
    let invalid = || usage(&format!("Expected {}", ty(t)));
    let child = |t: &Type, v: &Json| input(t, v, base);
    let value = match t {
        Type::Scalar(s) => match s.as_str() {
            "bool" | "boolean" => Input::Bool(v.as_bool().ok_or_else(invalid)?),
            "number" => Input::Number(Number::new(v.as_f64().ok_or_else(invalid)?)),
            "int" => Input::Int(v.as_i64().ok_or_else(invalid)?),
            "text" | "string" => Input::Text(text(v)?.into()),
            "bytes" => Input::Bytes(Bytes(hex::decode(text(v)?).map_err(|_| invalid())?)),
            "blob" => Input::Blob(
                Box::new(commonfabric_core_protocol::argument::BlobRef {
                    space: space(base)?,
                    upload: None,
                    hash: hex::decode(text(&v["hash"])?)
                        .map_err(|_| invalid())?
                        .try_into()
                        .map_err(|_| invalid())?,
                    media_type: text(&v["mediaType"])?.to_owned(),
                    size: v["size"].as_u64().ok_or_else(invalid)?,
                }),
                hex::decode(text(&v["receipt"])?).map_err(|_| invalid())?,
            ),
            "opaque" => Input::Opaque(Bytes(hex::decode(text(v)?).map_err(|_| invalid())?)),
            d if d.starts_with("decimal(") => {
                let scale = d
                    .strip_prefix("decimal(")
                    .and_then(|s| s.strip_suffix(')'))
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(invalid)?;
                if v["scale"] != scale {
                    return Err(invalid().into());
                }
                Input::Decimal {
                    scale,
                    coefficient: v["coefficient"].as_i64().ok_or_else(invalid)?,
                }
            }
            "principal" => Input::Principal(text(v)?.into()),
            "null" if v.is_null() => Input::Null,
            "unit" | "undefined" if v.is_null() => Input::Undefined,
            "time" => Input::Time(v.as_i64().ok_or_else(invalid)?),
            "date" => Input::Date(v.as_i64().ok_or_else(invalid)?),
            _ => return Err(invalid().into()),
        },
        Type::Optional(t) => {
            if v.is_null() {
                Input::Undefined
            } else {
                Input::Some(Box::new(child(t, v)?))
            }
        }
        Type::Array(t) => Input::Array(
            v.as_array()
                .ok_or_else(invalid)?
                .iter()
                .map(|v| child(t, v))
                .collect::<Result<_>>()?,
        ),
        Type::Record(fs) => Input::Record(
            fields(fs, v)?
                .into_iter()
                .map(|(f, v)| Ok((f.id, child(&f.ty, v)?)))
                .collect::<Result<_>>()?,
        ),
        Type::Union(fs) => {
            if v.as_object().is_some_and(|object| object.len() != 1) {
                return Err(invalid().into());
            }
            let f = fs
                .iter()
                .find(|f| v.as_str() == Some(&f.name) || v.get(&f.name).is_some())
                .ok_or_else(invalid)?;
            if v.is_string() {
                Input::Enum(f.id)
            } else {
                Input::Union {
                    tag: f.id,
                    payload: Box::new(child(&f.ty, &v[&f.name])?),
                }
            }
        }
        Type::Reference(_) => {
            let row = crate::parse_lenient(text(&v["address"])?, None).map_err(|_| invalid())?;
            let Some(Entity::Row(id)) = row.entity() else {
                return Err(invalid().into());
            };
            if row.authority() != base.authority()
                || row.space() != base.space()
                || !row.tokens().is_empty()
            {
                return Err(usage("Expected a row in this space").into());
            }
            let relation = v["relation"]
                .as_u64()
                .and_then(|n| n.try_into().ok())
                .ok_or_else(invalid)?;
            Input::Row(relation, *id)
        }
    };
    Ok(value)
}

/// Uses the typed protocol event writer so numbers, text and nested records
/// retain their declared types.
pub fn event(
    address: &Address,
    instance: Id,
    plan: PlanHash,
    export: &Export,
    id: Id,
    args: &Json,
) -> Result<EventMessage> {
    let Some(Type::Record(fs)) = &export.event else {
        return Err("Expected event record".into());
    };
    let fields = fields(fs, args)?
        .into_iter()
        .map(|(f, v)| Ok((f.id, input(&f.ty, v, address)?)))
        .collect::<Result<_>>()?;
    Ok(EventMessage {
        client_event_id: id.to_vec(),
        space: space(address)?.to_vec(),
        instance: instance.to_vec(),
        plan: Some(plan.0),
        handler: export.id,
        created_at_ms: now() as f64,
        owning_row: None,
        arguments: encode_arguments(&fields).ok_or("Invalid event")?,
        session_values: vec![],
        dependencies: vec![],
        evidence: None,
    })
}

fn binding(v: &Json) -> Result<Value> {
    Ok(match v {
        Json::Null => Value::Unit,
        Json::Bool(b) => Value::Bool(*b),
        Json::Number(n) => Value::number(n.as_f64().ok_or("Invalid number")?),
        Json::String(s) => Value::text(&s.as_str().into()),
        Json::Object(map) if map.len() == 1 && v["int"].is_i64() => {
            Value::Int(v["int"].as_i64().unwrap())
        }
        Json::Array(items) if items.is_empty() => Value::Array(Vec::new()),
        _ => return Err(usage("Expected a scalar binding or an empty collection []").into()),
    })
}

pub fn reserved(export: &Export, args: &Json) -> Result<Vec<u8>> {
    let Some(Type::Record(fs)) = &export.event else {
        return Err("Missing space verb type".into());
    };
    let mut record = BTreeMap::new();
    for (f, v) in fields(fs, args)? {
        let Type::Scalar(s) = &f.ty else {
            return Err(usage("Expected scalar field").into());
        };
        record.insert(
            f.id,
            match s.as_str() {
                "bool" => Value::Bool(v.as_bool().ok_or_else(|| usage("Expected boolean"))?),
                "int" => Value::Int(v.as_i64().ok_or_else(|| usage("Expected integer"))?),
                "enum" => Value::Enum(
                    v.as_u64()
                        .and_then(|n| n.try_into().ok())
                        .ok_or_else(|| usage("Expected enum ID"))?,
                ),
                "bytes" => {
                    Value::Bytes(hex::decode(text(v)?).map_err(|_| usage("Expected hex bytes"))?)
                }
                "value" => binding(v)?,
                "record" => {
                    let mut bindings = BTreeMap::new();
                    for (key, value) in v
                        .as_object()
                        .ok_or_else(|| usage("Expected binding object"))?
                    {
                        let id = key.parse().map_err(|_| usage("Expected input ID"))?;
                        if bindings.insert(id, binding(value)?).is_some() {
                            return Err(usage(&format!("Repeated input {key}")).into());
                        }
                    }
                    Value::Record(bindings)
                }
                "text" | "string" => Value::text(&text(v)?.into()),
                _ => return Err(usage("Unknown space verb field type").into()),
            },
        );
    }
    Ok(arguments(&record).ok_or("Invalid arguments")?)
}

/// Preview uses positional ABI byte values. The reserved argument writer
/// supplies each full literal, including its exact byte count.
pub fn preview(id: [u8; 16], secret: Option<Vec<u8>>) -> Result<Vec<u8>> {
    let mut values = vec![id.to_vec()];
    values.extend(secret);
    let mut bytes = (values.len() as u32).to_le_bytes().to_vec();
    for value in values {
        let record = arguments(&[(1, Value::Bytes(value))].into()).ok_or("Invalid parameter")?;
        bytes.extend_from_slice(&record[8..]);
    }
    commonfabric_core_protocol::space::preview(&bytes).ok_or("Invalid preview")?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_field_name_cannot_supply_two_arguments() {
        let field = |id, name: &str| Field {
            id,
            name: name.into(),
            optional: false,
            label: String::new(),
            ty: Type::Scalar("string".into()),
        };
        let schema = [field(0, "1"), field(1, "title")];
        assert!(fields(&schema, &json!({"1":"a","bogus":"b"})).is_err());
        let args = json!({"1":"a","title":"b"});
        let pairs = fields(&schema, &args).unwrap();
        assert_eq!(pairs[0].1, "a");
        assert_eq!(pairs[1].1, "b");
    }
}
