//! Verified row-local expansion and the materialized host projection contract.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use crate::{
    Actor, CompiledPlan, Context, FieldType, Read, Result, Role, Row, Snapshot, Table, Tables,
    expression::{Expr, eval, lower},
    invalid, table,
};

const MAX_EMISSIONS: usize = 8;
const MAX_WINDOW: u64 = 256;

pub(super) struct FlatMap {
    pub(super) table: String,
    callback: Expr,
    limit: usize,
    kept: bool,
}

pub struct KeptFlatMap<'a> {
    pub output: &'a str,
    pub relation: &'a str,
    pub issuer_scoped: bool,
    pub limit: usize,
}

fn scalar(expr: &Expr, row: &Table) -> Option<&'static str> {
    match expr {
        Expr::Literal(Value::Bool(_)) => Some("boolean"),
        Expr::Literal(Value::String(text)) if text.len() <= 4096 => Some("string"),
        Expr::Literal(value) if crate::safe_integer(value).is_some() => Some("integer"),
        Expr::Item(field) if field == "$key" => Some("string"),
        Expr::Item(field) => match row.fields.get(field)? {
            FieldType::String => Some("string"),
            FieldType::Integer => Some("integer"),
            FieldType::Boolean => Some("boolean"),
            FieldType::Json => None,
        },
        Expr::Text(inner, crate::expression::TextOperation::Trim)
            if scalar(inner, row) == Some("string") =>
        {
            Some("string")
        }
        Expr::Not(inner) if scalar(inner, row) == Some("boolean") => Some("boolean"),
        Expr::Eq(left, right) if scalar(left, row)? == scalar(right, row)? => Some("boolean"),
        Expr::If { test, yes, no } if scalar(test, row) == Some("boolean") => {
            let kind = scalar(yes, row)?;
            (Some(kind) == scalar(no, row)).then_some(kind)
        }
        _ => None,
    }
}

fn emission_key(expr: &Expr) -> Option<&str> {
    let Expr::Key(parts) = expr else { return None };
    let [Expr::Item(field), Expr::Literal(Value::String(key))] = parts.as_slice() else {
        return None;
    };
    (field == "$key" && !key.is_empty() && key.len() <= 128).then_some(key)
}

fn verified_callback(expr: &Expr, row: &Table) -> bool {
    match expr {
        Expr::If { test, yes, no } => {
            scalar(test, row) == Some("boolean")
                && verified_callback(yes, row)
                && verified_callback(no, row)
        }
        Expr::Array(items) if items.len() <= MAX_EMISSIONS => {
            let mut keys = BTreeSet::new();
            items.iter().all(|item| {
                let Expr::Object(fields) = item else {
                    return false;
                };
                fields.len() <= 16
                    && fields
                        .iter()
                        .find(|(name, _)| name == "$key")
                        .and_then(|(_, key)| emission_key(key))
                        .is_some_and(|key| keys.insert(key))
                    && fields.iter().all(|(name, value)| {
                        name == "$key" || !name.starts_with('$') && scalar(value, row).is_some()
                    })
            })
        }
        _ => false,
    }
}

// Existing hand-written plans keep their historical trim. Authored
// flatMap calls share the checked ECMAScript white-space set.
fn use_callback_trim(expr: Expr) -> Expr {
    let visit = |child| Box::new(use_callback_trim(child));
    match expr {
        Expr::Text(value, crate::expression::TextOperation::Trim) => {
            Expr::CallbackTrim(visit(*value))
        }
        Expr::Not(value) => Expr::Not(visit(*value)),
        Expr::Eq(left, right) => Expr::Eq(visit(*left), visit(*right)),
        Expr::If { test, yes, no } => Expr::If {
            test: visit(*test),
            yes: visit(*yes),
            no: visit(*no),
        },
        Expr::Array(items) => Expr::Array(items.into_iter().map(use_callback_trim).collect()),
        Expr::Object(fields) => Expr::Object(
            fields
                .into_iter()
                .map(|(name, value)| (name, use_callback_trim(value)))
                .collect(),
        ),
        unchanged => unchanged,
    }
}

