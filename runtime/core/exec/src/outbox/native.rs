//! Wire encoding and typed left join shared by the server and offline tests.
//! The host supplies the sink binding. Only data crosses the connector boundary.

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
use serde_json::{Value as Json, json};

pub struct Request {
    pub bytes: Vec<u8>,
    pub label: TimedLabel,
    reply: Reply,
}

enum Reply {
    Text,
    Object(Json),
    Http,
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

impl Request {
    /// Only a public, flat connector payload may cross the viewer to
    /// installer boundary. An HTTP demand must be a bodyless GET.
    pub fn public(payload: &Datum, labels: &LabelDictionary, demand: bool) -> Option<Vec<u8>> {
        let Value::Record(fields) = &*payload.value else {
            return None;
        };
        if payload.label != labels.public() || fields.values().any(|d| d.label != labels.public()) {
            return None;
        }
        if fields.len() == 3 {
            let Value::Text(method) = &*fields.get(&1)?.value else {
                return None;
            };
            if demand {
                if method.index_key() != b"GET"
                    || !matches!(&*fields.get(&2)?.value,Value::Text(t) if t.index_key().is_empty())
                {
                    return None;
                }
            } else if !matches!(method.index_key(), b"PUT" | b"PATCH" | b"POST" | b"DELETE") {
                return None;
            }
        } else if !demand {
            return None;
        }
        Some(Self::encode_fields(fields, labels.public())?.bytes)
    }

    pub fn encode(payload: &Datum, labels: &mut LabelDictionary) -> Option<Self> {
        let Value::Record(fields) = &*payload.value else {
            return None;
        };
        let mut label = payload.label.clone();
        for field in fields.values() {
            label = labels.join_ids(&label, &field.label).ok()?;
        }
        Self::encode_fields(fields, label)
    }

    fn encode_fields(fields: &PlanTable<u32, Datum>, label: TimedLabel) -> Option<Self> {
        let text = |i| match &*fields.get(&i)?.value {
            Value::Text(s) => String::from_utf16(&s.to_utf16()).ok(),
            _ => None,
        };
        let (bytes, reply) = match fields.len() {
            3 => {
                let path = text(0)?;
                if !path.starts_with('/') || path.starts_with("//") || path.contains(['\r', '\n']) {
                    return None;
                }
                let mut bytes = json!({"method":text(1)?,"path":path})
                    .to_string()
                    .into_bytes();
                bytes.push(b'\n');
                bytes.extend(text(2)?.as_bytes());
                (bytes, Reply::Http)
            }
            5 => {
                let mut obj = json!({"prompt":text(0)?});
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
        Some(match &self.reply {
            Reply::Http => {
                let (head, body) = std::str::from_utf8(bytes).ok()?.split_once('\n')?;
                let status = serde_json::from_str::<Json>(head).ok()?["status"].as_u64()?;
                if !(200..300).contains(&status) {
                    return None;
                }
                Value::Text(body.into())
            }
            Reply::Text => Value::Text(
                serde_json::from_slice::<Json>(bytes).ok()?["text"]
                    .as_str()?
                    .into(),
            ),
            Reply::Object(schema) => decode(schema, &serde_json::from_slice(bytes).ok()?, label)?,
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
    pub fn status(
        self,
        world: &mut World,
        status: Option<Result<Value, String>>,
        label: TimedLabel,
    ) {
        let datum = |v| Datum::new(v, label.clone());
        let mut record = PlanTable::from([(1, datum(Value::Bool(status.is_none())))]);
        match status {
            Some(Ok(v)) => {
                let value = datum(v);
                let ty = self.plan.inputs[&self.input].ty;
                if let TypeDef::Record { fields } = &self.plan.types[ty.0 as usize]
                    && fields
                        .get(&2)
                        .is_some_and(|field| client::valid_input(self.plan, field, &value))
                {
                    record.insert(2, value);
                } else {
                    record.insert(0, datum(Value::Text("Decode".into())));
                }
            }
            Some(Err(e)) => {
                record.insert(0, datum(Value::Text(e.as_str().into())));
            }
            None => {}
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

// Follow schema order even when optional members are absent. No reference,
// event binding, null, or other capability can be made by a response.
fn decode(schema: &Json, v: &Json, label: &TimedLabel) -> Option<Value> {
    let child = |schema, v| decode(schema, v, label).map(|v| Datum::new(v, label.clone()));
    Some(match schema["type"].as_str()? {
        "number" => Value::Number(Number::new(v.as_f64()?)),
        "string" => Value::Text(v.as_str()?.into()),
        "boolean" => Value::Bool(v.as_bool()?),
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
