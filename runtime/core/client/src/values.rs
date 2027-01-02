//! Maps structural interfaces to JSON and delegates event encoding to the ABI.

use std::collections::BTreeMap;

use commonfabric_core_identity::MlDsa65Did;
use commonfabric_core_ir::plan::{Bytes, Number, PlanHash, Text};
use commonfabric_core_kernel::{Clause, Stated};
use commonfabric_core_protocol::argument::{Argument as Input, encode_arguments};
use commonfabric_core_protocol::{
    describe::{Export, Field, Type},
    outcome::{self, Disposition, Shown, Value},
    space::arguments,
    statement::{Provenance, Statement},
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
        Type::Opened(t) => json!({"opened":ty(t)}),
        Type::Optional(t) => json!({"optional":ty(t)}),
        Type::Record(fs) => json!({"record":fs.iter().map(field).collect::<Vec<_>>()}),
        Type::Union(fs) => json!({"union":fs.iter().map(field).collect::<Vec<_>>()}),
        Type::Reference(n) => json!({"reference":n}),
        Type::Instance(n) => json!({"instance":n,"scope":"same-or-cross-space"}),
    }
}

pub fn export(e: &Export) -> Json {
    json!({"id":e.id,"name":e.name,"kind":format!("{:?}",e.kind).to_lowercase(),
        "description":e.description,"parameters":e.parameters.iter().map(field).collect::<Vec<_>>(),
        "rows":e.rows.as_ref().map(ty),"event":e.event.as_ref().map(ty),"result":e.result.as_ref().map(ty),
        "effects":e.effects,"requirements":e.requirements,"needs_person":e.needs_person,"callable":e.callable.map(|v|format!("{v:?}"))})
}

/// JSON Pointers to the references in a decoded result or field. Keys in
/// the JSON encoding of records are decimal field identifiers.
pub fn reference_paths(value: &Value) -> Vec<String> {
    fn walk(value: &Value, path: &str, found: &mut Vec<String>) {
        match value {
            Value::Ref(_) => found.push(path.to_owned()),
            Value::Record(fields) => {
                for (key, value) in fields {
                    walk(value, &format!("{path}/{key}"), found);
                }
            }
            Value::Array(items) => {
                for (i, item) in items.iter().enumerate() {
                    if let Some(v) = item {
                        walk(v, &format!("{path}/{i}"), found);
                    }
                }
            }
            Value::Union(_, Some(value)) => walk(value, &format!("{path}/value"), found),
            _ => {}
        }
    }
    let mut found = Vec::new();
    walk(value, "", &mut found);
    found
}

// Match the data model's SpecialNumberCodec. JSON.stringify loses the
// sign of zero and maps all three nonfinite values to null.
const SPECIAL_NUMBER: &str = "/SpecialNumber@1";
const SPECIAL_NUMBERS: [(&str, f64); 4] = [
    ("-0", -0.0),
    ("NaN", f64::NAN),
    ("+Infinity", f64::INFINITY),
    ("-Infinity", f64::NEG_INFINITY),
];

fn number_output(value: f64) -> Json {
    let number = Number::new(value);
    for (name, special) in SPECIAL_NUMBERS {
        if number == Number::new(special) {
            return json!({(SPECIAL_NUMBER): name});
        }
    }
    json!(value)
}

fn number_input(value: &Json) -> Option<f64> {
    if let Some(number) = value.as_f64() {
        return Some(number);
    }
    let fields = value.as_object()?;
    if fields.len() != 1 {
        return None;
    }
    let literal = fields.get(SPECIAL_NUMBER)?.as_str()?;
    SPECIAL_NUMBERS
        .into_iter()
        .find_map(|(name, n)| (name == literal).then_some(n))
}

pub(crate) fn output(value: &Value, base: &Address) -> Result<Json> {
    NameBudget::default().output_as(value, base, None)
}

