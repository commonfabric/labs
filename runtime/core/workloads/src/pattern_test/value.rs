//! Evaluation of closed step expressions and structural comparisons.

use super::*;

/// `null` in a result. `Json::Null` stands for `undefined`.
fn null() -> Json {
    json!({ "\0null": null })
}

/// Gives a value, and all that it holds, one label. The arguments of an event
/// of a person limit nobody, also for a value that the page showed under
/// another label.
pub(super) fn relabel(datum: &mut Datum, label: &TimedLabel) {
    let each = |child: &mut Datum| relabel(child, label);
    match std::rc::Rc::make_mut(&mut datum.value) {
        Value::Record(fields) => fields.values_mut().for_each(each),
        Value::Object(fields) => fields.iter_mut().for_each(|(_, value)| each(value)),
        Value::Array(items) | Value::Set(items) => items.iter_mut().for_each(each),
        Value::Map(entries) => entries.iter_mut().for_each(|(key, value)| {
            each(key);
            each(value);
        }),
        Value::Some(inner) | Value::Union { payload: inner, .. } => each(inner),
        Value::Reference(commonfabric_core_exec::Reference::Pattern { bindings, .. }) => {
            bindings.values_mut().for_each(each);
        }
        _ => {}
    }
    datum.label = label.clone();
}

pub(super) fn evaluate(
    e: &Expr,
    space: &[u8; 32],
    instances: &[[u8; 32]],
    read: &mut impl FnMut(&Export, Option<Json>) -> Result<Json>,
    slots: &mut Vec<Json>,
) -> Result<Json> {
    use Expr::*;
    let mut eval = |e| evaluate(e, space, instances, read, slots);
    let number = |x: &Json| x.as_f64().ok_or("expected a number");
    let boolean = |x: &Json| x.as_bool().ok_or("expected a boolean");
    Ok(match e {
        Undefined => Json::Null,
        Null => null(),
        Bool(b) => json!(b),
        Number(n) => json!(f64::from_bits(n.bits())),
        String(s) => json!(s),
        MockFile(media, bytes) => json!({
            "space": space,
            "hash": content_hash(bytes.as_bytes()),
            "type": media,
            "size": bytes.len() as f64,
        }),
        Instance(i) => json!(instances.get(*i).ok_or("missing instance")?),
        Slot(i) => slots.get(*i).ok_or("missing expression binding")?.clone(),
        Record(fields) => Json::Object(
            fields
                .iter()
                .map(|(k, v)| Ok((k.clone(), eval(v)?)))
                .collect::<Result<_>>()?,
        ),
        Array(items) => Json::Array(items.iter().map(eval).collect::<Result<_>>()?),
        Read(target, params) => {
            let params = params.as_deref().map(eval).transpose()?;
            read(target, params)?
        }
        Field(value, k) => {
            let value = eval(value)?;
            match (&value, k.as_str()) {
                (Json::Array(a), "length") => json!(a.len() as f64),
                (Json::String(s), "length") => json!(s.encode_utf16().count() as f64),
                _ => value.get(k).cloned().unwrap_or_default(),
            }
        }
        Index(list, i) => {
            let array = eval(list)?;
            let i = number(&eval(i)?)?;
            if i < 0. || i.fract() != 0. {
                Json::Null
            } else {
                array.get(i as usize).cloned().unwrap_or_default()
            }
        }
        Unary(op, x) => {
            if op == "!" {
                json!(!boolean(&eval(x)?)?)
            } else {
                json!(-number(&eval(x)?)?)
            }
        }
        If(c, x, y) => {
            if boolean(&eval(c)?)? {
                eval(x)?
            } else {
                eval(y)?
            }
        }
        Binary(op, x, y) => {
            let a = eval(x)?;
            if op == "&&" && !boolean(&a)? || op == "||" && boolean(&a)? {
                return Ok(a);
            }
            let b = eval(y)?;
            match op.as_str() {
                "&&" | "||" => b,
                "===" => json!(a == b),
                "!==" => json!(a != b),
                "+" if a.is_string() => json!(format!(
                    "{}{}",
                    a.as_str().unwrap(),
                    b.as_str().ok_or("expected text")?
                )),
                op => {
                    let (a, b) = (number(&a)?, number(&b)?);
                    match op {
                        "+" => json!(a + b),
                        "-" => json!(a - b),
                        "*" => json!(a * b),
                        "/" => json!(a / b),
                        "%" => json!(a % b),
                        "<" => json!(a < b),
                        ">" => json!(a > b),
                        "<=" => json!(a <= b),
                        ">=" => json!(a >= b),
                        _ => return Err("invalid operator".into()),
                    }
                }
            }
        }
        Iterate(op, list, body) => {
            let mut out = vec![];
            for item in eval(list)?.as_array().ok_or("expected list")? {
                slots.push(item.clone());
                let x = evaluate(body, space, instances, read, slots)?;
                slots.pop();
                match op.as_str() {
                    "map" => out.push(x),
                    "filter" if boolean(&x)? => out.push(item.clone()),
                    "some" if boolean(&x)? => return Ok(json!(true)),
                    "every" if !boolean(&x)? => return Ok(json!(false)),
                    _ => {}
                }
            }
            match op.as_str() {
                "some" => json!(false),
                "every" => json!(true),
                _ => Json::Array(out),
            }
        }
    })
}