impl FlatMap {
    pub(super) fn compile(tables: &Tables, object: &Row) -> Result<Self> {
        crate::expression::verify_keys(object, &["$", "table", "callback", "limit", "kept"])?;
        let reject =
            || invalid("FlatMap needs a bounded, row-local callback with distinct stable subkeys");
        let source = object
            .get("table")
            .and_then(Value::as_str)
            .ok_or_else(reject)?;
        let row = table(tables, source)?;
        if matches!(row.read, Read::SelfOnly) {
            return Err(reject());
        }
        let limit = object
            .get("limit")
            .and_then(Value::as_u64)
            .filter(|limit| (1..=MAX_WINDOW).contains(limit))
            .ok_or_else(reject)? as usize;
        let kept = match object.get("kept") {
            None => false,
            Some(Value::Bool(true)) => true,
            Some(_) => return Err(reject()),
        };
        let callback = lower(tables, object.get("callback").ok_or_else(reject)?, true)?;
        if !verified_callback(&callback, row) {
            return Err(reject());
        }
        Ok(Self {
            table: source.into(),
            callback: use_callback_trim(callback),
            limit,
            kept,
        })
    }

    fn expand(&self, context: &Context, key: &str, source: &Row) -> Result<Vec<Value>> {
        let mut row = source.clone();
        row.insert("$key".into(), json!(key));
        let item = Value::Object(row);
        let locals = Context {
            item: Some(&item),
            ..*context
        };
        match eval(&locals, &self.callback)? {
            Value::Array(items) => Ok(items),
            _ => Err(invalid("Verified flatMap returned a non-array")),
        }
    }

    pub(super) fn evaluate(&self, context: &Context) -> Result<Value> {
        let source = table(&context.plan.tables, &self.table)?;
        let mut expanded = Vec::new();
        for (key, row) in context.snapshot.get(&self.table).into_iter().flatten() {
            if source.allows_read(context.actor, key, row) {
                expanded.extend(self.expand(context, key, row)?);
                if expanded.len() >= self.limit {
                    expanded.truncate(self.limit);
                    break;
                }
            }
        }
        Ok(Value::Array(expanded))
    }
}

impl CompiledPlan {
    /// A single exported row-local expansion with a verified kept view.
    pub fn kept_flat_map(&self) -> Option<KeptFlatMap<'_>> {
        let Expr::Object(outputs) = &self.view else {
            return None;
        };
        let [(output, Expr::FlatMap(flat))] = outputs.as_slice() else {
            return None;
        };
        if !flat.kept {
            return None;
        }
        Some(KeptFlatMap {
            output,
            relation: &flat.table,
            issuer_scoped: matches!(self.tables[&flat.table].read, Read::Issuer),
            limit: flat.limit,
        })
    }

    /// Evaluates the verified callback on one existing source row.
    pub fn kept_flat_map_row(
        &self,
        key: &str,
        source: &Row,
    ) -> std::result::Result<Vec<Value>, String> {
        let invalid = || "Expected a verified kept flatMap source".to_owned();
        let Expr::Object(outputs) = &self.view else {
            return Err(invalid());
        };
        let [(_, Expr::FlatMap(flat))] = outputs.as_slice() else {
            return Err(invalid());
        };
        if !flat.kept || !self.tables[&flat.table].validate_row(key, source) {
            return Err(invalid());
        }
        let actor = Actor {
            id: String::new(),
            role: Role::Reader,
        };
        let context = Context {
            plan: self,
            actor: &actor,
            snapshot: &Snapshot::new(),
            args: &Row::new(),
            id: None,
            time: None,
            item: None,
            callback: None,
            base: None,
            fold_fuel: None,
            locals: &[],
        };
        flat.expand(&context, key, source)
            .map_err(|error| error.message)
    }
}