/// One small value can reference a long name many times. Share the
/// expansion limit across all rows, nested fields and cases in a delivery.
pub(crate) struct NameBudget(usize);
impl Default for NameBudget {
    fn default() -> Self {
        Self(commonfabric_core_protocol::MAX_FRAME_BYTES)
    }
}
impl NameBudget {
    fn copy(&mut self, name: &str) -> Result<String> {
        self.0 = self
            .0
            .checked_sub(name.len())
            .ok_or("Expanded names exceed the frame limit")?;
        Ok(name.to_owned())
    }
    /// Nested record fields use dense positions. Top-level columns have permanent
    /// IDs, and a description can list them in any order.
    pub(crate) fn column<'a>(
        &mut self,
        schema: Option<&'a Type>,
        id: u32,
    ) -> Result<(String, Option<&'a Type>)> {
        if let Some(Type::Record(fields)) = schema
            && let Some(field) = fields
                .get(id as usize)
                .filter(|field| field.id == id)
                .or_else(|| fields.iter().find(|field| field.id == id))
        {
            return Ok((self.copy(&field.name)?, Some(&field.ty)));
        }
        Ok((id.to_string(), None))
    }

    pub(crate) fn output_as(
        &mut self,
        value: &Value,
        base: &Address,
        mut schema: Option<&Type>,
    ) -> Result<Json> {
        while let Some(Type::Optional(inner)) = schema {
            schema = Some(inner);
        }
        Ok(match value {
            Value::Unit => Json::Null,
            Value::Bool(v) => json!(v),
            Value::Number(n) => number_output(f64::from_bits(*n)),
            Value::Int(n) => json!(n),
            Value::Text(bytes) => match std::str::from_utf8(bytes) {
                Ok(text) => json!(text),
                Err(_) => json!({"utf16": unpaired_units(bytes)?}),
            },
            Value::Bytes(bytes) | Value::Opaque(bytes) => json!(hex::encode(bytes)),
            Value::Ref(id) => json!(at(base, Entity::Row(*id), vec![])?.to_string()),
            Value::Enum(n) => {
                if let Some(Type::Union(cases)) = schema
                    && let Some(case) = cases.iter().find(|case| case.id == *n)
                {
                    Json::String(self.copy(&case.name)?)
                } else {
                    json!(n)
                }
            }
            Value::Decimal { coefficient, scale } => {
                json!({"coefficient":coefficient,"scale":scale})
            }
            Value::Array(a) => Json::Array(
                a.iter()
                    .map(|v| {
                        Ok(v.as_ref()
                            .map(|v| {
                                self.output_as(
                                    v,
                                    base,
                                    match schema {
                                        Some(Type::Array(element)) => Some(element),
                                        _ => None,
                                    },
                                )
                            })
                            .transpose()?
                            .unwrap_or_default())
                    })
                    .collect::<Result<_>>()?,
            ),
            Value::Record(fields) => {
                let mut decoded = serde_json::Map::new();
                for (&id, child) in fields {
                    let (name, ty) = self.column(schema, id)?;
                    if decoded
                        .insert(name, self.output_as(child, base, ty)?)
                        .is_some()
                    {
                        return Err("Ambiguous record field name".into());
                    }
                }
                Json::Object(decoded)
            }
            Value::Union(tag, value) => {
                // A call takes `null` and the other values of `T | null` without
                // the name of a case.
                let unnamed = |case: &&Field| case.id == *tag;
                let null = match schema {
                    Some(Type::Union(cases)) => cases.iter().find(|case| case.ty.is_null()),
                    _ => None,
                };
                let beside = schema.and_then(Type::beside_null);
                if null.filter(unnamed).is_some() {
                    Json::Null
                } else if let (Some(case), Some(value)) = (beside.filter(unnamed), value) {
                    self.output_as(value, base, Some(&case.ty))?
                }
                // A named case has the form a call takes.
                else if let Some(Type::Union(cases)) = schema
                    && let Some(case) = cases.iter().find(|case| case.id == *tag)
                {
                    let name = self.copy(&case.name)?;
                    match value {
                        Some(v) => {
                            let payload = self.output_as(v, base, Some(&case.ty))?;
                            Json::Object([(name, payload)].into_iter().collect())
                        }
                        None => Json::String(name),
                    }
                } else {
                    json!({"tag":tag,"value":value.as_ref().map(|v|self.output_as(v,base,None)).transpose()?})
                }
            }
            Value::Vector(v) => json!(v),
            Value::Blob(v) => {
                json!({"hash":hex::encode(v.hash),"mediaType":v.media_type,"size":v.size})
            }
        })
    }
}
pub(super) fn observation(entry: &outcome::ObservationLabel) -> Json {
    json!({"id":entry.id,"label":entry.label})
}