pub(super) fn datum(
    plan: &ExecutablePlan,
    ty: TypeId,
    v: &Json,
    label: &TimedLabel,
) -> Result<Datum> {
    input_datum(plan, ty, v, label, None)
}

pub(super) fn input_datum(
    plan: &ExecutablePlan,
    ty: TypeId,
    v: &Json,
    label: &TimedLabel,
    mut shape: Option<&Shape>,
) -> Result<Datum> {
    while let Some(Shape::Optional(inner)) = shape {
        shape = Some(inner);
    }
    let fail = || format!("invalid value {v} for {ty:?}");
    let value = match &plan.types[ty.0 as usize] {
        TypeDef::Unit => Value::Undefined,
        TypeDef::Optional { .. } if v.is_null() => Value::Undefined,
        TypeDef::Optional { value } => Value::Some(input_datum(plan, *value, v, label, shape)?),
        TypeDef::Bool => Value::Bool(v.as_bool().ok_or_else(fail)?),
        TypeDef::String => Value::Text(v.as_str().ok_or_else(fail)?.into()),
        TypeDef::Blob => Value::Blob(Box::new(commonfabric_core_store::schema::BlobRef {
            space: serde_json::from_value(v["space"].clone()).map_err(debug)?,
            hash: serde_json::from_value(v["hash"].clone()).map_err(debug)?,
            media_type: v["type"].as_str().ok_or_else(fail)?.into(),
            size: v["size"].as_f64().ok_or_else(fail)? as u64,
            upload: None,
        })),
        TypeDef::Principal => Value::Principal(v.as_str().ok_or_else(fail)?.into()),
        TypeDef::Enum { cases } => {
            let name = Text::from(v.as_str().ok_or_else(fail)?);
            let (&tag, _) = cases
                .iter()
                .find(|(_, case)| **case == name)
                .ok_or_else(fail)?;
            Value::Enum(tag)
        }
        TypeDef::Number => Value::Number(Number::new(v.as_f64().ok_or_else(fail)?)),
        TypeDef::Array { element } => Value::Array(
            v.as_array()
                .ok_or_else(fail)?
                .iter()
                .map(|v| {
                    let item = match shape {
                        Some(Shape::Array(item)) => Some(item.as_ref()),
                        _ => None,
                    };
                    input_datum(plan, *element, v, label, item)
                })
                .collect::<Result<_>>()?,
        ),
        TypeDef::Row { fields } => record(
            plan,
            fields.iter().map(|(id, f)| (id.0, f)),
            v,
            label,
            shape,
        )?,
        TypeDef::Reference {
            kind: RefKind::Instance { .. },
        } => {
            let bytes: [u8; 32] = serde_json::from_value(v.clone()).map_err(debug)?;
            Value::Reference(commonfabric_core_exec::Reference::Handle(
                commonfabric_core_ir::identity::Id::from_bytes(bytes),
            ))
        }
        TypeDef::Record { fields } => {
            record(plan, fields.iter().map(|(&id, f)| (id, f)), v, label, shape)?
        }
        TypeDef::Null if *v == null() => Value::Null,
        TypeDef::Union { cases } => {
            let (tag, ty) = nullable_case(plan, cases, *v == null()).ok_or_else(fail)?;
            let shape = match shape {
                Some(Shape::Union(shapes)) => shapes.get(tag as usize),
                _ => None,
            };
            Value::Union {
                tag,
                payload: input_datum(plan, ty, v, label, shape)?,
            }
        }
        _ => return Err(fail()),
    };
    Ok(Datum::new(value, label.clone()))
}

