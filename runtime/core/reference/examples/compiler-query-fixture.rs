//! Verifies compiler plans and runs query and handler fixtures for Deno tests.

use std::{collections::BTreeMap, io::Read as _};

use commonfabric_core_ir::{identity::SpaceIdentity, plan::*};
use commonfabric_core_kernel::{
    Atom, Clearance, IntegrityAtom, Label, LabelDictionary, MemoPosition, TimedLabel,
    make_principal,
};
use commonfabric_core_reference::plan_exec::*;
use commonfabric_core_verify::{BootstrapLibraryOp, verify_plan};
use serde_json::{Value as Json, json};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input)?;
    let request: Json = serde_json::from_str(&input)?;
    let hex = request["plan"].as_str().unwrap();
    let bytes = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16))
        .collect::<Result<Vec<_>, _>>()?;
    let plan = decode_executable(&bytes)?;
    verify_plan(&plan)?;

    let mut labels = LabelDictionary::new();
    if let Some(runs) = request["handlerRuns"].as_array() {
        println!(
            "{}",
            handler_runs(&plan, &request["rows"], runs, &mut labels)?
        );
        return Ok(());
    }
    let public = labels.public();
    let clearance = Clearance::new(&make_principal(0, &[]), &[], MemoPosition::default());
    let identity = SpaceIdentity::new(&[1; 32]);
    let mut cursor = None;
    let mut results = Vec::new();
    for run in request["runs"].as_array().unwrap() {
        let query = QueryId(id(&run["query"]));
        let entry = FunctionId(id(&run["entry"]));
        let mut world = fixture_world(&plan, &run["rows"], &public);
        for (input, value) in run["inputs"].as_object().into_iter().flatten() {
            let input = InputId(input.parse()?);
            world
                .inputs
                .insert(input, datum(&plan, plan.inputs[&input].ty, value, &public));
        }
        let mut args = Vec::new();
        let mut caller = run["arguments"].as_array().into_iter().flatten();
        for param in &plan.queries[&query].parameters {
            if param.source == ParameterSource::Caller {
                args.push(datum(&plan, param.ty, caller.next().unwrap(), &public));
            } else {
                let value = &run["bound"][param.id.0.to_string()];
                world
                    .query_parameters
                    .insert((query, param.id), datum(&plan, param.ty, value, &public));
            }
        }
        assert!(caller.next().is_none(), "unused caller argument");
        if let Some(cursor) = cursor.take() {
            world.cursors.insert(Bytes(b"page".to_vec()), cursor);
        }
        let environment = Environment {
            world: &world,
            clearance: &clearance,
            reader: None,
            library: &BTreeMap::new(),
            identity: &identity,
            ingress: 0,
        };
        let result = interpret(&plan, entry, args, &environment, &mut labels, 1_000_000)?;
        match result.result {
            Ok(value) => {
                if run["saveCursor"] == true {
                    let Value::Array(rows) = &*value.value else {
                        unreachable!()
                    };
                    cursor = Some(rows.last().unwrap().query_cursor().unwrap().clone());
                }
                results.push(json!({"value": output(&value)}));
            }
            Err(fault) => results.push(json!({"fault": format!("{:?}", fault.fault)})),
        }
    }
    println!("{}", Json::Array(results));
    Ok(())
}

fn fixture_world(plan: &ExecutablePlan, rows: &Json, public: &TimedLabel) -> World {
    let mut world = World {
        existence: plan
            .relations
            .keys()
            .map(|&id| (id, public.clone()))
            .collect(),
        field_labels: plan
            .relations
            .iter()
            .flat_map(|(&relation, definition)| {
                definition
                    .fields
                    .keys()
                    .map(move |&field| (relation, field))
            })
            .map(|field| (field, public.clone()))
            .collect(),
        ..World::default()
    };
    for row in rows.as_array().into_iter().flatten() {
        let key = row_key(row);
        let relation = &plan.relations[&key.relation];
        let input = datum(plan, relation.row_type, &row["fields"], public);
        let Value::Record(fields) = &*input.value else {
            unreachable!()
        };
        world.rows.insert(
            key.clone(),
            Row {
                existence: public.clone(),
                fields: fields
                    .iter()
                    .map(|(&id, v)| (FieldId(id), v.clone()))
                    .collect(),
            },
        );
        if let Some(order) = row["order"].as_u64() {
            world.row_order.insert(key, (order, public.clone()));
        }
    }
    world
}