/// A class that states a case beside its name gives it as the detail.
fn refused(status: &str, reason: &outcome::ReceivedReason) -> Json {
    let class = reason.class();
    let detail = match class.case() {
        Some(case) => json!(case),
        None => json!(reason.detail()),
    };
    let mut reply = json!({"status":status,"class":class.name(),"detail":detail});
    if let outcome::ReasonClass::Unknown(number) = class {
        reply["number"] = json!(number);
    }
    reply
}

pub fn receipt(r: &outcome::ReceivedOutcome, address: &Address) -> Result<Json> {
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
        Disposition::Refused { reason } => refused("refused", reason),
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
    if !r.not_kept.is_empty() {
        reply["not_kept"] = json!(
            "A value from this event is not kept. The instance runs an earlier version of its pattern."
        );
    }
    reply["generation"] = json!(r.generation);
    Ok(reply)
}

pub fn outcome(reply: &Outcome, address: &Address) -> Result<Json> {
    Ok(match reply {
        Outcome::Receipt(r) => receipt(r, address)?,
        Outcome::Rejected { reason } => refused("rejected", reason),
        Outcome::Unknown(number) => json!({"status":"uncertain","number":number}),
        Outcome::Busy { retry_after_ms } => {
            json!({"status":"busy","retry_after_ms":retry_after_ms})
        }
        _ => return Err("Expected full event reply".into()),
    })
}

/// The case that a value written without a case name belongs to. JSON null
/// needs no name in any union, and the other values of `T | null` need none.
fn unnamed_case<'a>(union: &'a Type, v: &Json) -> Option<&'a Field> {
    match union {
        Type::Union(cases) if v.is_null() => cases.iter().find(|f| f.ty.is_null()),
        _ => union.beside_null(),
    }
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

/// CORE-79 permits unpaired surrogates. Validate the extended UTF-8
/// encoding before returning units that a Rust string cannot hold.
pub(super) fn unpaired_units(bytes: &[u8]) -> Result<Vec<u16>> {
    Ok(Text::from_index_key(bytes)
        .map_err(|_| "Invalid text")?
        .to_utf16())
}

fn text_input(v: &Json) -> Result<Text> {
    if let Some(s) = v.as_str() {
        return Ok(s.into());
    }
    let invalid = || usage("Expected a string or UTF-16 units containing an unpaired surrogate");
    let fields = v.as_object().filter(|m| m.len() == 1).ok_or_else(invalid)?;
    let units = fields
        .get("utf16")
        .and_then(Json::as_array)
        .ok_or_else(invalid)?
        .iter()
        .map(|u| u16::try_from(u.as_u64()?).ok())
        .collect::<Option<Vec<_>>>()
        .ok_or_else(invalid)?;
    if char::decode_utf16(units.iter().copied()).all(|c| c.is_ok()) {
        return Err(invalid().into());
    }
    Ok(Text::from_utf16(&units))
}

fn text(v: &Json) -> Result<&str> {
    Ok(v.as_str().ok_or_else(|| usage("Expected string"))?)
}

fn instance_address(base: &Address, value: &str) -> Result<Address> {
    let invalid = || usage("Expected an instance address on this deployment");
    if !value.contains("://") {
        let id = if value.starts_with("cfrow1:") {
            *value
                .parse::<commonfabric_core_ir::identity::Id>()
                .map_err(|_| invalid())?
                .as_bytes()
        } else {
            crate::fixed(value).map_err(|_| invalid())?
        };
        return at(base, Entity::Row(id), vec![]);
    }
    let target = crate::parse_lenient(value, None).map_err(|_| invalid())?;
    if target.authority() != base.authority()
        || target.space().is_none()
        || !target.tokens().is_empty()
    {
        return Err(invalid().into());
    }
    match target.entity() {
        None => at(&target, Entity::Root, vec![]),
        Some(Entity::Row(_) | Entity::Root) => Ok(target),
        _ => Err(invalid().into()),
    }
}