/// The case of `T | null` for `null` or for any other value.
pub(super) fn nullable_case(
    plan: &ExecutablePlan,
    cases: &PlanTable<u32, TypeId>,
    null: bool,
) -> Option<(u32, TypeId)> {
    let is_null = |ty: TypeId| matches!(plan.types[ty.0 as usize], TypeDef::Null);
    if cases.len() != 2 || !cases.values().any(|ty| is_null(*ty)) {
        return None;
    }
    let mut cases = cases.iter().map(|(&tag, &ty)| (tag, ty));
    cases.find(|(_, ty)| is_null(*ty) == null)
}

// Pair names with the complete schema before looking up supplied values.
// A missing optional member must leave every later slot in place.
fn record<'a>(
    plan: &ExecutablePlan,
    fields: impl ExactSizeIterator<Item = (u32, &'a FieldType)>,
    v: &Json,
    label: &TimedLabel,
    shape: Option<&Shape>,
) -> Result<Value> {
    if let Some(Shape::Record(names)) = shape {
        if !v.is_object() || names.len() != fields.len() {
            return Err(format!("invalid record {v}"));
        }
        let mut record = PlanTable::new();
        for ((name, shape), (id, f)) in names.iter().zip(fields) {
            if let Some(value) = v.get(name).filter(|v| !f.optional || !v.is_null()) {
                record.insert(id, input_datum(plan, f.ty, value, label, Some(shape))?);
            } else if !f.optional {
                return Err(format!("missing field `{name}`"));
            }
        }
        return Ok(Value::Record(record));
    }
    let values = v
        .as_object()
        .map(|o| o.values().collect::<Vec<_>>())
        .unwrap_or_else(|| if v.is_null() { vec![] } else { vec![v] });
    Ok(Value::Record(
        fields
            .zip(values)
            .map(|((id, f), v)| Ok((id, datum(plan, f.ty, v, label)?)))
            .collect::<Result<_>>()?,
    ))
}

/// One allowance covers every column, array element and repeated row in a read.
pub(super) struct Budget(usize);

impl Budget {
    pub(super) fn new() -> Self {
        Self(65_536)
    }

    fn charge(&mut self) -> Result<()> {
        self.0 = self
            .0
            .checked_sub(1)
            .ok_or("projection node limit exceeded")?;
        Ok(())
    }
}

type ResolveRow<'a> = dyn FnMut(&RowKey, TypeId, &Shape, &mut Budget) -> Result<Json> + 'a;

/// Projects named columns in the source shape using the view or relation IDs.
pub(super) fn project_columns(
    plan: &ExecutablePlan,
    row_type: TypeId,
    names: &Map<String, Shape>,
    ids: &Map<String, u32>,
    values: &PlanTable<u32, Datum>,
    budget: &mut Budget,
    resolve: &mut ResolveRow<'_>,
) -> Result<Json> {
    budget.charge()?;
    let TypeDef::Row { fields } = &plan.types[row_type.0 as usize] else {
        return Err("missing view row".into());
    };
    let mut record = serde_json::Map::new();
    for (name, shape) in names {
        if matches!(shape, Shape::Undefined) {
            continue;
        }
        let Some(id) = ids.get(name) else {
            if matches!(shape, Shape::Optional(_)) {
                continue;
            }
            return Err(format!("missing column `{name}`"));
        };
        let field = fields.get(&FieldId(*id)).ok_or("unknown column")?;
        match values.get(id) {
            Some(v) if !matches!(*v.value, Value::Undefined) => {
                record.insert(
                    name.clone(),
                    project_with(plan, field.ty, v, shape, budget, resolve)?,
                );
            }
            _ if field.optional || matches!(shape, Shape::Optional(_)) => {}
            _ => return Err(format!("missing required field `{name}`")),
        }
    }
    Ok(Json::Object(record))
}

