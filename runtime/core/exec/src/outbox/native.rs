//! Wire encoding and typed left join shared by the server and offline tests.
//! The host supplies the sink binding. Only data crosses the connector boundary.

use std::collections::BTreeMap;

use super::{
    DerivedRequestKey, SinkId,
    derived::{Site, request_digest},
};
use crate::{Datum, Row, Value, World, client};
use commonfabric_core_ir::{
    identity::{Id, SpaceIdentity},
    plan::*,
};
use commonfabric_core_kernel::{LabelDictionary, TimedLabel};
use commonfabric_core_oplib::collections::{MAX_DEPTH, MAX_ELEMENTS, MAX_VALUE_BYTES};
use serde_json::{Value as Json, json};

/// Check the producer in the verified handler before the outbox joins
/// branch and payload labels. Only slot zero carries event arguments.
pub fn direct_event_input(
    plan: &ExecutablePlan,
    handler: HandlerId,
    site: &InstructionSite,
) -> bool {
    if plan
        .handlers
        .get(&handler)
        .is_none_or(|h| h.function != site.function)
        || !site.block_path.is_empty()
    {
        return false;
    }
    let Some(body) = plan
        .functions
        .get(site.function.0 as usize)
        .map(|f| &f.body)
    else {
        return false;
    };
    let index = site.instruction as usize;
    let Some(Operation::Enqueue { request, .. }) =
        body.instructions.get(index).map(|i| &i.operation)
    else {
        return false;
    };
    let Some(slot) = (request.0 as usize).checked_sub(body.parameters.len()) else {
        return false;
    };
    body.instructions[..index]
        .iter()
        .filter(|i| i.result.is_some())
        .nth(slot)
        .is_some_and(|i| {
            matches!(
                i.operation,
                Operation::RowGet {
                    row: ValueId(0),
                    ..
                }
            )
        })
}

pub struct Request {
    pub bytes: Vec<u8>,
    pub label: TimedLabel,
    reply: Reply,
}

enum Reply {
    Text,
    Object(Json),
    /// The body of a successful response, as text.
    HttpText,
    /// The body of a successful response, as JSON of this schema.
    HttpJson(Json),
    /// Any response, as a record of this schema with the status, the
    /// requested headers and the body.
    HttpResponse(Json),
}

pub fn input(plan: &ExecutablePlan, id: RuleId) -> Option<InputId> {
    if !commonfabric_core_verify::upgrade::fixed_response(plan, RelationId(id.0)) {
        return None;
    }
    let rule = plan.rules.get(&id)?;
    let def = plan.relations.get(&RelationId(id.0))?;
    let field = def.fields.get(&FieldId(match rule.trigger {
        RuleTrigger::Change => 12,
        RuleTrigger::Demand { .. } => 11,
        _ => return None,
    }))?;
    let view = match rule.trigger {
        RuleTrigger::Demand { view } => plan.views.get(&view)?,
        _ => plan.views.values().find(|view| view.query == rule.query)?,
    };
    if view.query != rule.query
        || !view.inputs.contains(&ViewInput::Relation {
            relation: RelationId(id.0),
        })
    {
        return None;
    }
    view.inputs
        .difference(&plan.queries.get(&rule.query)?.inputs)
        .find_map(|v| match v {
            ViewInput::Binding { input }
                if plan.inputs.get(input)?.ty == field.ty.ty
                    && matches!(plan.inputs[input].kind, InputKind::Value)
                    && plan.inputs[input].default.is_some() =>
            {
                Some(*input)
            }
            _ => None,
        })
}

/// Includes the presence of every optional and every nested author value.
pub fn disclosure(data: &Datum, labels: &mut LabelDictionary) -> Option<TimedLabel> {
    let mut label = data.label.clone();
    for child in data.children() {
        let nested = disclosure(child, labels)?;
        label = labels.join_ids(&label, &nested).ok()?;
    }
    Some(label)
}

fn public_data(data: &Datum, labels: &LabelDictionary) -> bool {
    labels.is_public(&data.label) && data.children().all(|child| public_data(child, labels))
}

