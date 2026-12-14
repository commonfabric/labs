//! Evaluation of closed step expressions and structural comparisons.

use super::*;

pub(super) fn evaluate(
    e: &Expr,
    read: &mut impl FnMut(&Export, Option<Json>) -> Result<Json>,
    slots: &mut Vec<Json>,
) -> Result<Json> {
    use Expr::*;
    let mut eval = |e| evaluate(e, read, slots);
    let number = |x: &Json| x.as_f64().ok_or("expected a number");
    let boolean = |x: &Json| x.as_bool().ok_or("expected a boolean");
    Ok(match e {
        Undefined => Json::Null,
        Bool(b) => json!(b),
        Number(n) => json!(f64::from_bits(n.bits())),
        String(s) => json!(s),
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
                let x = evaluate(body, read, slots)?;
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
    let child = |ty, v| datum(plan, ty, v, label);
    let values = || {
        v.as_object()
            .map(|o| o.values().collect::<Vec<_>>())
            .unwrap_or_else(|| if v.is_null() { vec![] } else { vec![v] })
    };
    let fail = || format!("invalid value {v} for {ty:?}");
    let value = match &plan.types[ty.0 as usize] {
        TypeDef::Unit => Value::Undefined,
        TypeDef::Optional { .. } if v.is_null() => Value::Undefined,
        TypeDef::Optional { value } => Value::Some(input_datum(plan, *value, v, label, shape)?),
        TypeDef::Bool => Value::Bool(v.as_bool().ok_or_else(fail)?),
        TypeDef::String => Value::Text(v.as_str().ok_or_else(fail)?.into()),
        TypeDef::Principal => Value::Principal(v.as_str().ok_or_else(fail)?.into()),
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
        TypeDef::Row { fields } => Value::Record(
            fields
                .iter()
                .zip(values())
                .map(|((&id, f), v)| Ok((id.0, child(f.ty, v)?)))
                .collect::<Result<_>>()?,
        ),
        TypeDef::Record { fields } => {
            // Slot numbers follow the complete schema, even when a preceding
            // optional field is absent from the supplied record.
            if let Some(Shape::Record(names)) = shape {
                let mut record = PlanTable::new();
                for ((name, shape), (&id, f)) in names.iter().zip(fields) {
                    if let Some(value) = v.get(name).filter(|v| !f.optional || !v.is_null()) {
                        record.insert(id, input_datum(plan, f.ty, value, label, Some(shape))?);
                    }
                }
                Value::Record(record)
            } else {
                Value::Record(
                    fields
                        .iter()
                        .zip(values())
                        .map(|((&id, f), v)| Ok((id, child(f.ty, v)?)))
                        .collect::<Result<_>>()?,
                )
            }
        }
        _ => return Err(fail()),
    };
    Ok(Datum::new(value, label.clone()))
}

pub(super) fn project(v: &Datum, shape: &Shape) -> Result<Json> {
    if let Shape::Optional(t) = shape {
        return project(v, t);
    }
    Ok(match &*v.value {
        Value::Undefined => Json::Null,
        Value::Some(v) => project(v, shape)?,
        Value::Text(t) | Value::Principal(t) => json!(text(t)),
        Value::Bool(b) => json!(b),
        Value::Number(n) => json!(f64::from_bits(n.bits())),
        Value::Int(n) => json!(n),
        Value::Array(xs) => {
            let Shape::Array(t) = shape else {
                return Err("expected an array export".into());
            };
            Json::Array(xs.iter().map(|v| project(v, t)).collect::<Result<_>>()?)
        }
        Value::Record(vs) => {
            let Shape::Record(fs) = shape else {
                return Err("expected a record export".into());
            };
            Json::Object(
                fs.iter()
                    .zip(vs.values())
                    .map(|((k, t), v)| Ok((k.clone(), project(v, t)?)))
                    .collect::<Result<_>>()?,
            )
        }
        _ => return Err(format!("unsupported export {shape:?}")),
    })
}

fn show(v: &Json) -> String {
    if let Some(n) = v.as_f64() {
        n.to_string()
    } else {
        v.to_string()
    }
}

pub(super) fn compare(want: &Json, got: &Json, subset: bool, path: &str, diff: &mut Vec<String>) {
    match (want, got) {
        (Json::Object(fields), Json::Object(row)) => {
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