pub(super) fn project(plan: &ExecutablePlan, ty: TypeId, v: &Datum, shape: &Shape) -> Result<Json> {
    project_with(plan, ty, v, shape, &mut Budget::new(), &mut |_, _, _, _| {
        Err("expected a control property".into())
    })
}

/// Finds the variant of a tagged union that a record belongs to. The plan can
/// number the cases in another order than the type of the export lists them.
fn tagged_variant<'a>(
    plan: &ExecutablePlan,
    ty: TypeId,
    v: &Datum,
    variants: &'a [Shape],
) -> Option<&'a Shape> {
    let (TypeDef::Record { fields }, Value::Record(values)) =
        (&plan.types[ty.0 as usize], &*v.value)
    else {
        return None;
    };
    let holds =
        |slot: &u32, field: &FieldType, want: &str| match values.get(slot).map(|v| &*v.value) {
            Some(Value::Text(value)) => text(value) == want,
            Some(Value::Enum(tag)) => match &plan.types[field.ty.0 as usize] {
                TypeDef::Enum { cases } => cases.get(tag).is_some_and(|name| text(name) == want),
                _ => false,
            },
            _ => false,
        };
    variants.iter().find(|variant| {
        let Shape::Record(names) = variant else {
            return false;
        };
        let shapes: Vec<_> = names
            .values()
            .filter(|shape| !matches!(shape, Shape::Undefined))
            .collect();
        let mut tags = shapes
            .iter()
            .zip(fields.iter())
            .filter_map(|(shape, (slot, field))| match shape {
                Shape::Literal(want) => Some(holds(slot, field, want)),
                _ => None,
            })
            .peekable();
        shapes.len() == fields.len() && tags.peek().is_some() && tags.all(|holds| holds)
    })
}