fn present(data: &Datum) -> &Value {
    match &*data.value {
        Value::Some(inner) => &inner.value,
        other => other,
    }
}

/// The requested headers of a response schema, by their lowercase names.
fn header_names(response: &Json) -> Option<BTreeMap<String, String>> {
    let fields = response["properties"]["headers"]["properties"].as_object()?;
    Some(
        fields
            .keys()
            .map(|name| (name.to_ascii_lowercase(), name.clone()))
            .collect(),
    )
}

impl Request {
    /// An inactive arm and a missing or blank input have no request key.
    pub fn idle(payload: &Datum) -> bool {
        let Value::Record(fields) = present(payload) else {
            return matches!(present(payload), Value::Undefined);
        };
        fields.get(&0).is_some_and(|source| match present(source) {
            Value::Undefined => true,
            Value::Text(text) => text
                .to_utf16()
                .into_iter()
                .all(|unit| char::from_u32(unit.into()).is_some_and(char::is_whitespace)),
            _ => false,
        })
    }

    /// HTTP requests require a public payload, including all nested fields.
    pub fn public(payload: &Datum, labels: &LabelDictionary, demand: bool) -> Option<Vec<u8>> {
        if !public_data(payload, labels) || (demand && Self::idle(payload)) {
            return None;
        }
        let Value::Record(fields) = present(payload) else {
            return None;
        };
        if matches!(fields.len(), 3 | 4) {
            let Value::Text(method) = &*fields.get(&1)?.value else {
                return None;
            };
            if demand {
                if method.index_key() != b"GET"
                    || !matches!(&*fields.get(&2)?.value,Value::Text(t) if t.index_key().is_empty())
                {
                    return None;
                }
            } else if fields.len() != 3
                || !matches!(method.index_key(), b"PUT" | b"PATCH" | b"POST" | b"DELETE")
            {
                return None;
            }
        } else if !demand {
            return None;
        }
        Some(Self::encode_fields(fields, labels.public())?.bytes)
    }

    pub fn is_generation(payload: &Datum) -> bool {
        matches!(present(payload), Value::Record(fields) if matches!(fields.len(), 5 | 7))
    }

    /// Authenticated demand may carry a labeled model prompt. HTTP
    /// requests continue to use the public method and path checks.
    pub fn generation(payload: &Datum) -> Option<Vec<u8>> {
        let Value::Record(fields) = present(payload) else {
            return None;
        };
        if !Self::is_generation(payload) || Self::idle(payload) {
            return None;
        }
        Some(Self::encode_fields(fields, payload.label.clone())?.bytes)
    }

    pub fn encode(payload: &Datum, labels: &mut LabelDictionary) -> Option<Self> {
        let Value::Record(fields) = present(payload) else {
            return None;
        };
        if Self::idle(payload) {
            return None;
        }
        Self::encode_fields(fields, disclosure(payload, labels)?)
    }

    fn encode_fields(fields: &PlanTable<u32, Datum>, label: TimedLabel) -> Option<Self> {
        let text = |i| match present(fields.get(&i)?) {
            Value::Text(s) => String::from_utf16(&s.to_utf16()).ok(),
            _ => None,
        };
        let (bytes, reply) = match fields.len() {
            3 | 4 => {
                let path = text(0)?;
                if !path.starts_with('/') || path.starts_with("//") || path.contains(['\r', '\n']) {
                    return None;
                }
                let mut head = json!({"method":text(1)?,"path":path});
                let reply = if fields.len() == 4 {
                    let mut expects: Json = serde_json::from_str(&text(3)?).ok()?;
                    match expects.get_mut("response") {
                        Some(response) => {
                            let names = header_names(response)?;
                            if !names.is_empty() {
                                head["responseHeaders"] = names.into_keys().collect();
                            }
                            Reply::HttpResponse(response.take())
                        }
                        None => Reply::HttpJson(expects),
                    }
                } else {
                    Reply::HttpText
                };
                let mut bytes = head.to_string().into_bytes();
                bytes.push(b'\n');
                bytes.extend(text(2)?.as_bytes());
                (bytes, reply)
            }
            5 | 7 => {
                let mut obj = if fields.len() == 7 {
                    // Keep author data in the user prompt. Canonical JSON
                    // separates it from instructions and preserves structure.
                    let context =
                        encode_data(&serde_json::from_str(&text(6)?).ok()?, fields.get(&5)?)?;
                    json!({"prompt":json!({"context":context,"prompt":text(0)?}).to_string()})
                } else {
                    json!({"prompt":text(0)?})
                };
                for (idx, k) in [(1, "system"), (2, "model")] {
                    let s = text(idx)?;
                    if !s.is_empty() {
                        obj[k] = json!(s);
                    }
                }
                let Value::Int(n) = *fields.get(&3)?.value else {
                    return None;
                };
                if n > 0 {
                    obj["maxTokens"] = json!(n);
                }
                let schema = text(4)?;
                let reply = if schema.is_empty() {
                    Reply::Text
                } else {
                    let schema: Json = serde_json::from_str(&schema).ok()?;
                    obj["schema"] = schema.clone();
                    Reply::Object(schema)
                };
                (obj.to_string().into_bytes(), reply)
            }
            _ => return None,
        };
        Some(Self {
            bytes,
            label,
            reply,
        })
    }