async fn input(
    client: &mut crate::Client,
    instances: &mut Vec<String>,
    t: &Type,
    v: &Json,
    base: &Address,
) -> Result<Input> {
    let invalid = || usage(&format!("Expected {}", ty(t)));

    let value = match t {
        Type::Scalar(s) => match s.as_str() {
            "bool" | "boolean" => Input::Bool(v.as_bool().ok_or_else(invalid)?),
            "number" => Input::Number(Number::new(number_input(v).ok_or_else(invalid)?)),
            "int" => Input::Int(v.as_i64().ok_or_else(invalid)?),
            "text" | "string" => Input::Text(text_input(v)?),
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
            "principal" => {
                let principal = text(v)?.parse::<MlDsa65Did>().map_err(|_| invalid())?;
                Input::Principal(principal.as_str().into())
            }
            "null" if v.is_null() => Input::Null,
            "unit" if v.is_null() => Input::Unit,
            "undefined" if v.is_null() => Input::Undefined,
            "time" => Input::Time(v.as_i64().ok_or_else(invalid)?),
            "date" => Input::Date(v.as_i64().ok_or_else(invalid)?),
            _ => return Err(invalid().into()),
        },
        Type::Opened(_) => return Err(invalid().into()),
        Type::Optional(t) => {
            if v.is_null() && !t.admits_null() {
                Input::Undefined
            } else {
                Input::Some(Box::new(
                    Box::pin(input(client, instances, t, v, base)).await?,
                ))
            }
        }
        Type::Array(t) => {
            let mut items = vec![];
            for item in v.as_array().ok_or_else(invalid)? {
                items.push(Box::pin(input(client, instances, t, item, base)).await?);
            }
            Input::Array(items)
        }
        Type::Record(fs) => {
            let mut record = BTreeMap::new();
            for (field, item) in fields(fs, v)? {
                record.insert(
                    field.id,
                    Box::pin(input(client, instances, &field.ty, item, base)).await?,
                );
            }
            Input::Record(record)
        }
        Type::Instance(_) => {
            let address = instance_address(base, text(v)?)?;
            // Resolve on this session before submitting a literal identifier.
            let (_, instance, kind) = client.lookup(&address).await?;
            if !matches!(
                kind,
                commonfabric_core_protocol::resolve::Kind::Instance { .. }
            ) {
                return Err(crate::Failure(
                    json!({"status":"not-found","address":address.to_string()}),
                )
                .into());
            }
            instances.push(at(&address, Entity::Row(instance), vec![])?.to_string());
            if address.space() == base.space() {
                Input::Handle(instance)
            } else {
                Input::ExternalInstance {
                    space: space(&address)?,
                    instance,
                }
            }
        }
        Type::Union(fs) => {
            if let Some(f) = unnamed_case(t, v) {
                return Ok(Input::Union {
                    tag: f.id,
                    payload: Box::new(Box::pin(input(client, instances, &f.ty, v, base)).await?),
                });
            }
            if v.as_object().is_some_and(|object| object.len() != 1) {
                return Err(invalid().into());
            }
            let f = fs
                .iter()
                .find(|f| v.as_str() == Some(&f.name) || v.get(&f.name).is_some())
                .ok_or_else(invalid)?;
            // The server takes the name alone where the case has no value of
            // its own, and only there.
            if v.is_string() != matches!(&f.ty, Type::Scalar(name) if name == "unit") {
                return Err(invalid().into());
            }
            if v.is_string() {
                Input::Enum(f.id)
            } else {
                Input::Union {
                    tag: f.id,
                    payload: Box::new(
                        Box::pin(input(client, instances, &f.ty, &v[&f.name], base)).await?,
                    ),
                }
            }
        }
        Type::Reference(_) => {
            let address = if v.is_string() { v } else { &v["address"] };
            let row = crate::parse_lenient(text(address)?, None).map_err(|_| invalid())?;
            let Some(Entity::Row(id)) = row.entity() else {
                return Err(invalid().into());
            };
            if row.authority() != base.authority()
                || row.space() != base.space()
                || !row.tokens().is_empty()
            {
                return Err(usage("Expected a row in this space").into());
            }
            // The directory resolves textual row arguments against the installed
            // declaration. A caller with a row address needs no private plan lock.
            if v.is_string() {
                return Ok(Input::Text(row.to_string().as_str().into()));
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

impl crate::Client {
    /// Encodes a described query's arguments in declaration order.
    pub async fn parameters(
        &mut self,
        address: &Address,
        export: &Export,
        args: &Json,
    ) -> Result<Vec<u8>> {
        let mut values = Vec::new();
        for (f, v) in fields(&export.parameters, args)? {
            values.push(input(self, &mut Vec::new(), &f.ty, v, address).await?);
        }
        Ok(
            commonfabric_core_protocol::argument::encode_parameters(&values)
                .ok_or_else(|| usage("Invalid parameters"))?,
        )
    }
}

/// Uses the typed protocol event writer so numbers, text and nested records
/// retain their declared types.
pub async fn event(
    client: &mut crate::Client,
    address: &Address,
    instance: Id,
    plan: PlanHash,
    export: &Export,
    id: Id,
    args: &Json,
) -> Result<(EventMessage, Vec<String>)> {
    let Some(Type::Record(fs)) = &export.event else {
        return Err("Expected event record".into());
    };
    let mut record = BTreeMap::new();
    let mut instances = Vec::new();
    for (f, v) in fields(fs, args)? {
        record.insert(
            f.id,
            input(client, &mut instances, &f.ty, v, address).await?,
        );
    }
    Ok((
        EventMessage {
            client_event_id: id.to_vec(),
            space: space(address)?.to_vec(),
            instance: instance.to_vec(),
            plan: Some(plan.0),
            handler: export.id,
            created_at_ms: now() as f64,
            owning_row: None,
            arguments: encode_arguments(&record).ok_or("Invalid event")?,
            session_values: vec![],
            dependencies: vec![],
            evidence: None,
            statement: vec![],
        },
        instances,
    ))
}

fn binding(v: &Json) -> Result<Value> {
    Ok(match v {
        Json::Null => Value::Unit,
        Json::Bool(b) => Value::Bool(*b),
        Json::String(_) => Value::text(&text_input(v)?),
        Json::Object(map) if map.contains_key("utf16") => Value::text(&text_input(v)?),
        Json::Object(map) if map.len() == 1 && v["int"].is_i64() => {
            Value::Int(v["int"].as_i64().unwrap())
        }
        Json::Number(_) | Json::Object(_) => Value::number(
            number_input(v).ok_or_else(|| usage("Expected a number or integer binding"))?,
        ),
        Json::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| collection_item(item).map(Some))
                .collect::<Result<_>>()?,
        ),
    })
}

/// Collection records use permanent field IDs. Scalar wrappers such as
/// UTF-16 and special numbers retain their ordinary binding syntax.
fn collection_item(item: &Json) -> Result<Value> {
    let Json::Object(map) = item else {
        return binding(item);
    };
    if !map.keys().all(|key| key.parse::<u32>().is_ok()) {
        return binding(item);
    }
    let mut fields = BTreeMap::new();
    for (key, value) in map {
        let id = key
            .parse()
            .map_err(|_| usage("Expected collection field ID"))?;
        if fields.insert(id, binding(value)?).is_some() {
            return Err(usage("Repeated collection field ID").into());
        }
    }
    Ok(Value::Record(fields))
}

/// States the limits of a call that a model chose. They are those of everything
/// that it had read, so each argument has them, and the call itself.
pub fn statement(export: &Export, args: &Json, limits: &[Clause]) -> Result<Vec<u8>> {
    let Some(Type::Record(fs)) = &export.event else {
        return Err("Expected event record".into());
    };
    let stated = Stated {
        limits: limits.to_vec(),
        ..Default::default()
    };
    let mut arguments: Vec<_> = (fields(fs, args)?.iter())
        .map(|(field, _)| (field.id, stated.clone()))
        .collect();
    arguments.sort_by_key(|(id, _)| *id);
    let statement = Statement {
        provenance: Provenance {
            trigger: stated.limits,
            arguments,
            fields: vec![],
        },
        ..Default::default()
    };
    Ok(statement.encode().map_err(|_| "Invalid event statement")?)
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
                "text" | "string" => Value::text(&text_input(v)?),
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

    /// The program shows no page of the instance, so it never says which field.
    #[test]
    fn a_committed_call_says_that_a_value_is_not_kept() -> Result<()> {
        let base = crate::parse_lenient("cf://example.com", None)?;
        let reply = |not_kept| {
            let result = outcome::Outcome {
                event: None,
                request: None,
                generation: 1,
                not_kept,
                observation: None,
                disposition: Disposition::Committed {
                    positions: Default::default(),
                    result: Shown::Value(Value::Unit),
                    minted: vec![],
                },
            };
            receipt(&result, &base)
        };
        let kept = reply(vec![])?;
        assert_eq!(kept.get("not_kept"), None);
        let mut lost = reply(vec![outcome::NotKept::Unnamed])?;
        let notice = lost.as_object_mut().unwrap().remove("not_kept");
        assert!(notice.unwrap().as_str().unwrap().contains("not kept"));
        assert_eq!(lost, kept);
        Ok(())
    }

    #[test]
    fn unpaired_surrogates_round_trip_through_nested_json_bindings() -> Result<()> {
        let base = crate::parse_lenient("cf://example.com", None)?;
        let units = [0xd800, 0x61, 0xdc00, 0xd83d, 0xde00];
        let value = Value::Array(vec![
            Some(Value::text(&Text::from_utf16(&units))),
            Some(Value::text(&"�a�😀".into())),
        ]);
        let encoded = output(&value, &base)?;
        assert_eq!(encoded, json!([{"utf16":units}, "�a�😀"]));
        assert_eq!(binding(&encoded)?, value);
        assert!(output(&Value::Text(vec![0xff]), &base).is_err());
        for invalid in [
            json!({"utf16":[-1]}),
            json!({"utf16":[65536]}),
            json!({"utf16":[0.1]}),
            json!({"utf16":[0xd800], "extra":1}),
            json!({"utf16":[0xd83d, 0xde00]}),
            json!({"utf16":"invalid"}),
        ] {
            assert!(binding(&invalid).is_err());
        }
        Ok(())
    }

    #[test]
    fn special_numbers_survive_json_and_nested_bindings() -> Result<()> {
        let base = crate::parse_lenient("cf://example.com", None)?;
        for (number, literal) in [
            (-0.0, "-0"),
            (f64::NAN, "NaN"),
            (f64::INFINITY, "+Infinity"),
            (f64::NEG_INFINITY, "-Infinity"),
        ] {
            let value = Value::Array(vec![Some(Value::number(number))]);
            let encoded = serde_json::to_vec(&output(&value, &base)?)?;
            let decoded: Json = serde_json::from_slice(&encoded)?;
            assert_eq!(decoded, json!([{"/SpecialNumber@1": literal}]));
            assert_eq!(binding(&decoded)?, value);
        }
        for number in [0.0, -7.25, 3.5] {
            let value = Value::number(number);
            let encoded = output(&value, &base)?;
            assert_eq!(encoded, json!(number));
            assert_eq!(binding(&encoded)?, value);
        }
        for invalid in [
            json!("NaN"),
            json!({"/SpecialNumber@1": "Infinity"}),
            json!({"/SpecialNumber@1": 0}),
            json!({"/SpecialNumber@1": "-0", "extra": true}),
        ] {
            assert!(number_input(&invalid).is_none());
            if invalid.is_object() {
                assert!(binding(&invalid).is_err());
            }
        }
        Ok(())
    }

    #[test]
    fn bindings_preserve_nested_arrays_and_reject_unknown_objects() {
        assert_eq!(
            binding(&json!([[true, false], []])).unwrap(),
            Value::Array(vec![
                Some(Value::Array(vec![
                    Some(Value::Bool(true)),
                    Some(Value::Bool(false))
                ])),
                Some(Value::Array(vec![])),
            ])
        );
        assert!(binding(&json!([{"unknown":1}])).is_err());
        assert!(binding(&json!([{"1":true,"01":false}])).is_err());
        assert_eq!(
            binding(&json!([{"2":true}])).unwrap(),
            Value::Array(vec![Some(Value::Record([(2, Value::Bool(true))].into()))])
        );
    }

    #[test]
    fn a_nullable_argument_needs_no_case_name() {
        let case = |id, name: &str| Field {
            id,
            name: id.to_string(),
            optional: false,
            label: String::new(),
            ty: Type::Scalar(name.into()),
        };
        let [null, text, flag] = [case(0, "null"), case(1, "string"), case(2, "bool")];
        let found = |cases: &[&Field], v: Json| {
            let union = Type::Union(cases.iter().map(|case| (*case).clone()).collect());
            unnamed_case(&union, &v).map(|f| f.id)
        };

        assert_eq!(found(&[&null, &text], Json::Null), Some(0));
        assert_eq!(found(&[&null, &text], json!("2026-01-02")), Some(1));

        assert_eq!(found(&[&null, &text, &flag], Json::Null), Some(0));
        assert_eq!(
            found(&[&null, &text, &flag], json!({"1": "2026-01-02"})),
            None
        );

        assert_eq!(found(&[&text, &flag], Json::Null), None);
    }

    #[test]
    fn a_delivery_charges_repeated_field_and_literal_names() -> Result<()> {
        let base = crate::parse_lenient("cf://example.com", None)?;
        let field = |name: &str, ty| Field {
            id: 0,
            name: name.into(),
            optional: false,
            label: String::new(),
            ty,
        };
        let status = Type::Union(vec![field("open", Type::Scalar("unit".into()))]);
        let schema = Type::Array(Box::new(Type::Record(vec![field("status", status)])));
        let item = Value::Record([(0, Value::Enum(0))].into());
        let rows = Value::Array(vec![Some(item.clone()), Some(item)]);
        let mut budget = NameBudget(20);
        assert_eq!(
            budget.output_as(&rows, &base, Some(&schema))?,
            json!([{"status":"open"},{"status":"open"}])
        );
        assert_eq!(budget.0, 0);
        assert!(budget.output_as(&rows, &base, Some(&schema)).is_err());
        assert!(
            NameBudget(19)
                .output_as(&rows, &base, Some(&schema))
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn a_named_case_has_the_form_a_call_takes() -> Result<()> {
        let base = crate::parse_lenient("cf://example.com", None)?;
        let field = |id, name: &str, ty| Field {
            id,
            name: name.into(),
            optional: false,
            label: String::new(),
            ty,
        };
        let done = Type::Record(vec![field(0, "by", Type::Scalar("string".into()))]);
        let schema = Type::Union(vec![
            field(3, "open", Type::Scalar("unit".into())),
            field(5, "done", done),
        ]);
        let done = Value::Record([(0, Value::Text(b"Ada".to_vec()))].into());
        let done = Value::Union(5, Some(Box::new(done)));
        let mut names = NameBudget::default();
        assert_eq!(
            names.output_as(&done, &base, Some(&schema))?,
            json!({"done":{"by":"Ada"}})
        );
        assert_eq!(
            names.output_as(&Value::Union(3, None), &base, Some(&schema))?,
            json!("open")
        );
        assert_eq!(
            names.output_as(&done, &base, None)?,
            json!({"tag":5,"value":{"0":"Ada"}})
        );
        Ok(())
    }

    #[test]
    fn null_and_the_value_beside_it_print_without_a_case_name() -> Result<()> {
        let base = crate::parse_lenient("cf://example.com", None)?;
        let case = |id: u32, ty: &str| Field {
            id,
            name: id.to_string(),
            optional: false,
            label: String::new(),
            ty: Type::Scalar(ty.into()),
        };
        let mut names = NameBudget::default();
        let mut print = |cases: &[Field], tag, value: Option<Value>| {
            let value = Value::Union(tag, value.map(Box::new));
            names.output_as(&value, &base, Some(&Type::Union(cases.to_vec())))
        };
        let [null, text, flag, unit] = [
            case(0, "null"),
            case(1, "string"),
            case(2, "bool"),
            case(1, "unit"),
        ];
        let milk = || Some(Value::Text(b"milk".to_vec()));
        let two = [null.clone(), text.clone()];
        assert_eq!(print(&two, 0, Some(Value::Unit))?, Json::Null);
        assert_eq!(print(&two, 1, milk())?, json!("milk"));
        // Three cases need their names, and `null` does not.
        let three = [null.clone(), text, flag];
        assert_eq!(print(&three, 0, Some(Value::Unit))?, Json::Null);
        assert_eq!(print(&three, 1, milk())?, json!({"1":"milk"}));
        // A case without a value is known only by its name.
        assert_eq!(print(&[null, unit], 1, None)?, json!("1"));
        Ok(())
    }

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