/// Walks the full export shape with the actor's row resolver at every depth.
pub(super) fn project_with(
    plan: &ExecutablePlan,
    ty: TypeId,
    v: &Datum,
    shape: &Shape,
    budget: &mut Budget,
    resolve: &mut ResolveRow<'_>,
) -> Result<Json> {
    budget.charge()?;
    if let Shape::Optional(t) = shape {
        return project_with(plan, ty, v, t, budget, resolve);
    }
    let def = &plan.types[ty.0 as usize];
    Ok(match &*v.value {
        Value::Undefined => Json::Null,
        Value::Null => null(),
        Value::Some(v) => {
            let inner = match def {
                TypeDef::Optional { value } => *value,
                _ => ty,
            };
            project_with(plan, inner, v, shape, budget, resolve)?
        }
        Value::Blob(file) => json!({
            "space": file.space,
            "hash": file.hash,
            "type": file.media_type,
            "size": file.size as f64,
        }),
        Value::Text(t) | Value::Principal(t) => json!(text(t)),
        Value::Enum(tag) => {
            let TypeDef::Enum { cases } = def else {
                return Err("expected an enum export".into());
            };
            json!(text(cases.get(tag).ok_or("unknown enum case")?))
        }
        Value::Union { tag, payload } => {
            let (TypeDef::Union { cases }, Shape::Union(variants)) = (def, shape) else {
                return Err("expected a union export".into());
            };
            let ty = *cases.get(tag).ok_or("unknown union case")?;
            let variant = tagged_variant(plan, ty, payload, variants)
                .or_else(|| variants.get(*tag as usize))
                .ok_or("missing union case shape")?;
            project_with(plan, ty, payload, variant, budget, resolve)?
        }
        Value::Reference(commonfabric_core_exec::Reference::Row(key)) => {
            let TypeDef::Reference {
                kind: RefKind::RowRef { row_type },
            } = def
            else {
                return Err("expected a row export".into());
            };
            resolve(key, *row_type, shape, budget)?
        }
        Value::Reference(commonfabric_core_exec::Reference::Handle(id))
            if matches!(shape, Shape::Instance) =>
        {
            json!(id.as_bytes())
        }
        Value::Bool(b) => json!(b),
        Value::Number(n) => json!(f64::from_bits(n.bits())),
        Value::Int(n) => json!(n),
        Value::Array(xs) => {
            let (Shape::Array(t), TypeDef::Array { element }) = (shape, def) else {
                return Err("expected an array export".into());
            };
            Json::Array(
                xs.iter()
                    .map(|v| project_with(plan, *element, v, t, budget, resolve))
                    .collect::<Result<_>>()?,
            )
        }
        Value::Record(vs) => {
            let (Shape::Record(fs), TypeDef::Record { fields }) = (shape, def) else {
                return Err("expected a record export".into());
            };
            let mut record = serde_json::Map::new();
            let mut slots = fields.iter();
            for (name, shape) in fs {
                // Tests can name an inferred `undefined` field, but only
                // fields with a payload occupy slots in the lowered record.
                if matches!(shape, Shape::Undefined) {
                    continue;
                }
                let (id, field) = slots.next().ok_or("missing record export slot")?;
                if let Some(v) = vs.get(id) {
                    record.insert(
                        name.clone(),
                        project_with(plan, field.ty, v, shape, budget, resolve)?,
                    );
                }
            }
            if slots.next().is_some() {
                return Err("unexpected record export slot".into());
            }
            Json::Object(record)
        }
        Value::Reason(reason) => {
            return Err(format!(
                "a value is unavailable ({})",
                format!("{reason:?}").to_lowercase()
            ));
        }
        _ => return Err(format!("unsupported export {shape:?}")),
    })
}

fn show(v: &Json) -> String {
    match v {
        Json::Null => "undefined".into(),
        Json::Number(n) => n.as_f64().map_or_else(|| n.to_string(), |n| n.to_string()),
        v => v.to_string().replace(&null().to_string(), "null"),
    }
}

pub(super) fn compare(want: &Json, got: &Json, subset: bool, path: &str, diff: &mut Vec<String>) {
    match (want, got) {
        (Json::Object(fields), Json::Object(row)) if *want != null() && *got != null() => {
            for (k, v) in fields {
                let key = if path.is_empty() {
                    k.clone()
                } else {
                    format!("{path}.{k}")
                };
                compare(v, row.get(k).unwrap_or(&Json::Null), false, &key, diff);
            }
        }
        (Json::Array(xs), Json::Array(ys)) if subset => {
            let mut remaining: Vec<_> = ys.iter().collect();
            for x in xs {
                if let Some(i) = remaining.iter().position(|y| {
                    let mut d = vec![];
                    compare(x, y, false, "", &mut d);
                    d.is_empty()
                }) {
                    remaining.remove(i);
                } else {
                    diff.push(format!("missing row {x}"));
                }
            }
        }
        (Json::Array(xs), Json::Array(ys)) => {
            for i in 0..xs.len().max(ys.len()) {
                let name = format!("{path}[{i}]");
                match (xs.get(i), ys.get(i)) {
                    (Some(x), Some(y)) => compare(x, y, false, &name, diff),
                    _ => diff.push(format!(
                        "{name}: stated {}, read {}",
                        xs.get(i).map(show).unwrap_or("absent".into()),
                        ys.get(i).map(show).unwrap_or("absent".into())
                    )),
                }
            }
        }
        _ if want != got => diff.push(format!(
            "{}: stated {}, read {}",
            if path.is_empty() { "value" } else { path },
            show(want),
            show(got)
        )),
        _ => {}
    }
}