    pub fn key(&self, site: &Site, sink: SinkId, class: u32, time: u64) -> DerivedRequestKey {
        DerivedRequestKey {
            instance: site.instance,
            call_site: site.call_site,
            digest: request_digest(sink, &[], &self.bytes),
            label_class: class,
            freshness_bucket: site.freshness_interval_ms.map_or(0, |i| time / i.get()),
        }
    }

    fn decode(&self, bytes: &[u8], label: &TimedLabel) -> Option<Value> {
        if bytes.len() > MAX_VALUE_BYTES {
            return None;
        }
        Some(match &self.reply {
            Reply::HttpText | Reply::HttpJson(_) | Reply::HttpResponse(_) => {
                let (head, body) = std::str::from_utf8(bytes).ok()?.split_once('\n')?;
                let mut head = response_json(head.as_bytes())?;
                let status = head["status"].as_u64()?;
                let ok = (200..300).contains(&status);
                match &self.reply {
                    Reply::HttpResponse(schema) => {
                        let headers: Json = header_names(schema)?
                            .into_iter()
                            .filter_map(|(lower, name)| {
                                Some((name, head["headers"].get_mut(lower)?.take()))
                            })
                            .collect();
                        let response =
                            json!({"headers": headers, "ok": ok, "status": status, "text": body});
                        decode_value(schema, &response, label)?
                    }
                    _ if !ok => return None,
                    Reply::HttpJson(schema) => {
                        decode_value(schema, &response_json(body.as_bytes())?, label)?
                    }
                    _ => Value::Text(body.into()),
                }
            }
            Reply::Text => Value::Text(response_json(bytes)?["text"].as_str()?.into()),
            Reply::Object(schema) => decode_value(schema, &response_json(bytes)?, label)?,
        })
    }

    /// Match the entire request key before exposing either the value or its state.
    pub fn join(
        &self,
        world: &mut World,
        labels: &mut LabelDictionary,
        space: &SpaceIdentity,
        slot: Slot<'_>,
        key: DerivedRequestKey,
        error: Option<String>,
    ) -> Option<()> {
        let row = world.rows.get(&crate::RowKey {
            relation: slot.relation,
            id: Id::from_bytes(key.row_id(space)),
        });
        let mut label = self.label.clone();
        let status = if let Some(row) = row {
            label = labels.join_ids(&label, &row.existence).ok()?;
            for field in row.fields.values() {
                label = labels.join_ids(&label, &field.label).ok()?;
            }
            let bytes = || match &*row.fields.get(&FieldId(10))?.value {
                Value::Bytes(b) => Some(b.0.as_slice()),
                _ => None,
            };
            match *row.fields.get(&FieldId(8))?.value {
                Value::Int(0) => None,
                Value::Int(1) => Some(
                    self.decode(bytes()?, &label)
                        .ok_or_else(|| "Decode".to_owned()),
                ),
                Value::Int(2) => Some(Err(bytes()
                    .and_then(|b| std::str::from_utf8(b).ok())
                    .unwrap_or("Connector")
                    .to_owned())),
                _ => return None,
            }
        } else {
            error.map(Err)
        };
        slot.status(world, status, label);
        Some(())
    }
}