/// Resolves demand-driven requests against supplied model responses.
struct Embeddings<'a>(&'a Json);

impl SnapshotReader for Embeddings<'_> {
    fn read(
        &self,
        request: Read,
        _world: &World,
        _staged: &[Staged],
        fuel: &mut commonfabric_core_oplib::Fuel,
    ) -> Result<ReadValue, ReadFault> {
        let Read::Embedding {
            sink, text: input, ..
        } = request
        else {
            panic!("unexpected fixture read")
        };
        let label = input.label.clone();
        fuel.charge(1).map_err(|_| ReadFault {
            fault: RunFault::FuelExhausted,
            label: label.clone(),
        })?;
        let key = output(&input);
        let response = self
            .0
            .get(sink)
            .and_then(|items| items.get(key.as_str().unwrap()))
            .expect("missing embedding fixture");
        let value = match response {
            Json::Null => Value::Undefined,
            Json::String(error) => Value::Text(Text::from(error.as_str())),
            Json::Array(numbers) => Value::Vector {
                origin: VectorOrigin::Model { digest: [1; 32] },
                components: numbers
                    .iter()
                    .map(|v| Component::new(v.as_f64().unwrap() as f32).unwrap())
                    .collect(),
            },
            _ => panic!("invalid embedding fixture"),
        };
        Ok(ReadValue {
            value: Datum::new(value, label.clone()),
            work_label: label,
        })
    }
}