// An optional record member is sparse on the wire. Expressions such as
// `range?.from` produce an option instead. Preserve the label of its presence
// even when the payload is absent.
pub(super) fn normalize_fields(
    plan: &ExecutablePlan,
    ty: TypeId,
    datum: &mut Datum,
    labels: &mut LabelDictionary,
) -> std::result::Result<(), commonfabric_core_exec::Refusal> {
    use commonfabric_core_exec::Refusal;
    use std::rc::Rc;
    match (&plan.types[ty.0 as usize], Rc::make_mut(&mut datum.value)) {
        (TypeDef::Row { fields }, Value::Record(values)) => {
            for (&id, v) in values {
                let field = fields.get(&FieldId(id)).ok_or(Refusal::InvalidInput)?;
                normalize_fields(plan, field.ty, v, labels)?;
            }
        }
        (TypeDef::Record { fields }, Value::Record(values)) => {
            for (&id, field) in fields {
                let Some(v) = values.get_mut(&id) else {
                    continue;
                };
                if field.optional {
                    match &*v.value {
                        Value::Some(inner) => {
                            let by = labels.observed(&v.label).map_err(|_| Refusal::Refused)?;
                            let label = labels
                                .passed_on(
                                    &[&inner.label],
                                    commonfabric_core_kernel::LedBy::Data(&by),
                                )
                                .map_err(|_| Refusal::Refused)?;
                            *v = inner.clone();
                            v.label = label;
                        }
                        Value::Undefined => {
                            datum.label = labels
                                .join_ids(&datum.label, &v.label)
                                .map_err(|_| Refusal::Refused)?;
                            values.remove(&id);
                            continue;
                        }
                        _ => {}
                    }
                }
                normalize_fields(plan, field.ty, v, labels)?;
            }
        }
        (TypeDef::Optional { value }, Value::Some(inner)) => {
            normalize_fields(plan, *value, inner, labels)?
        }
        // Reading a present sparse member produces the bare payload.
        // A standalone optional export has an explicit presence wrapper.
        (TypeDef::Optional { value }, v) if !matches!(v, Value::Undefined) => {
            let mut inner = Datum::new(std::mem::replace(v, Value::Undefined), datum.label.clone());
            normalize_fields(plan, *value, &mut inner, labels)?;
            *v = Value::Some(inner);
        }
        (TypeDef::Array { element }, Value::Array(items)) => {
            for item in items {
                normalize_fields(plan, *element, item, labels)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Ada wrote the text. Ben's private choice determines whether it appears.
#[test]
fn a_present_field_keeps_its_author_and_an_absent_field_still_limits_the_record() {
    use commonfabric_core_kernel::Atom;

    let mut plan = crate::PlanBuilder::new(LineageId([1; 32]));
    let field = FieldType {
        ty: plan.ty(TypeDef::String),
        optional: true,
        requires_integrity: None,
    };
    let ty = plan.ty(TypeDef::Record {
        fields: [(0, field)].into(),
    });
    let plan = plan.finish();
    let mut labels = LabelDictionary::new();
    let ada = client::supplied_label("ada".into());
    let mut ben = client::supplied_label("ben".into());
    ben.confidentiality = vec![vec![Atom::User("ben".into())]];
    let text = Datum::new(
        Value::Text("note".into()),
        labels.intern(ada.clone()).unwrap(),
    );
    let choice = labels.intern(ben.clone()).unwrap();
    for value in [Value::Some(text), Value::Undefined] {
        let present = matches!(value, Value::Some(_));
        let member = Datum::new(value, choice.clone());
        let mut record = Datum::new(Value::Record([(0, member)].into()), labels.public());
        normalize_fields(&plan, ty, &mut record, &mut labels).unwrap();
        let Value::Record(fields) = &*record.value else {
            panic!("Expected a record");
        };
        if present {
            let note = &fields[&0];
            assert_eq!(*note.value, Value::Text("note".into()));
            let label = labels.resolve(&note.label).unwrap();
            assert_eq!(label.integrity(), ada.integrity);
            assert_eq!(label.confidentiality(), ben.confidentiality);
        } else {
            assert!(fields.is_empty());
            let label = labels.resolve(&record.label).unwrap();
            assert_eq!(label.confidentiality(), ben.confidentiality);
        }
    }
}