#[derive(Clone, Copy)]
pub struct Slot<'a> {
    pub plan: &'a ExecutablePlan,
    pub instance: [u8; 32],
    pub input: InputId,
    pub relation: RelationId,
}

impl Slot<'_> {
    pub fn idle(self, world: &mut World, label: TimedLabel) {
        let pending = Datum::new(Value::Bool(false), label.clone());
        self.bind(
            world,
            FieldId(11),
            Datum::new(Value::Record([(1, pending)].into()), label),
        );
    }

    pub fn status(
        self,
        world: &mut World,
        status: Option<Result<Value, String>>,
        label: TimedLabel,
    ) {
        let datum = |v| Datum::new(v, label.clone());
        let mut record = PlanTable::from([(1, datum(Value::Bool(status.is_none())))]);
        let ty = self.plan.inputs[&self.input].ty;
        let member = |id, value| {
            let TypeDef::Record { fields } = &self.plan.types[ty.0 as usize] else {
                return None;
            };
            let field = fields.get(&id)?;
            let mut value = datum(value);
            if matches!(
                self.plan.types[field.ty.0 as usize],
                TypeDef::Optional { .. }
            ) && !matches!(*value.value, Value::Some(_) | Value::Undefined)
            {
                value = datum(Value::Some(value));
            }
            client::valid_input(self.plan, field, &value).then_some(value)
        };
        if let Some(status) = status {
            let result =
                status.and_then(|value| member(2, value).ok_or_else(|| "Decode".to_owned()));
            match result {
                Ok(value) => {
                    record.insert(2, value);
                }
                Err(error) => {
                    if let Some(value) = member(0, Value::Text(error.as_str().into())) {
                        record.insert(0, value);
                    }
                }
            }
        }
        self.bind(world, FieldId(11), datum(Value::Record(record)));
    }

    pub fn bind(self, world: &mut World, field: FieldId, data: Datum) {
        let key = client::session_key(self.instance, self.relation, 0);
        world.inputs.insert(self.input, (key.clone(), field));
        world.rows.insert(
            key,
            Row {
                existence: data.label.clone(),
                fields: [(field, data)].into(),
            },
        );
    }
}

// Follow schema order even when optional members are absent. A response makes
// only plain data, `null` where its type allows it, and no reference, event
// binding or other capability.
pub fn decode(schema: &Json, v: &Json, label: &TimedLabel) -> Option<Value> {
    bounded(v)?;
    decode_value(schema, v, label)
}

// Bound the parser's allocation before building the tree. Every element
// after the first in an array or object needs a comma outside a string.
fn response_json(bytes: &[u8]) -> Option<Json> {
    if bytes.len() > MAX_VALUE_BYTES {
        return None;
    }
    let mut depth = 0usize;
    let mut separators = MAX_ELEMENTS;
    let mut quoted = false;
    let mut iter = bytes.iter();
    while let Some(&byte) = iter.next() {
        match byte {
            b'\\' if quoted => {
                iter.next()?;
            }
            b'"' => quoted = !quoted,
            _ if quoted => {}
            b',' => separators = separators.checked_sub(1)?,
            b'[' | b'{' => {
                depth += 1;
                if depth > MAX_DEPTH {
                    return None;
                }
            }
            b']' | b'}' => depth = depth.checked_sub(1)?,
            _ => {}
        }
    }
    let value = serde_json::from_slice(bytes).ok()?;
    bounded(&value)?;
    Some(value)
}