fn handler_runs(
    plan: &ExecutablePlan,
    rows: &Json,
    runs: &[Json],
    labels: &mut LabelDictionary,
) -> Result<Json, Box<dyn std::error::Error>> {
    let public = labels.public();
    let mut world = fixture_world(plan, rows, &public);
    for (&relation, def) in &plan.relations {
        let fields = def
            .fields
            .keys()
            .map(|&field| Destination::Field(relation, field));
        for destination in std::iter::once(Destination::Membership(relation)).chain(fields) {
            world.destinations.insert(
                destination,
                WritePolicy {
                    ceiling: public.clone(),
                    integrity: None,
                },
            );
        }
    }
    for id in plan.handlers.keys() {
        world.destinations.insert(
            Destination::Handler(*id),
            WritePolicy {
                ceiling: public.clone(),
                integrity: None,
            },
        );
    }
    let library = BTreeMap::from([
        (
            LibraryOpId(BootstrapLibraryOp::NumberIsSafeInteger as u32),
            LibraryOp::Numeric("isSafeInteger"),
        ),
        (
            LibraryOpId(BootstrapLibraryOp::MathMax as u32),
            LibraryOp::Numeric("max"),
        ),
        (
            LibraryOpId(BootstrapLibraryOp::StringConcat as u32),
            LibraryOp::String("concat"),
        ),
        (
            LibraryOpId(BootstrapLibraryOp::NumberIsNaN as u32),
            LibraryOp::Numeric("isNaN"),
        ),
        (
            LibraryOpId(BootstrapLibraryOp::MathTrunc as u32),
            LibraryOp::Numeric("trunc"),
        ),
        (
            LibraryOpId(BootstrapLibraryOp::StringLess as u32),
            LibraryOp::String("less"),
        ),
        (
            LibraryOpId(BootstrapLibraryOp::StringGreater as u32),
            LibraryOp::String("greater"),
        ),
        (
            LibraryOpId(BootstrapLibraryOp::MathFloor as u32),
            LibraryOp::Numeric("floor"),
        ),
        (
            LibraryOpId(BootstrapLibraryOp::StringTrim as u32),
            LibraryOp::String("trim"),
        ),
        (
            LibraryOpId(BootstrapLibraryOp::RegExpTest as u32),
            LibraryOp::RegExp("test"),
        ),
    ]);
    for row in rows.as_array().into_iter().flatten() {
        let key = row_key(row);
        for (field, claims) in row["integrity"].as_object().into_iter().flatten() {
            let value = world
                .rows
                .get_mut(&key)
                .unwrap()
                .fields
                .get_mut(&FieldId(field.parse()?))
                .unwrap();
            value.label = labels.intern(Label {
                confidentiality: Vec::new(),
                integrity: serde_json::from_value::<Vec<IntegrityAtom>>(claims.clone())?,
            })?;
        }
    }
    let identity = SpaceIdentity::new(&[1; 32]);
    let owner = Atom::User("fixture-owner".into());
    let secret = labels.intern(Label {
        confidentiality: vec![vec![owner.clone()]],
        integrity: Vec::new(),
    })?;
    let actor = Clearance::new(
        &make_principal(0, std::slice::from_ref(&owner)),
        &[],
        MemoPosition::default(),
    );
    let observer = Clearance::new(&make_principal(0, &[]), &[], MemoPosition::default());
    let mut results = Vec::new();
    world.embeddings.insert(
        "embedder".into(),
        EmbeddingBinding {
            model: [1; 32],
            dimension: 2,
            ceiling: secret.clone(),
            response: public.clone(),
        },
    );
    let mut created = BTreeMap::new();
    for step in runs {
        let mut step = step.clone();
        resolve_creations(&mut step, &created);
        let handler = HandlerId(id(&step["handler"]));
        let definition = &plan.handlers[&handler];
        let function = &plan.functions[definition.function.0 as usize];
        let input = step["args"].as_array().unwrap();
        assert_eq!(function.body.parameters.len(), input.len());
        let event_label = labels.intern(Label {
            confidentiality: if step["secretEvent"] == true {
                vec![vec![owner.clone()]]
            } else {
                Vec::new()
            },
            integrity: step
                .get("eventIntegrity")
                .map(|claims| serde_json::from_value::<Vec<IntegrityAtom>>(claims.clone()))
                .transpose()?
                .unwrap_or_default(),
        })?;
        let arguments = function
            .body
            .parameters
            .iter()
            .zip(input)
            .enumerate()
            .map(|(index, (&ty, value))| {
                datum(
                    plan,
                    ty,
                    value,
                    if index == 0 { &event_label } else { &public },
                )
            })
            .collect();
        let issuer = Text::from(step["issuer"].as_str().unwrap_or("fixture-owner"));
        world.context.insert(
            ContextValue::Principal,
            Datum::new(Value::Principal(issuer), public.clone()),
        );
        let time = step["time"].as_i64().unwrap_or_default();
        world.context.insert(
            ContextValue::Time,
            Datum::new(Value::Time(time), public.clone()),
        );
        let environment = Environment {
            world: &world,
            clearance: &actor,
            reader: None,
            library: &library,
            identity: &identity,
            ingress: step["ingress"].as_u64().unwrap(),
        };
        let run = interpret_handler(
            plan,
            handler,
            arguments,
            &environment,
            labels,
            step["fuel"].as_u64().unwrap_or(1_000_000),
        )?;
        let visible = run.visible_to(&observer, labels)?;
        let (value, fault, label) = match &run.result {
            Ok(v) => (output(v), None, &v.label),
            Err(f) => {
                let reason = match &f.fault {
                    RunFault::FailedAssertion(text) => String::from_utf16(&text.to_utf16())?,
                    other => format!("{other:?}"),
                };
                (Json::Null, Some(reason), &f.label)
            }
        };
        let changes = run.changes.iter().map(|entry| match &entry.change {
            Change::Create(key, row) => json!({"create": key.id.to_string(), "relation": key.relation.0, "fields": row_fields(row)}),
            Change::Set(key, field, value) => json!({"set": key.id.to_string(), "relation":key.relation.0, "field": field.0, "value": output(value)}),
            Change::Remove(key) => json!({"remove": key.id.to_string()}),
            Change::MoveAfter(key,anchor)=>json!({"move":key.id.to_string(),"after":anchor.id.to_string()}),
            Change::Send(id, event) => json!({"send": id.0, "event": output(event)}),
            other => panic!("unsupported fixture change {other:?}"),
        }).collect::<Vec<_>>();
        if step["apply"] != false {
            run.apply_rows(&mut world);
            if let Some(name) = step["save"].as_str() {
                let key = run
                    .changes
                    .iter()
                    .find_map(|entry| {
                        if let Change::Create(k, _) = &entry.change {
                            Some(k)
                        } else {
                            None
                        }
                    })
                    .unwrap_or_else(|| {
                        panic!(
                            "step {} expected row creation, got {fault:?}",
                            step["ingress"]
                        )
                    });
                created.insert(
                    name.to_string(),
                    json!({"relation":key.relation.0,"id":key.id.to_string()}),
                );
            }
        }
        let mut queries = BTreeMap::new();
        if let Some(bindings) = step["bindings"].as_object() {
            for (&qid, query) in &plan.queries {
                for param in &query.parameters {
                    let value = match param.source {
                        ParameterSource::Input { input } => {
                            let source = &bindings[&input.0.to_string()];
                            let key = row_key(source);
                            world.rows[&key]
                                .fields
                                .get(&FieldId(id(&source["field"])))
                                .cloned()
                                .unwrap_or_else(|| Datum::new(Value::Undefined, public.clone()))
                        }
                        ParameterSource::Viewer => world.context[&ContextValue::Principal].clone(),
                        ParameterSource::CurrentDate => {
                            Datum::new(Value::Date(time.div_euclid(86_400)), public.clone())
                        }
                        _ => panic!("unsupported query parameter"),
                    };
                    world.query_parameters.insert((qid, param.id), value);
                }
                let env = Environment {
                    world: &world,
                    clearance: &actor,
                    reader: Some(&Embeddings(&step["embeddings"])),
                    library: &library,
                    identity: &identity,
                    ingress: 0,
                };
                let run = interpret_query(plan, qid, vec![], &env, labels, 10_000_000)?;
                let value = run
                    .result
                    .unwrap_or_else(|error| panic!("query {qid:?}: {error:?}"));
                queries.insert(qid.0, output(&value));
            }
        }
        let mut rows = Vec::new();
        for (key, row) in &world.rows {
            let mut record =
                json!({"id":key.id.to_string(),"relation":key.relation.0,"fields":row_fields(row)});
            for (field, value) in &row.fields {
                let label = labels.resolve(&value.label)?;
                if !label.integrity().is_empty() {
                    record["integrity"][field.0.to_string()] = json!(label.integrity());
                }
            }
            rows.push(record);
        }
        results.push(json!({
            "queries":queries, "value": value, "fault": fault, "changes": changes, "rows": rows,
            "public": labels.can_access_id(&observer, label)?,
            "visible": format!("{visible:?}"),
        }));
    }
    Ok(Json::Array(results))
}