fn bounded(root: &Json) -> Option<()> {
    fn visit(value: &Json, depth: usize, count: &mut usize, bytes: &mut usize) -> Option<()> {
        if depth >= MAX_DEPTH {
            return None;
        }
        *count = count.checked_sub(1)?;
        *bytes = bytes.checked_sub(std::mem::size_of::<Json>())?;
        match value {
            Json::Array(items) => {
                for item in items {
                    visit(item, depth + 1, count, bytes)?;
                }
            }
            Json::Object(fields) => {
                for (key, item) in fields {
                    *bytes = bytes.checked_sub(key.len())?;
                    visit(item, depth + 1, count, bytes)?;
                }
            }
            Json::String(text) => *bytes = bytes.checked_sub(text.len())?,
            _ => {}
        }
        Some(())
    }
    let mut count = MAX_ELEMENTS + 1;
    let mut bytes = MAX_VALUE_BYTES;
    visit(root, 0, &mut count, &mut bytes)
}

fn decode_value(schema: &Json, v: &Json, label: &TimedLabel) -> Option<Value> {
    if let Some(cases) = schema.get("anyOf") {
        let cases = cases.as_array()?;
        let nullable = cases.first()?["type"] == "null";
        for (tag, case) in cases.iter().enumerate() {
            let data = if nullable {
                decode_value(case, v, label)
            } else {
                primitive(case, v)
            };
            if let Some(data) = data {
                return Some(if cases.len() == 1 {
                    data
                } else {
                    Value::Union {
                        tag: tag as u32,
                        payload: Datum::new(data, label.clone()),
                    }
                });
            }
        }
        return None;
    }
    let child = |schema, v| decode_value(schema, v, label).map(|v| Datum::new(v, label.clone()));
    Some(match schema["type"].as_str()? {
        "string" if schema.get("enum").is_some() => {
            v.as_str()?;
            Value::Enum(
                schema["enum"]
                    .as_array()?
                    .iter()
                    .position(|item| item == v)? as u32,
            )
        }
        "number" | "string" | "boolean" | "null" => primitive(schema, v)?,
        "array" => Value::Array(
            v.as_array()?
                .iter()
                .map(|v| child(&schema["items"], v))
                .collect::<Option<_>>()?,
        ),
        "object" => {
            let fields = schema["properties"].as_object()?;
            let required = schema["required"].as_array()?;
            let obj = v.as_object()?;
            if obj.keys().any(|k| !fields.contains_key(k)) {
                return None;
            }
            let mut result = PlanTable::new();
            for (i, (k, s)) in fields.iter().enumerate() {
                if let Some(v) = obj.get(k) {
                    result.insert(i as u32, child(s, v)?);
                } else if required.iter().any(|r| r == k) {
                    return None;
                }
            }
            Value::Record(result)
        }
        _ => return None,
    })
}

fn primitive(schema: &Json, v: &Json) -> Option<Value> {
    let same =
        |allowed: &Json| allowed == v || (allowed.is_number() && allowed.as_f64() == v.as_f64());
    if schema.get("const").is_some_and(|c| !same(c))
        || schema
            .get("enum")
            .is_some_and(|values| !values.as_array().is_some_and(|a| a.iter().any(same)))
    {
        return None;
    }
    Some(match schema["type"].as_str()? {
        "number" => Value::Number(Number::new(v.as_f64()?)),
        "string" => Value::Text(v.as_str()?.into()),
        "boolean" => Value::Bool(v.as_bool()?),
        "null" if v.is_null() => Value::Null,
        _ => return None,
    })
}

/// Uses the declared names for numbered record fields. Missing members stay absent.
pub fn encode_data(schema: &Json, data: &Datum) -> Option<Json> {
    Some(match present(data) {
        Value::Number(n) => Json::Number(serde_json::Number::from_f64(f64::from_bits(n.bits()))?),
        Value::Text(s) => json!(String::from_utf16(&s.to_utf16()).ok()?),
        Value::Bool(b) => json!(b),
        Value::Null => Json::Null,
        Value::Enum(n) => schema.get("enum")?.get(*n as usize)?.clone(),
        Value::Union { tag, payload } => {
            encode_data(schema.get("anyOf")?.get(*tag as usize)?, payload)?
        }
        Value::Array(items) => Json::Array(
            items
                .iter()
                .map(|item| encode_data(&schema["items"], item))
                .collect::<Option<_>>()?,
        ),
        Value::Record(fields) => {
            let mut out = serde_json::Map::new();
            let names = schema["properties"].as_object()?;
            for (i, (name, shape)) in names.iter().enumerate() {
                if let Some(v) = fields.get(&(i as u32))
                    && !matches!(present(v), Value::Undefined)
                {
                    out.insert(name.clone(), encode_data(shape, v)?);
                }
            }
            Json::Object(out)
        }
        _ => return None,
    })
}

/// Evaluates an exported view with the same clearance checks as a subscription.
/// Its declared floor, existence and nested field labels all reach the dialog.
pub fn read_tool(
    eval: &crate::eval::Evaluator<'_>,
    view: ViewId,
    args: &[Datum],
    labels: &mut LabelDictionary,
    display: &commonfabric_core_kernel::Clearance,
    fuel: u64,
) -> Option<(Vec<Datum>, commonfabric_core_kernel::Label)> {
    let plan = eval.plan();
    let export = plan.interface.outputs.get(&view)?;
    let field = export.fields.values().next()?.field;
    let def = plan.views.get(&view)?;
    let floor = eval.view_label(&def.label, def.query, args, labels).ok()?;
    let mut output = eval
        .query(def.query, args, labels, fuel, &mut Default::default())
        .ok()?;
    output.existence = labels.join_ids(&output.existence, &floor).ok()?;
    let packed = client::views::pack(eval, display, view, &output, labels).ok()?;
    let mut label = packed.existence;
    for row in packed.rows {
        label = commonfabric_core_kernel::join_labels(&label, &row.label);
        for item in row.fields.values().flat_map(|f| &f.labels) {
            label = commonfabric_core_kernel::join_labels(&label, item);
        }
    }
    let rows = output
        .rows
        .iter()
        .map(|r| r.field(field).ok().cloned())
        .collect::<Option<_>>()?;
    Some((rows, label))
}

#[test]
fn a_request_with_a_typed_text_is_public_unless_somebody_may_not_read_it() {
    use commonfabric_core_kernel::{Atom, IntegrityAtom, Label};
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let sender = String::from("did:alice");
    let authored = IntegrityAtom::AuthoredBy {
        sender: sender.clone(),
        message_id: None,
    };
    let private = vec![vec![Atom::User(sender.clone())]];
    for (integrity, confidentiality, sent) in [
        (vec![], vec![], true),
        (vec![authored.clone()], vec![], true),
        (vec![crate::runtime::direct_event(sender)], vec![], true),
        (vec![authored], private, false),
    ] {
        let label = Label {
            confidentiality,
            integrity,
        };
        let label = labels.intern(label).unwrap();
        let field =
            |text: &str, label: &TimedLabel| Datum::new(Value::text(&text.into()), label.clone());
        let fields = [
            (0, field("/read", &label)),
            (1, field("GET", &public)),
            (2, field("", &public)),
        ];
        let payload = Datum::new(Value::Record(fields.into()), public.clone());
        let request = Request::public(&payload, &labels, true);
        assert_eq!(request.is_some(), sent, "{label:?}");
    }
}

#[test]
fn response_budget_counts_nested_values_depth_and_bytes() {
    let escaped = json!({"text": "\",[]".repeat(MAX_ELEMENTS + 2)});
    assert_eq!(response_json(escaped.to_string().as_bytes()), Some(escaped));
    assert!(response_json(json!([]).to_string().as_bytes()).is_some());
    assert!(
        response_json(
            Json::Array(vec![Json::Null; MAX_ELEMENTS + 2])
                .to_string()
                .as_bytes()
        )
        .is_none()
    );
    let mut nested = Json::Null;
    for _ in 0..MAX_DEPTH {
        nested = Json::Array(vec![nested]);
    }
    assert!(bounded(&nested).is_none());
    assert!(bounded(&Json::Array(vec![Json::Null; MAX_ELEMENTS])).is_some());
    assert!(bounded(&Json::Array(vec![Json::Null; MAX_ELEMENTS + 1])).is_none());
    assert!(bounded(&Json::String("a".repeat(MAX_VALUE_BYTES + 1))).is_none());
}