/// Resolves a step's handles to the full identities minted by earlier steps.
fn resolve_creations(value: &mut Json, created: &BTreeMap<String, Json>) {
    if let Some(name) = value.get("created").and_then(Json::as_str) {
        *value = created[name].clone();
    } else {
        match value {
            Json::Object(map) => map.values_mut().for_each(|v| resolve_creations(v, created)),
            Json::Array(items) => items.iter_mut().for_each(|v| resolve_creations(v, created)),
            _ => {}
        }
    }
}

fn row_fields(row: &Row) -> Json {
    Json::Object(
        row.fields
            .iter()
            .map(|(id, datum)| (id.0.to_string(), output(datum)))
            .collect(),
    )
}

fn id(json: &Json) -> u32 {
    u32::try_from(json.as_u64().unwrap()).unwrap()
}

fn row_key(json: &Json) -> RowKey {
    RowKey {
        relation: RelationId(id(&json["relation"])),
        id: match json["id"].as_str() {
            Some(id) => id.parse().unwrap(),
            None => format!("cfrow1:{:064x}", id(&json["id"])).parse().unwrap(),
        },
    }
}

fn datum(plan: &ExecutablePlan, ty: TypeId, json: &Json, label: &TimedLabel) -> Datum {
    let child = |ty, json| datum(plan, ty, json, label);
    let text = || Text::from_utf16(&json.as_str().unwrap().encode_utf16().collect::<Vec<_>>());
    let field = |id: u32, field: &FieldType| {
        json.get(id.to_string()).map(|json| {
            let value = child(field.ty, json);
            (id, value)
        })
    };
    let value = match &plan.types[ty.0 as usize] {
        TypeDef::Unit => Value::Undefined,
        TypeDef::Bool => Value::Bool(json.as_bool().unwrap()),
        TypeDef::Number => Value::Number(Number::new(json.as_f64().unwrap())),
        TypeDef::Int => Value::Int(json.as_str().unwrap().parse().unwrap()),
        TypeDef::String => Value::Text(text()),
        TypeDef::Principal => Value::Principal(text()),
        TypeDef::Date => Value::Date(json.as_i64().unwrap()),
        TypeDef::Time => Value::Time(json.as_i64().unwrap()),
        TypeDef::Opaque => Value::Opaque(Bytes(json.as_str().unwrap().as_bytes().to_vec())),
        TypeDef::Union { cases } => {
            let tag = id(&json["tag"]);
            Value::Union {
                tag,
                payload: child(cases[&tag], &json["payload"]),
            }
        }
        TypeDef::Enum { cases } => {
            let tag = id(json);
            assert!(cases.contains_key(&tag));
            Value::Enum(tag)
        }
        TypeDef::Reference {
            kind: RefKind::RowRef { .. },
        } => Value::Reference(Reference::Row(row_key(json))),
        TypeDef::Reference {
            kind: RefKind::Writable { field, .. } | RefKind::FieldRef { field, .. },
        } => Value::Reference(Reference::Field {
            row: row_key(json),
            field: *field,
            writable: matches!(
                plan.types[ty.0 as usize],
                TypeDef::Reference {
                    kind: RefKind::Writable { .. }
                }
            ),
        }),
        TypeDef::Vector {
            source: VectorSource::Numbers,
        } => Value::Vector {
            origin: VectorOrigin::Numbers,
            components: json
                .as_array()
                .unwrap()
                .iter()
                .map(|value| Component::new(value.as_f64().unwrap() as f32).unwrap())
                .collect(),
        },
        TypeDef::Array { element } => Value::Array(
            json.as_array()
                .unwrap()
                .iter()
                .map(|v| child(*element, v))
                .collect(),
        ),
        TypeDef::Row { fields } => Value::Record(
            fields
                .iter()
                .filter_map(|(id, ty)| field(id.0, ty))
                .collect(),
        ),
        TypeDef::Record { fields } => Value::Record(
            fields
                .iter()
                .filter_map(|(&id, ty)| field(id, ty))
                .collect(),
        ),
        TypeDef::Optional { .. } if json.is_null() => Value::Undefined,
        TypeDef::Optional { value } => Value::Some(child(*value, json)),
        TypeDef::Available { value } => match json.get("reason").and_then(Json::as_str) {
            Some("pending") => Value::Reason(UnavailableReason::Pending),
            Some("refused") => Value::Reason(UnavailableReason::Refused),
            Some(other) => panic!("unsupported fixture reason {other}"),
            None => return child(*value, json),
        },
        ty => panic!("unsupported fixture input {ty:?}"),
    };
    Datum::new(value, label.clone())
}

fn output(datum: &Datum) -> Json {
    match &*datum.value {
        Value::Undefined => Json::Null,
        Value::Some(value) => output(value),
        Value::Int(value) => json!(value.to_string()),
        Value::Bool(value) => json!(value),
        Value::Number(value) => json!(f64::from_bits(value.bits())),
        Value::Text(value) | Value::Principal(value) => {
            json!(String::from_utf16(&value.to_utf16()).unwrap())
        }
        Value::Vector { components, .. } => json!(
            components
                .iter()
                .map(|v| f32::from_bits(v.bits()))
                .collect::<Vec<_>>()
        ),
        Value::Reference(Reference::Row(row)) => {
            let id = row.id.to_string();
            let value = if id[7..id.len() - 8].bytes().all(|c| c == b'0') {
                json!(u32::from_str_radix(&id[id.len() - 8..], 16).unwrap())
            } else {
                json!(id)
            };
            json!({"relation": row.relation.0, "id": value})
        }
        Value::Union { tag, payload } => json!({"tag":tag,"payload":output(payload)}),
        Value::Enum(tag) => json!(tag),
        Value::Record(fields) => Json::Object(
            fields
                .iter()
                .map(|(id, v)| (id.to_string(), output(v)))
                .collect(),
        ),
        Value::Array(values) => Json::Array(values.iter().map(output).collect()),
        value => panic!("unsupported fixture result {value:?}"),
    }
}
