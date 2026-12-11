//! Lowers plan expressions to typed operations and evaluates those operations.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::BTreeMap;

use commonfabric_core_ir::function::Arithmetic;
use commonfabric_core_oplib::text::{
    TrimEnds, Utf8Match, utf8_code_at, utf8_length, utf8_match, utf8_range, utf8_trim,
};
use serde_json::{Value, json};

use super::{
    Context, FieldType, LocalValue, Result, Row, Tables, boolean, failure, invalid, numbers,
    safe_integer, table,
};

pub(super) enum Expr {
    Literal(Value),
    Numeric(Box<numbers::Numeric>),
    Array(Vec<Self>),
    Object(Vec<(String, Self)>),
    Actor,
    EventId,
    Time,
    UtcDay,
    Arg(String),
    Input {
        access: crate::event_inputs::Access,
        presence: bool,
    },
    Local(usize),
    Get {
        table: String,
        key: Box<Self>,
        field: Option<String>,
    },
    FindKey {
        table: String,
        field: String,
        value: Box<Self>,
    },
    Rows {
        table: String,
        query: Query,
    },
    Nearest(Box<crate::Nearest>),
    Join(Box<crate::join::Join>),
    Grouped(Box<crate::grouped::Grouped>),
    #[cfg(feature = "flat-map")]
    FlatMap(Box<crate::flat_map::FlatMap>),
    Count(Box<Self>),
    ArrayIncludes {
        source: ArrayInput,
        needle: Box<Self>,
        position: Option<Box<Self>>,
    },
    ArrayCallback {
        source: ArrayInput,
        predicate: Box<Self>,
        slot: u8,
        method: ArrayMethod,
    },
    ArrayRead {
        source: ArrayInput,
        index: Option<(Box<Self>, Box<Self>)>,
    },
    Quantify {
        table: String,
        field: String,
        value: Box<Self>,
        all: bool,
        unequal: bool,
    },
    Aggregate {
        source: Box<Self>,
        field: String,
        kind: Aggregate,
    },
    Map {
        source: Box<Self>,
        value: Box<Self>,
    },
    Item(String),
    Sort {
        source: Box<Self>,
        columns: Vec<SortColumn>,
    },
    Key(Vec<Self>),
    TextJoin(Vec<Self>),
    ArrayJoin(ArrayInput, Option<Box<Self>>),
    Text(Box<Self>, TextOperation),
    Not(Box<Self>),
    If {
        test: Box<Self>,
        yes: Box<Self>,
        no: Box<Self>,
    },
    Eq(Box<Self>, Box<Self>),
    Less(Box<Self>, Box<Self>),
    Arithmetic(Arithmetic, Box<Self>, Box<Self>),
}

impl Expr {
    pub(super) fn only_request_scalars(&self) -> bool {
        match self {
            Self::Literal(value) => {
                value.is_null() || value.is_boolean() || value.is_i64() || value.is_string()
            }
            Self::Arg(_) => true,
            Self::Text(value, TextOperation::Trim(TrimEnds::Both)) | Self::Not(value) => {
                value.only_request_scalars()
            }
            Self::Eq(left, right) | Self::Less(left, right) | Self::Arithmetic(_, left, right) => {
                left.only_request_scalars() && right.only_request_scalars()
            }
            _ => false,
        }
    }

    pub(super) fn iteration_scalar(&self, relation: &super::Table, first_slot: usize) -> bool {
        let valid = |expr: &Expr| expr.iteration_scalar(relation, first_slot);
        match self {
            Self::Literal(value) => scalar(value),
            Self::Arg(_) => true,
            Self::Item(field) => relation.has_field(field),
            Self::Local(slot) => *slot >= first_slot,
            Self::Not(value) => valid(value),
            Self::Eq(left, right) | Self::Less(left, right) | Self::Arithmetic(_, left, right) => {
                valid(left) && valid(right)
            }
            Self::If { test, yes, no } => valid(test) && valid(yes) && valid(no),
            _ => false,
        }
    }

    pub(super) fn bounded_input_scalar(&self, relation: Option<&str>) -> bool {
        let valid = |expr: &Expr| expr.bounded_input_scalar(relation);
        match self {
            Self::Literal(value) => scalar(value),
            Self::Arg(_) | Self::Input { .. } | Self::Local(_) => true,
            Self::ArrayCallback { method, .. } => !method.returns_array(),
            Self::Get { table, key, .. } if Some(table.as_str()) == relation => matches!(
                key.as_ref(), Self::Input { access, presence: false } if access.reads_item()
            ),
            Self::Numeric(number) if relation.is_none() => number.args.iter().all(valid),
            Self::Text(value, TextOperation::Trim(_)) if relation.is_none() => valid(value),
            Self::Not(value) => valid(value),
            Self::Eq(left, right) | Self::Less(left, right) | Self::Arithmetic(_, left, right) => {
                valid(left) && valid(right)
            }
            Self::If { test, yes, no } => valid(test) && valid(yes) && valid(no),
            _ => false,
        }
    }

    pub(super) fn is_explicit_effect_text(&self) -> bool {
        match self {
            Self::Literal(value) => value.is_string(),
            Self::Arg(_) => true,
            Self::Text(value, TextOperation::Trim(TrimEnds::Both)) => {
                value.is_explicit_effect_text()
            }
            _ => false,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum ArrayMethod {
    Some,
    Every,
    Map,
    Filter,
}

impl ArrayMethod {
    pub(super) fn returns_array(self) -> bool {
        matches!(self, Self::Map | Self::Filter)
    }
}

pub(super) enum ArrayInput {
    Event(crate::event_inputs::Access),
    Local(usize),
    Computed(Box<Expr>),
}

impl ArrayInput {
    fn source<'a, 'v>(
        value: &'v Value,
        locals: usize,
        inputs: InputScope<'a>,
        lower: impl FnOnce(&'v Value) -> Result<Expr>,
    ) -> Result<(Self, &'a crate::event_inputs::Shape)> {
        let object = record(value)?;
        if matches!(
            object.get("$").and_then(Value::as_str),
            Some("stringSplit" | "arrayMap" | "arrayFilter")
        ) {
            return Ok((Self::Computed(Box::new(lower(value)?)), &ARRAY_SCALAR));
        }
        verify_keys(object, &["$", "arg", "callback", "path", "slot"])?;
        let expected = if object.contains_key("slot") {
            "local"
        } else {
            "input"
        };
        if object.get("$").and_then(Value::as_str) != Some(expected) {
            return Err(invalid("Use a declared array source"));
        }
        Self::compile(object, locals, inputs)
    }

    fn compile<'a>(
        object: &Row,
        locals: usize,
        inputs: InputScope<'a>,
    ) -> Result<(Self, &'a crate::event_inputs::Shape)> {
        use crate::event_inputs::{Access, Shape};
        if object.contains_key("slot") {
            if ["arg", "path", "callback"]
                .iter()
                .any(|key| object.contains_key(*key))
            {
                return Err(invalid("Choose one array source"));
            }
            // Retained arrays are verified to contain scalars before the slot is published.
            return Ok((Self::Local(local_slot(object, locals)?), &ARRAY_SCALAR));
        }
        let access = Access::path(object)?;
        let Some((Shape::Array(element), true)) = access.shape(inputs) else {
            return Err(invalid("Use a required event array"));
        };
        Ok((Self::Event(access), element))
    }

    fn read<'a>(&self, context: &Context<'a>) -> Result<Cow<'a, [Value]>> {
        let value = match self {
            Self::Event(access) => access.read(context.args, context.item, context.callback),
            Self::Local(slot) => context.locals[*slot].as_json(),
            Self::Computed(value) => {
                let Value::Array(items) = eval(context, value)? else {
                    return Err(invalid("Expected computed array"));
                };
                return Ok(Cow::Owned(items));
            }
        };
        value
            .and_then(Value::as_array)
            .map(|items| Cow::Borrowed(items.as_slice()))
            .ok_or_else(|| failure("invalid_value", "Expected a checked array"))
    }
}

static ARRAY_SCALAR: crate::event_inputs::Shape = crate::event_inputs::Shape::Scalar {
    kind: FieldType::Json,
    nullable: true,
};

fn local_slot(object: &Row, locals: usize) -> Result<usize> {
    field(object, "slot")?
        .as_u64()
        .filter(|&slot| slot < locals as u64)
        .map(|slot| slot as usize)
        .ok_or_else(|| invalid("Handler local is not bound in this scope"))
}

pub(super) enum TextOperation {
    Split(Option<Box<Expr>>, Option<Box<Expr>>),
    Trim(TrimEnds),
    Access {
        method: TextAccess,
        position: Box<Expr>,
        fallback: Option<Box<Expr>>,
    },
    Length,
    Range {
        slice: bool,
        start: Box<Expr>,
        end: Option<Box<Expr>>,
    },
    Match {
        operation: Utf8Match,
        needle: Box<Expr>,
        position: Option<Box<Expr>>,
    },
}

pub(super) enum TextAccess {
    Character,
    Unit,
    UnitMissing,
    Point,
}

pub(super) enum Aggregate {
    GroupCount,
    Max,
    Sum,
    NumberSum,
    Rollup(Box<Rollup>),
}

pub(super) struct Rollup {
    totals: Vec<String>,
    sort: Vec<SortColumn>,
    tie: String,
    input_limit: usize,
    limit: usize,
}

pub(super) struct Query {
    pub(super) filters: Vec<(String, Expr)>,
    pub(super) require_key: Option<(String, String)>,
    columns: Vec<SortColumn>,
    project: Option<Vec<String>>,
    limit: usize,
}

pub(super) struct SortColumn {
    field: String,
    descending: bool,
}

fn operator(object: &Row) -> Result<Option<&str>> {
    object
        .get("$")
        .map(|value| {
            value
                .as_str()
                .ok_or_else(|| invalid("Expression operator must be a string"))
        })
        .transpose()
}

pub(super) fn field<'a>(object: &'a Row, name: &str) -> Result<&'a Value> {
    object
        .get(name)
        .ok_or_else(|| invalid(format!("Missing expression field `{name}`")))
}

pub(super) fn string<'a>(object: &'a Row, name: &str) -> Result<&'a str> {
    field(object, name)?
        .as_str()
        .ok_or_else(|| invalid(format!("Expression field `{name}` must be a string")))
}

pub(super) fn array<'a>(object: &'a Row, name: &str) -> Result<&'a [Value]> {
    field(object, name)?
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| invalid(format!("Expression field `{name}` must be an array")))
}

pub(super) fn record(value: &Value) -> Result<&Row> {
    value
        .as_object()
        .ok_or_else(|| invalid("Expected a plan object"))
}

pub(super) fn verify_keys(object: &Row, keys: &[&str]) -> Result<()> {
    if let Some(name) = object.keys().find(|key| !keys.contains(&key.as_str())) {
        return Err(invalid(format!("Unknown expression field `{name}`")));
    }
    Ok(())
}

pub(super) fn scalar(value: &Value) -> bool {
    value.is_null() || value.is_boolean() || value.is_string() || safe_integer(value).is_some()
}

#[derive(Clone, Copy, Default)]
pub(super) struct InputScope<'a> {
    pub fields: Option<&'a crate::event_inputs::EventFields>,
    pub item: Option<&'a crate::event_inputs::Shape>,
    pub callback: Option<&'a crate::event_inputs::Callback<'a, crate::event_inputs::Shape>>,
    pub variant: Option<&'a crate::event_inputs::Variant<'a>>,
}

impl<'a> InputScope<'a> {
    pub fn positive_guard(self, test: &'a Expr) -> Option<crate::event_inputs::Variant<'a>> {
        let Expr::Eq(left, right) = test else {
            return None;
        };
        for (selector, label) in [(left, right), (right, left)] {
            if let (
                Expr::Input {
                    access,
                    presence: false,
                },
                Expr::Literal(Value::String(label)),
            ) = (&**selector, &**label)
            {
                return Some(crate::event_inputs::Variant {
                    selector: access,
                    label,
                    outer: self.variant,
                });
            }
        }
        None
    }
}

pub(super) fn compile(
    tables: &Tables,
    expression: &Value,
    locals: usize,
    item: bool,
    inputs: InputScope<'_>,
) -> Result<Expr> {
    lower_scoped(tables, expression, item, locals, inputs)
}

pub(super) fn compile_view(tables: &Tables, expression: Value) -> Result<Expr> {
    if let Some(fields) = expression.as_object()
        && fields.len() == 1
        && let Some((name, Value::Object(source))) = fields.iter().next()
        && name != "$"
        && operator(source)? == Some("nearest")
    {
        return Ok(Expr::Object(vec![(
            name.clone(),
            Expr::Nearest(Box::new(crate::Nearest::compile(tables, source)?)),
        )]));
    }
    #[cfg(feature = "flat-map")]
    if let Some(fields) = expression.as_object()
        && fields.len() == 1
        && let Some((name, Value::Object(source))) = fields.iter().next()
        && name != "$"
        && operator(source)? == Some("flatMapRows")
    {
        return Ok(Expr::Object(vec![(
            name.clone(),
            Expr::FlatMap(Box::new(crate::flat_map::FlatMap::compile(tables, source)?)),
        )]));
    }
    if let Some(fields) = expression.as_object()
        && fields
            .values()
            .any(|value| matches!(value["$"].as_str(), Some("joinRows" | "summarizeRows")))
    {
        let mut output = Vec::new();
        for (name, value) in fields {
            let field = match value["$"].as_str() {
                Some("joinRows") => {
                    Expr::Join(Box::new(crate::join::Join::compile(tables, value)?))
                }
                Some("summarizeRows") => {
                    Expr::Grouped(Box::new(crate::grouped::Grouped::compile(tables, value)?))
                }
                _ => lower(tables, value, false)?,
            };
            output.push((name.clone(), field));
        }
        return Ok(Expr::Object(output));
    }
    compile(tables, &expression, 0, false, InputScope::default())
}

pub(super) fn lower(tables: &Tables, expression: &Value, item_scope: bool) -> Result<Expr> {
    lower_scoped(tables, expression, item_scope, 0, InputScope::default())
}

fn lower_scoped(
    tables: &Tables,
    expression: &Value,
    item_scope: bool,
    locals: usize,
    inputs: InputScope<'_>,
) -> Result<Expr> {
    let lower = |expression| lower_scoped(tables, expression, item_scope, locals, inputs);
    let object = match expression {
        Value::Object(object) => object,
        Value::Array(items) => {
            let mut compiled = Vec::new();
            for item in items {
                compiled.push(lower(item)?);
            }
            return Ok(Expr::Array(compiled));
        }
        _ => return Ok(Expr::Literal(expression.clone())),
    };
    let Some(operator) = operator(object)? else {
        let mut fields = Vec::new();
        for (name, value) in object {
            fields.push((name.clone(), lower(value)?));
        }
        return Ok(Expr::Object(fields));
    };

    let member = |name| Ok(Box::new(lower(field(object, name)?)?));
    Ok(match operator {
        "time" => {
            verify_keys(object, &["$"])?;
            Expr::Time
        }
        "utcDay" => {
            verify_keys(object, &["$"])?;
            Expr::UtcDay
        }
        "actor" | "eventId" => {
            verify_keys(object, &["$"])?;
            if operator == "actor" {
                Expr::Actor
            } else {
                Expr::EventId
            }
        }
        "numberBits" | "numberMath" => {
            return numbers::Numeric::compile(object, operator == "numberBits", lower);
        }
        "local" => {
            verify_keys(object, &["$", "slot"])?;
            Expr::Local(local_slot(object, locals)?)
        }
        "input" | "inputPresent" => Expr::Input {
            access: crate::event_inputs::Access::compile(object, inputs)?,
            presence: operator == "inputPresent",
        },
        "arg" => {
            verify_keys(object, &["$", "name"])?;
            let name = string(object, "name")?;
            if inputs
                .fields
                .is_some_and(|fields| !fields.contains_key(name))
            {
                return Err(invalid("Unknown structured event argument"));
            }
            Expr::Arg(name.to_owned())
        }
        "get" | "exists" => {
            let name = string(object, "table")?;
            let schema = table(tables, name)?;
            let selected = if operator == "get" {
                verify_keys(object, &["$", "table", "key", "field"])?;
                let field = string(object, "field")?;
                if !schema.has_field(field) {
                    return Err(invalid("Unknown field in get expression"));
                }
                Some(field.to_owned())
            } else {
                verify_keys(object, &["$", "table", "key"])?;
                None
            };
            Expr::Get {
                table: name.to_owned(),
                key: member("key")?,
                field: selected,
            }
        }
        "findKey" => {
            verify_keys(object, &["$", "table", "field", "value"])?;
            let name = string(object, "table")?;
            let field = string(object, "field")?;
            if !matches!(
                table(tables, name)?.fields.get(field),
                Some(FieldType::String | FieldType::Integer)
            ) {
                return Err(invalid(
                    "A natural lookup requires a String or Integer field",
                ));
            }
            Expr::FindKey {
                table: name.to_owned(),
                field: field.to_owned(),
                value: member("value")?,
            }
        }
        "rows" => {
            verify_keys(
                object,
                &[
                    "$",
                    "table",
                    "where",
                    "requireKey",
                    "project",
                    "sort",
                    "limit",
                ],
            )?;
            let name = string(object, "table")?;
            let table = table(tables, name)?;
            let require_key = object
                .get("requireKey")
                .map(|value| {
                    let target = record(value)?;
                    verify_keys(target, &["table", "field"])?;
                    let peer = string(target, "table")?;
                    let field = string(target, "field")?;
                    if !tables.contains_key(peer)
                        || !matches!(table.fields.get(field), Some(FieldType::String))
                    {
                        return Err(invalid(
                            "A row-key filter requires a declared relation and a string column",
                        ));
                    }
                    Ok((peer.to_owned(), field.to_owned()))
                })
                .transpose()?;
            let mut filters = Vec::new();
            if let Some(predicate) = object.get("where") {
                for (name, value) in record(predicate)? {
                    if !table.has_field(name) {
                        return Err(invalid("Unknown field in row filter"));
                    }
                    filters.push((name.clone(), lower(value)?));
                }
            }
            let project = if object.contains_key("project") {
                let mut project = Vec::new();
                for value in array(object, "project")? {
                    let name = value
                        .as_str()
                        .filter(|name| table.has_field(name))
                        .ok_or_else(|| invalid("Unknown field in row projection"))?;
                    project.push(name.to_owned());
                }
                Some(project)
            } else {
                None
            };
            let columns = if object.contains_key("sort") {
                sort_columns(object)?
            } else {
                Vec::new()
            };
            for column in &columns {
                if !table.has_field(&column.field)
                    || matches!(table.fields.get(&column.field), Some(FieldType::Json))
                {
                    return Err(invalid("Sort requires a declared scalar field or row key"));
                }
            }
            let limit = object
                .get("limit")
                .map(|value| {
                    value
                        .as_u64()
                        .and_then(|count| u32::try_from(count).ok())
                        .ok_or_else(|| invalid("Row limit must be an unsigned 32-bit integer"))
                })
                .transpose()?
                .map_or(usize::MAX, |limit| limit as usize);
            Expr::Rows {
                table: name.to_owned(),
                query: Query {
                    filters,
                    require_key,
                    columns,
                    project,
                    limit,
                },
            }
        }
        "item" => {
            verify_keys(object, &["$", "field"])?;
            if !item_scope {
                return Err(invalid("Item expressions require a map binding"));
            }
            Expr::Item(string(object, "field")?.to_owned())
        }
        "map" => {
            verify_keys(object, &["$", "rows", "value"])?;
            Expr::Map {
                source: member("rows")?,
                value: Box::new(lower_scoped(
                    tables,
                    field(object, "value")?,
                    true,
                    locals,
                    InputScope {
                        fields: inputs.fields,
                        item: None,
                        variant: None,
                        ..inputs
                    },
                )?),
            }
        }
        "sort" => {
            verify_keys(object, &["$", "rows", "sort"])?;
            Expr::Sort {
                source: member("rows")?,
                columns: sort_columns(object)?,
            }
        }
        "quantify" => {
            verify_keys(object, &["$", "table", "field", "value", "all", "unequal"])?;
            let name = string(object, "table")?;
            let column = string(object, "field")?;
            let schema = table(tables, name)?;
            let issuer = column == "issuer" && matches!(schema.write, super::Write::Issuer);
            let value = member("value")?;
            let valid = match (value.as_ref(), schema.fields.get(column)) {
                (Expr::Actor, Some(FieldType::String)) if issuer => true,
                (Expr::Literal(value), Some(FieldType::String)) if !issuer => value.is_string(),
                (Expr::Literal(value), Some(FieldType::Integer)) => safe_integer(value).is_some(),
                (Expr::Literal(value), Some(FieldType::Boolean)) => value.is_boolean(),
                _ => false,
            };
            if !valid {
                return Err(invalid(
                    "Quantifier requires a declared field and compatible scalar operand",
                ));
            }
            let flag = |name| {
                object
                    .get(name)
                    .and_then(Value::as_bool)
                    .ok_or_else(|| invalid("Quantifier flags must be booleans"))
            };
            Expr::Quantify {
                table: name.into(),
                field: column.into(),
                value,
                all: flag("all")?,
                unequal: flag("unequal")?,
            }
        }
        "count" => {
            verify_keys(object, &["$", "rows"])?;
            Expr::Count(member("rows")?)
        }
        "rollup" => {
            verify_keys(
                object,
                &[
                    "$",
                    "rows",
                    "key",
                    "totals",
                    "sort",
                    "tie",
                    "inputLimit",
                    "limit",
                ],
            )?;
            let mut source = member("rows")?;
            let Expr::Rows { table: name, query } = source.as_mut() else {
                return Err(invalid("Rollup requires visible rows"));
            };
            let schema = table(tables, name)?;
            let key = string(object, "key")?;
            let tie = string(object, "tie")?;
            let included = |field: &str| {
                query
                    .project
                    .as_ref()
                    .is_none_or(|project| project.iter().any(|name| name == field))
            };
            let integer_field = |field: &str| {
                matches!(schema.fields.get(field), Some(FieldType::Integer)) && included(field)
            };
            if !matches!(schema.fields.get(key), Some(FieldType::String))
                || !included(key)
                || !integer_field(tie)
                || !query.columns.is_empty()
            {
                return Err(invalid(
                    "Rollup requires a projected string key and integer tie field",
                ));
            }
            let mut totals = Vec::new();
            for value in array(object, "totals")? {
                let column = value
                    .as_str()
                    .filter(|field| *field != "count" && integer_field(field))
                    .ok_or_else(|| invalid("Invalid rollup total"))?;
                totals.push(column.to_owned());
            }
            let sort = sort_columns(object)?;
            if totals.is_empty()
                || totals.len() > 8
                || totals
                    .iter()
                    .enumerate()
                    .any(|(index, field)| totals[..index].contains(field))
                || sort.is_empty()
                || sort.len() > 9
                || sort
                    .iter()
                    .any(|column| column.field != "count" && !totals.contains(&column.field))
            {
                return Err(invalid("Invalid rollup columns"));
            }
            let bound = |field| {
                object
                    .get(field)
                    .and_then(Value::as_u64)
                    .filter(|value| (1..=512).contains(value))
                    .map(|value| value as usize)
                    .ok_or_else(|| invalid("Invalid rollup bound"))
            };
            let input_limit = bound("inputLimit")?;
            let limit = bound("limit")?;
            if limit > input_limit {
                return Err(invalid("Rollup output bound exceeds its input bound"));
            }
            query.limit = query.limit.min(input_limit + 1);
            Expr::Aggregate {
                source,
                field: key.to_owned(),
                kind: Aggregate::Rollup(Box::new(Rollup {
                    totals,
                    sort,
                    tie: tie.to_owned(),
                    input_limit,
                    limit,
                })),
            }
        }
        "groupCount" | "max" | "sum" | "numberSum" => {
            verify_keys(object, &["$", "rows", "field"])?;
            let mut source = member("rows")?;
            let Expr::Rows { table: name, query } = source.as_mut() else {
                return Err(invalid("Aggregate requires a rows expression"));
            };
            let name_field = string(object, "field")?;
            let table = table(tables, name)?;
            let kind = match operator {
                "groupCount"
                    if table.has_field(name_field)
                        && !matches!(table.fields.get(name_field), Some(FieldType::Json)) =>
                {
                    Aggregate::GroupCount
                }
                "max" if matches!(table.fields.get(name_field), Some(FieldType::Integer)) => {
                    Aggregate::Max
                }
                "sum" if matches!(table.fields.get(name_field), Some(FieldType::Integer)) => {
                    Aggregate::Sum
                }
                "numberSum" if matches!(table.fields.get(name_field), Some(FieldType::Integer)) => {
                    query.limit = query
                        .limit
                        .min(commonfabric_core_oplib::collections::MAX_ELEMENTS + 1);
                    Aggregate::NumberSum
                }
                _ => return Err(invalid("Unknown or incompatible aggregate field")),
            };
            if query
                .project
                .as_ref()
                .is_some_and(|fields| !fields.iter().any(|name| name == name_field))
            {
                return Err(invalid("Aggregate field is missing from projection"));
            }
            Expr::Aggregate {
                source,
                field: name_field.to_owned(),
                kind,
            }
        }
        "key" | "textJoin" => {
            verify_keys(object, &["$", "parts"])?;
            let mut parts = Vec::new();
            for part in array(object, "parts")? {
                parts.push(lower(part)?);
            }
            if operator == "key" {
                Expr::Key(parts)
            } else {
                Expr::TextJoin(parts)
            }
        }
        "arrayIncludes" => {
            use crate::event_inputs::Shape;
            verify_keys(
                object,
                &["$", "arg", "callback", "path", "slot", "needle", "position"],
            )?;
            let (source, element) = ArrayInput::compile(object, locals, inputs)?;
            if !matches!(element, Shape::Scalar { .. }) {
                return Err(invalid("Search a required scalar event array"));
            }
            Expr::ArrayIncludes {
                source,
                needle: member("needle")?,
                position: object
                    .get("position")
                    .map(|value| lower(value).map(Box::new))
                    .transpose()?,
            }
        }
        "arraySome" | "arrayEvery" | "arrayMap" | "arrayFilter" => {
            use crate::event_inputs::{Callback, MAX_CALLBACK_DEPTH, Shape};
            verify_keys(object, &["$", "source", "predicate"])?;
            let (source, element) =
                ArrayInput::source(field(object, "source")?, locals, inputs, lower)?;
            let method = match operator {
                "arraySome" => ArrayMethod::Some,
                "arrayEvery" => ArrayMethod::Every,
                "arrayMap" => ArrayMethod::Map,
                _ => ArrayMethod::Filter,
            };
            if matches!(method, ArrayMethod::Filter) && !matches!(element, Shape::Scalar { .. }) {
                return Err(invalid("Filter a required array of scalars"));
            }
            let slot = inputs.callback.map_or(0, |frame| frame.slot + 1);
            if slot >= MAX_CALLBACK_DEPTH {
                return Err(invalid("Event array callback nesting exceeds its bound"));
            }
            let callback = Callback {
                slot,
                value: element,
                outer: inputs.callback,
            };
            let predicate = lower_scoped(
                tables,
                field(object, "predicate")?,
                item_scope,
                locals,
                InputScope {
                    callback: Some(&callback),
                    ..inputs
                },
            )?;
            if !predicate.bounded_input_scalar(None) {
                return Err(invalid(
                    "Use only bounded scalar operations and captures in an event array predicate",
                ));
            }
            Expr::ArrayCallback {
                source,
                predicate: Box::new(predicate),
                slot,
                method,
            }
        }
        "arrayLength" | "arrayIndex" => {
            use crate::event_inputs::Shape;
            verify_keys(object, &["$", "source", "index", "fallback"])?;
            let (source, element) =
                ArrayInput::source(field(object, "source")?, locals, inputs, lower)?;
            let index = if operator == "arrayIndex" && matches!(element, Shape::Scalar { .. }) {
                Some((member("index")?, member("fallback")?))
            } else if operator == "arrayLength"
                && !object.contains_key("index")
                && !object.contains_key("fallback")
            {
                None
            } else {
                return Err(invalid(
                    "Use a scalar array index with an explicit fallback",
                ));
            };
            Expr::ArrayRead { source, index }
        }
        "arrayJoin" | "stringSplit" => {
            if inputs.fields.is_none() {
                return Err(invalid("Text parsing is only available in a handler"));
            }
            let separator = object
                .get("separator")
                .map(lower)
                .transpose()?
                .map(Box::new);
            if operator == "arrayJoin" {
                verify_keys(object, &["$", "source", "separator"])?;
                let (source, element) =
                    ArrayInput::source(field(object, "source")?, locals, inputs, lower)?;
                if !matches!(element, crate::event_inputs::Shape::Scalar { .. }) {
                    return Err(invalid("Join a checked array of strings"));
                }
                Expr::ArrayJoin(source, separator)
            } else {
                verify_keys(object, &["$", "value", "separator", "limit"])?;
                let limit = object.get("limit").map(lower).transpose()?.map(Box::new);
                Expr::Text(member("value")?, TextOperation::Split(separator, limit))
            }
        }
        "stringSlice" | "stringSubstring" => {
            verify_keys(object, &["$", "value", "start", "end"])?;
            Expr::Text(
                member("value")?,
                TextOperation::Range {
                    slice: operator == "stringSlice",
                    start: member("start")?,
                    end: object.get("end").map(lower).transpose()?.map(Box::new),
                },
            )
        }
        "stringMatch" => {
            verify_keys(object, &["$", "method", "value", "needle", "position"])?;
            Expr::Text(
                member("value")?,
                TextOperation::Match {
                    operation: match string(object, "method")? {
                        "includes" => Utf8Match::Includes,
                        "startsWith" => Utf8Match::Prefix,
                        "endsWith" => Utf8Match::Suffix,
                        "indexOf" => Utf8Match::Find,
                        "lastIndexOf" => Utf8Match::Last,
                        _ => return Err(invalid("Unknown string match method")),
                    },
                    needle: member("needle")?,
                    position: object
                        .contains_key("position")
                        .then(|| member("position"))
                        .transpose()?,
                },
            )
        }
        "stringAccess" => {
            verify_keys(object, &["$", "method", "value", "position", "fallback"])?;
            let method = match string(object, "method")? {
                "charAt" if !object.contains_key("fallback") => TextAccess::Character,
                "charCodeAt" if !object.contains_key("fallback") => TextAccess::Unit,
                "isNaNCharCodeAt" if !object.contains_key("fallback") => TextAccess::UnitMissing,
                "codePointAt" if object.contains_key("fallback") => TextAccess::Point,
                _ => {
                    return Err(invalid(
                        "Use a valid string access method and an explicit code point fallback",
                    ));
                }
            };
            Expr::Text(
                member("value")?,
                TextOperation::Access {
                    method,
                    position: member("position")?,
                    fallback: object.get("fallback").map(lower).transpose()?.map(Box::new),
                },
            )
        }
        "trim" | "trimStart" | "trimEnd" | "not" | "stringLength" => {
            verify_keys(object, &["$", "value"])?;
            let value = member("value")?;
            match operator {
                "not" => Expr::Not(value),
                "stringLength" => Expr::Text(value, TextOperation::Length),
                _ => Expr::Text(
                    value,
                    TextOperation::Trim(match operator {
                        "trimStart" => TrimEnds::Start,
                        "trimEnd" => TrimEnds::End,
                        _ => TrimEnds::Both,
                    }),
                ),
            }
        }
        "if" => {
            verify_keys(object, &["$", "test", "then", "else"])?;
            let test = member("test")?;
            let guard = inputs.positive_guard(&test);
            let yes = Box::new(lower_scoped(
                tables,
                field(object, "then")?,
                item_scope,
                locals,
                InputScope {
                    variant: guard.as_ref().or(inputs.variant),
                    ..inputs
                },
            )?);
            Expr::If {
                test,
                yes,
                no: member("else")?,
            }
        }
        "add" | "sub" | "mul" | "rem" | "eq" | "lt" => {
            verify_keys(object, &["$", "left", "right"])?;
            let (left, right) = (member("left")?, member("right")?);
            match operator {
                "eq" => Expr::Eq(left, right),
                "lt" => Expr::Less(left, right),
                "add" => Expr::Arithmetic(Arithmetic::Add, left, right),
                "sub" => Expr::Arithmetic(Arithmetic::Subtract, left, right),
                "mul" => Expr::Arithmetic(Arithmetic::Multiply, left, right),
                _ => Expr::Arithmetic(Arithmetic::Remainder, left, right),
            }
        }
        _ => return Err(invalid(format!("Unknown expression operator `{operator}`"))),
    })
}

fn trusted_time(context: &Context) -> Result<i64> {
    context
        .time
        .filter(|time| (0..(1_i64 << 53)).contains(time))
        .ok_or_else(|| failure("invalid_value", "Trusted admission time is required"))
}

fn text(value: &Value) -> Result<&str> {
    value
        .as_str()
        .ok_or_else(|| failure("invalid_value", "Expected a string"))
}

#[inline(never)]
fn string_budget(bytes: usize) -> Result<()> {
    if bytes > commonfabric_core_oplib::collections::MAX_VALUE_BYTES {
        return Err(failure(
            "invalid_value",
            "String operation exceeded its input budget",
        ));
    }
    Ok(())
}

#[inline(never)]
fn string_position(value: Value) -> Result<f64> {
    value
        .as_f64()
        .ok_or_else(|| failure("invalid_value", "Expected a numeric string position"))
}

#[inline(never)]
fn array_includes(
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
        access.read(context.args, context.item, context.callback)
    } else {
        owned = eval(context, needle)?;
        Some(&owned)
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
    if needle.is_object() || needle.is_array() {
        return Err(failure("invalid_value", "Expected a scalar array needle"));
    }
    let matched = values[start..].iter().any(|member| {
        if let (Some(a), Some(b)) = (member.as_f64(), needle.as_f64()) {
            commonfabric_core_oplib::collections::number_equal(a, b, true)
        } else {
            member == needle
        }
    });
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

fn clone_expression_value(context: &Context, value: &Value) -> Result<Value> {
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
) -> Result<Value> {
    use crate::event_inputs::Callback;
    let values = source.read(context)?;
    let all = matches!(method, ArrayMethod::Every);
    let mut output = Vec::new();
    for value in values.iter() {
        spend_callback_fuel(context, 1)?;
        let callback = Callback {
            slot,
            value,
            outer: context.callback,
        };
        let scoped = Context {
            callback: Some(&callback),
            ..*context
        };
        let result = eval(&scoped, predicate)?;
        match method {
            ArrayMethod::Some | ArrayMethod::Every => {
                if crate::boolean(&result)? != all {
                    return Ok(Value::Bool(!all));
                }
            }
            ArrayMethod::Map => {
                charge_array_output(context, &result)?;
                output.push(result);
            }
            ArrayMethod::Filter if crate::boolean(&result)? => {
                charge_array_output(context, value)?;
                output.push(value.clone());
            }
            ArrayMethod::Filter => {}
        }
    }
    Ok(if method.returns_array() {
        Value::Array(output)
    } else {
        Value::Bool(all)
    })
}

fn charge_array_output(context: &Context, value: &Value) -> Result<()> {
    if !scalar(value) {
        return Err(failure(
            "invalid_value",
            "Array callbacks must retain scalar values",
        ));
    }
    spend_callback_fuel(context, value.as_str().map_or(0, |text| text.len() as u64))
}

fn eval_array(context: &Context, items: &[Expr]) -> Result<Vec<Value>> {
    let mut values = Vec::with_capacity(items.len());
    for item in items {
        values.push(eval(context, item)?);
    }
    Ok(values)
}

pub(super) fn eval(context: &Context, expression: &Expr) -> Result<Value> {
    let evaluate = |expression| eval(context, expression);
    match expression {
        Expr::Join(join) => join.evaluate(context),
        Expr::Grouped(grouped) => grouped.evaluate(context),
        Expr::Literal(value) => clone_expression_value(context, value),
        Expr::Array(items) => eval_array(context, items).map(Value::Array),
        Expr::Object(fields) => {
            let mut value = Row::new();
            for (name, field) in fields {
                value.insert(name.clone(), evaluate(field)?);
            }
            Ok(Value::Object(value))
        }
        Expr::Actor => Ok(Value::String(context.actor.id.clone())),
        Expr::Time => Ok(Value::from(trusted_time(context)?)),
        Expr::UtcDay => Ok(Value::from(trusted_time(context)? / 86_400_000)),
        Expr::EventId => context
            .id
            .map(Value::from)
            .ok_or_else(|| failure("invalid_value", "Event ID is required")),
        Expr::Local(slot) => match &context.locals[*slot] {
            LocalValue::Json(value) => clone_expression_value(context, value),
            LocalValue::Number(value) => numbers::project(*value),
        },
        Expr::Numeric(number) => match number.evaluate(context)? {
            LocalValue::Json(value) => Ok(value),
            LocalValue::Number(value) => numbers::project(value),
        },
        Expr::Input { access, presence } => {
            let value = access.read(context.args, context.item, context.callback);
            if *presence {
                Ok(Value::Bool(value.is_some()))
            } else if let Some(value) = value {
                clone_expression_value(context, value)
            } else {
                Ok(Value::Null)
            }
        }
        Expr::Arg(name) => {
            let value = context
                .args
                .get(name)
                .ok_or_else(|| failure("invalid_value", "Required event argument is missing"))?;
            clone_expression_value(context, value)
        }

        Expr::Get {
            table: name,
            key,
            field,
        } => {
            let schema = table(&context.plan.tables, name)?;
            let key = evaluate(key)?;
            let key = key
                .as_str()
                .ok_or_else(|| failure("invalid_value", "Expected a row key"))?;
            let selected = context.row(name, key)?;
            let row = selected
                .as_deref()
                .filter(|row| schema.allows_read(context.actor, key, row));
            match field {
                None => Ok(Value::Bool(row.is_some())),
                Some(field) => Ok(row.map(|row| datum(key, row, field)).unwrap_or(Value::Null)),
            }
        }
        Expr::FindKey {
            table: name,
            field,
            value,
        } => {
            let schema = table(&context.plan.tables, name)?;
            let needle = evaluate(value)?;
            #[cfg(not(target_arch = "wasm32"))]
            if matches!(schema.read, super::Read::All)
                && matches!(
                    (schema.fields.get(field), &needle),
                    (Some(FieldType::String), Value::String(_))
                        | (Some(FieldType::Integer), Value::Number(_))
                )
                && let Some(key) = context.first_public_equality(name, field, &needle)?
            {
                return Ok(key.map_or(Value::Null, Value::String));
            }
            let relation = context.relation(name)?;
            let key = relation.as_deref().and_then(|rows| {
                rows.iter()
                    .find(|(key, row)| {
                        schema.allows_read(context.actor, key, row)
                            && row.get(field) == Some(&needle)
                    })
                    .map(|(key, _)| key.clone())
            });
            Ok(key.map_or(Value::Null, Value::String))
        }
        Expr::Nearest(query) => query.read(context),
        #[cfg(feature = "flat-map")]
        Expr::FlatMap(flat) => flat.evaluate(context),
        Expr::Rows { table, query } => rows(context, table, query),
        Expr::Item(field) => context
            .item
            .and_then(|item| item.get(field))
            .cloned()
            .ok_or_else(|| failure("invalid_value", "Mapped row is missing the requested field")),
        Expr::Map { source, value } => {
            let items = evaluate(source)?;
            let items = values(&items)?;
            let mut mapped = Vec::with_capacity(items.len());
            for item in items {
                let scoped = Context {
                    item: Some(item),
                    ..*context
                };
                mapped.push(eval(&scoped, value)?);
            }
            Ok(Value::Array(mapped))
        }
        Expr::Sort { source, columns } => {
            let mut rows = match evaluate(source)? {
                Value::Array(rows) => rows,
                _ => return Err(failure("invalid_value", "Sort requires a list of rows")),
            };
            for row in &rows {
                for column in columns {
                    if !row.get(&column.field).is_some_and(scalar) {
                        return Err(failure(
                            "invalid_value",
                            "Sort requires a scalar field on every row",
                        ));
                    }
                }
            }
            rows.sort_by(|left, right| {
                compare_columns(columns, |field| compare(&left[field], &right[field]))
            });
            Ok(Value::Array(rows))
        }
        Expr::Count(source) => {
            #[cfg(not(target_arch = "wasm32"))]
            if context.base.is_some()
                && let Expr::Rows { table: name, query } = source.as_ref()
                && query.require_key.is_none()
                && let [(field, operand)] = query.filters.as_slice()
                && let schema = table(&context.plan.tables, name)?
                && matches!(schema.read, super::Read::All)
            {
                let value = evaluate(operand)?;
                if matches!(
                    (schema.fields.get(field), &value),
                    (Some(FieldType::String), Value::String(_))
                        | (Some(FieldType::Integer), Value::Number(_))
                ) && let Some(count) = context.count_public_equality(name, field, &value)?
                {
                    return Ok(Value::from(count.min(query.limit)));
                }
            }
            Ok(Value::from(values(&evaluate(source)?)?.len()))
        }
        Expr::Quantify {
            table: name,
            field,
            value,
            all,
            unequal,
        } => {
            let schema = table(&context.plan.tables, name)?;
            let value = evaluate(value)?;
            if let Some(rows) = context.relation(name)? {
                for (key, row) in rows.iter() {
                    if schema.allows_read(context.actor, key, row) {
                        let matches = (row[field] == value) != *unequal;
                        if matches != *all {
                            return Ok(Value::Bool(!*all));
                        }
                    }
                }
            }
            Ok(Value::Bool(*all))
        }

        Expr::Aggregate {
            source,
            field,
            kind,
        } => {
            if matches!(kind, Aggregate::Max)
                && let Some((base, touched)) = context.base
                && let Expr::Rows { table: name, .. } = source.as_ref()
                && scans_collection(source, name)
                && matches!(table(&context.plan.tables, name)?.read, super::Read::All)
                && !touched.keys().any(|(relation, _)| relation == name)
                && let Some(maximum) = base
                    .max_integer(name, field)
                    .map_err(|error| failure("store_read_failed", error))?
            {
                return integer_result(Some(maximum));
            }
            let evaluated = evaluate(source)?;
            if let Aggregate::Rollup(spec) = kind {
                return rollup(values(&evaluated)?, field, spec);
            }
            let rows = values(&evaluated)?;
            let mut values = Vec::with_capacity(rows.len());
            for row in rows {
                values.push(
                    row.get(field)
                        .ok_or_else(|| failure("invalid_value", "Missing aggregate field"))?,
                );
            }
            aggregate(kind, &values, context.fold_fuel)
        }
        Expr::TextJoin(parts) => {
            let mut result = String::new();
            for part in parts {
                let value = evaluate(part)?;
                let number;
                let text = match &value {
                    Value::String(text) => text.as_str(),
                    Value::Bool(true) => "true",
                    Value::Bool(false) => "false",
                    Value::Null => "null",
                    Value::Number(_) => {
                        number = integer(&value)?.to_string();
                        &number
                    }
                    _ => return Err(failure("invalid_value", "Expected a scalar string operand")),
                };
                string_budget(result.len().saturating_add(text.len()))?;
                result.push_str(text);
            }
            Ok(Value::String(result))
        }
        Expr::Key(parts) => {
            let parts = eval_array(context, parts)?;
            if parts.iter().any(|part| !scalar(part)) {
                return Err(failure(
                    "invalid_value",
                    "Composite keys require scalar parts",
                ));
            }
            Ok(Value::String(Value::Array(parts).to_string()))
        }
        Expr::ArrayJoin(source, separator) => {
            let values = source.read(context)?;
            let separator = separator.as_deref().map(evaluate).transpose()?;
            let separator = separator.as_ref().map(text).transpose()?.unwrap_or(",");
            let mut size = separator
                .len()
                .saturating_mul(values.len().saturating_sub(1));
            for value in values.iter() {
                size = size.saturating_add(text(value)?.len());
            }
            string_budget(size)?;
            spend_callback_fuel(context, (size + values.len()) as u64)?;
            let mut result = String::with_capacity(size);
            for (index, value) in values.iter().enumerate() {
                if index != 0 {
                    result.push_str(separator);
                }
                result.push_str(text(value)?);
            }
            Ok(Value::String(result))
        }
        Expr::Text(value, operation) => {
            let value = evaluate(value)?;
            let value = text(&value)?;
            match operation {
                TextOperation::Split(separator, limit) => {
                    let separator = separator.as_deref().map(evaluate).transpose()?;
                    let separator = separator.as_ref().map(text).transpose()?;
                    let limit = limit
                        .as_deref()
                        .map(|limit| numbers::raw_operand(context, limit))
                        .transpose()?;
                    let limit = limit.map_or(u32::MAX, |limit| {
                        if limit.is_finite() {
                            limit.trunc().rem_euclid(4294967296.0) as u32
                        } else {
                            0
                        }
                    }) as usize;
                    spend_callback_fuel(
                        context,
                        (value.len() + separator.map_or(0, str::len)) as u64,
                    )?;
                    let mut parts = Vec::new();
                    commonfabric_core_oplib::text::utf8_split(
                        value,
                        separator,
                        limit,
                        |segment| {
                            if parts.len() >= crate::event_inputs::MAX_ARRAY {
                                return Err(failure(
                                    "invalid_value",
                                    "String split exceeds the array bound",
                                ));
                            }
                            spend_callback_fuel(context, 1)?;
                            let segment = segment.ok_or_else(|| {
                                failure(
                                    "invalid_value",
                                    "String split yields an unpaired UTF-16 surrogate",
                                )
                            })?;
                            parts.push(Value::from(segment));
                            Ok(())
                        },
                    )?;
                    Ok(Value::Array(parts))
                }
                TextOperation::Trim(ends) => {
                    if *ends != TrimEnds::Both {
                        string_budget(value.len())?;
                    }
                    Ok(Value::from(utf8_trim(value, *ends)))
                }
                TextOperation::Access {
                    method,
                    position,
                    fallback,
                } => {
                    let position = string_position(evaluate(position)?)?;
                    string_budget(value.len())?;
                    let point = utf8_code_at(value, position, matches!(method, TextAccess::Point));
                    match (method, point) {
                        (TextAccess::UnitMissing, point) => Ok(Value::Bool(point.is_none())),
                        (TextAccess::Character, None) => Ok(Value::from("")),
                        (TextAccess::Character, Some(unit)) => {
                            let character = char::from_u32(unit).ok_or_else(|| {
                                failure(
                                    "invalid_value",
                                    "String access yields an unpaired UTF-16 surrogate",
                                )
                            })?;
                            let mut bytes = [0; 4];
                            Ok(Value::from(character.encode_utf8(&mut bytes) as &str))
                        }
                        (_, Some(point)) => Ok(Value::from(point)),
                        (_, None) => fallback.as_deref().map_or_else(
                            || Err(failure("invalid_value", "Missing numeric UTF-16 code unit")),
                            evaluate,
                        ),
                    }
                }
                TextOperation::Length => {
                    string_budget(value.len())?;
                    Ok(Value::from(utf8_length(value)))
                }
                TextOperation::Range { slice, start, end } => {
                    let start = string_position(evaluate(start)?)?;
                    let end = end
                        .as_deref()
                        .map(|end| string_position(evaluate(end)?))
                        .transpose()?;
                    string_budget(value.len())?;
                    utf8_range(value, start, end, *slice)
                        .map(Value::from)
                        .ok_or_else(|| {
                            failure(
                                "invalid_value",
                                "String range splits a UTF-16 surrogate pair",
                            )
                        })
                }
                TextOperation::Match {
                    operation,
                    needle,
                    position,
                } => {
                    let needle = evaluate(needle)?;
                    let needle = text(&needle)?;
                    let position = position
                        .as_deref()
                        .map(|expr| string_position(evaluate(expr)?))
                        .transpose()?;
                    string_budget(value.len().saturating_add(needle.len()))?;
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
                    let result = utf8_match(value, needle, position, *operation);
                    Ok(if matches!(operation, Utf8Match::Find | Utf8Match::Last) {
                        Value::from(result as i64)
                    } else {
                        Value::Bool(result >= 0)
                    })
                }
            }
        }
        Expr::Not(value) => Ok(Value::Bool(
            commonfabric_core_reference::row_scalars::negate_bool(boolean(&evaluate(value)?)?),
        )),
        Expr::If { test, yes, no } => evaluate(if boolean(&evaluate(test)?)? { yes } else { no }),
        Expr::ArrayRead { source, index } => {
            let array = source.read(context)?;
            let Some((index, fallback)) = index else {
                return Ok(Value::from(array.len()));
            };
            let index = evaluate(index)?;
            let position = index
                .as_f64()
                .ok_or_else(|| failure("invalid_value", "Expected a numeric array index"))?;
            if position >= 0.0
                && position.fract() == 0.0
                && let Some(value) = array
                    .get(position as usize)
                    .filter(|value| !value.is_null())
            {
                return Ok(value.clone());
            }
            evaluate(fallback)
        }
        Expr::ArrayCallback {
            source,
            predicate,
            slot,
            method,
        } => array_callback(context, source, predicate, *slot, *method),
        Expr::ArrayIncludes {
            source,
            needle,
            position,
        } => array_includes(context, source, needle, position.as_deref()),
        Expr::Eq(left, right) => Ok(Value::Bool(evaluate(left)? == evaluate(right)?)),
        Expr::Less(left, right) => Ok(Value::Bool(
            integer(&evaluate(left)?)? < integer(&evaluate(right)?)?,
        )),
        Expr::Arithmetic(operation, left, right) => {
            let left = integer(&evaluate(left)?)?;
            let right = integer(&evaluate(right)?)?;
            if matches!(operation, Arithmetic::Remainder) && right == 0 {
                return Err(failure(
                    "invalid_value",
                    "Integer remainder requires a nonzero divisor",
                ));
            }
            integer_result(
                commonfabric_core_reference::row_scalars::integer_arithmetic(
                    *operation, left, right,
                ),
            )
        }
    }
}

fn values(value: &Value) -> Result<&[Value]> {
    value
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| failure("invalid_value", "Expected a list of rows"))
}

fn integer(value: &Value) -> Result<i64> {
    safe_integer(value).ok_or_else(|| failure("invalid_value", "Expected a safe integer"))
}

fn integer_result(value: Option<i64>) -> Result<Value> {
    value
        .map(Value::from)
        .filter(|value| safe_integer(value).is_some())
        .ok_or_else(|| failure("invalid_value", "Integer result exceeds range"))
}

fn aggregate(
    kind: &Aggregate,
    values: &[&Value],
    budget: Option<&std::cell::Cell<u64>>,
) -> Result<Value> {
    if matches!(kind, Aggregate::NumberSum) {
        use commonfabric_core_reference::row_scalars::{FoldError, sum_numbers};
        if values.len() > commonfabric_core_oplib::collections::MAX_ELEMENTS {
            return Err(failure("range_error", "Number fold exceeds its row bound"));
        }
        let mut input = Vec::with_capacity(values.len());
        for value in values {
            input.push(integer(value)? as f64);
        }
        let mut fuel = commonfabric_core_oplib::Fuel::new(
            budget.map_or(crate::NUMBER_FOLD_FUEL, std::cell::Cell::get),
        );
        let total = sum_numbers(input, &mut fuel);
        if let Some(budget) = budget {
            budget.set(fuel.remaining());
        }
        let total = total.map_err(|error| match error {
            FoldError::Fuel => failure("fuel_exhausted", "Number fold exceeds its fuel bound"),
            FoldError::Size => failure("range_error", "Number fold exceeds its row bound"),
            FoldError::Step => failure("invalid_value", "Invalid Number fold step"),
        })?;
        return Ok(Value::from(total));
    }

    if matches!(kind, Aggregate::GroupCount) {
        let mut counts = BTreeMap::new();
        for value in values {
            counts.entry(value.to_string()).or_insert((*value, 0)).1 += 1;
        }
        let mut counts: Vec<_> = counts.into_values().collect();
        counts.sort_by(|(left, _), (right, _)| compare(left, right));
        return Ok(Value::Array(
            counts
                .into_iter()
                .map(|(key, count)| json!({ "key": key, "count": count }))
                .collect(),
        ));
    }
    let mut numbers = Vec::with_capacity(values.len());
    for value in values {
        numbers.push(integer(value)?);
    }
    if matches!(kind, Aggregate::Max) {
        return Ok(Value::from(numbers.into_iter().max().unwrap_or(0)));
    }
    integer_result(numbers.into_iter().try_fold(0_i64, i64::checked_add))
}

fn rollup(rows: &[Value], key: &str, spec: &Rollup) -> Result<Value> {
    if rows.len() > spec.input_limit {
        return Err(failure("range_error", "Rollup exceeds its input bound"));
    }
    let mut groups: BTreeMap<&str, (usize, i64, Vec<i64>)> = BTreeMap::new();
    for row in rows {
        let name = row
            .get(key)
            .and_then(Value::as_str)
            .ok_or_else(|| failure("invalid_value", "Missing rollup key"))?;
        let tie = integer(&row[&spec.tie])?;
        let group = groups
            .entry(name)
            .or_insert_with(|| (0, tie, vec![0; spec.totals.len()]));
        group.0 += 1;
        group.1 = group.1.min(tie);
        for (field, sum) in spec.totals.iter().zip(&mut group.2) {
            *sum = sum
                .checked_add(integer(&row[field])?)
                .ok_or_else(|| failure("range_error", "Rollup total overflow"))?;
        }
    }
    let mut results = Vec::with_capacity(groups.len());
    for (name, (count, tie, totals)) in groups {
        let mut row = Row::new();
        row.insert("$key".to_owned(), Value::from(name));
        row.insert("count".to_owned(), Value::from(count));
        for (field, total) in spec.totals.iter().zip(totals) {
            row.insert(field.clone(), integer_result(Some(total))?);
        }
        results.push((row, tie));
    }
    results.sort_by(|(left, left_tie), (right, right_tie)| {
        compare_columns(&spec.sort, |field| compare(&left[field], &right[field]))
            .then_with(|| left_tie.cmp(right_tie))
            .then_with(|| compare(&left["$key"], &right["$key"]))
    });
    Ok(Value::Array(
        results
            .into_iter()
            .take(spec.limit)
            .map(|(row, _)| Value::Object(row))
            .collect(),
    ))
}

fn datum(key: &str, row: &Row, name: &str) -> Value {
    if name == "$key" {
        Value::from(key)
    } else {
        row.get(name).cloned().unwrap_or(Value::Null)
    }
}

fn compare(left: &Value, right: &Value) -> Ordering {
    fn rank(value: &Value) -> u8 {
        match value {
            Value::Null => 0,
            Value::Bool(_) => 1,
            Value::Number(_) => 2,
            Value::String(_) => 3,
            _ => 4,
        }
    }
    rank(left)
        .cmp(&rank(right))
        .then_with(|| match (left, right) {
            (Value::String(left), Value::String(right)) => left.cmp(right),
            (Value::Bool(left), Value::Bool(right)) => left.cmp(right),
            (Value::Number(left), Value::Number(right)) => left.as_i64().cmp(&right.as_i64()),
            _ => Ordering::Equal,
        })
}

fn sort_columns(expression: &Row) -> Result<Vec<SortColumn>> {
    array(expression, "sort")?
        .iter()
        .map(|item| {
            let item = record(item)?;
            verify_keys(item, &["field", "desc"])?;
            let descending = item
                .get("desc")
                .map(|value| {
                    value
                        .as_bool()
                        .ok_or_else(|| invalid("Sort direction must be a boolean"))
                })
                .transpose()?
                .unwrap_or(false);
            Ok(SortColumn {
                field: string(item, "field")?.to_owned(),
                descending,
            })
        })
        .collect()
}

fn compare_columns(columns: &[SortColumn], compare: impl Fn(&str) -> Ordering) -> Ordering {
    for column in columns {
        let order = compare(&column.field);
        if order != Ordering::Equal {
            return if column.descending {
                order.reverse()
            } else {
                order
            };
        }
    }
    Ordering::Equal
}

fn rows(context: &Context, name: &str, query: &Query) -> Result<Value> {
    rows_with_limit(context, name, query, query.limit)
}

fn rows_with_limit(context: &Context, name: &str, query: &Query, limit: usize) -> Result<Value> {
    let table = table(&context.plan.tables, name)?;
    let mut filters = Vec::with_capacity(query.filters.len());
    for (name, value) in &query.filters {
        filters.push((name, eval(context, value)?));
    }
    let required = query
        .require_key
        .as_ref()
        .map(|(peer, field)| {
            Ok((
                super::table(&context.plan.tables, peer)?,
                context.relation(peer)?,
                field,
            ))
        })
        .transpose()?;
    let relation = context.relation(name)?;
    let rows = relation
        .as_deref()
        .into_iter()
        .flatten()
        .filter(|(key, row)| table.allows_read(context.actor, key, row))
        .filter(|(key, row)| {
            filters
                .iter()
                .all(|(name, value)| datum(key, row, name) == *value)
        })
        .filter(|(_, row)| {
            required.as_ref().is_none_or(|(table, target, field)| {
                row.get(*field).and_then(Value::as_str).is_some_and(|key| {
                    target
                        .as_deref()
                        .and_then(|rows| rows.get(key))
                        .is_some_and(|related| table.allows_read(context.actor, key, related))
                })
            })
        });
    let mut rows: Vec<_> = if query.columns.is_empty() && !table.append_order {
        rows.take(limit).collect()
    } else {
        rows.collect()
    };
    if !query.columns.is_empty() || table.append_order {
        rows.sort_unstable_by(|(left_key, left), (right_key, right)| {
            let order = if query.columns.is_empty() {
                compare(&left[super::APPEND_ORDER], &right[super::APPEND_ORDER])
            } else {
                compare_columns(&query.columns, |field| {
                    compare(
                        &datum(left_key, left, field),
                        &datum(right_key, right, field),
                    )
                })
            };
            order.then_with(|| left_key.cmp(right_key))
        });
    }
    Ok(Value::Array(
        rows.into_iter()
            .take(limit)
            .map(|(key, row)| {
                if let Some(projection) = &query.project {
                    return Value::Object(
                        projection
                            .iter()
                            .map(|name| (name.clone(), datum(key, row, name)))
                            .collect(),
                    );
                }
                let mut row = row.clone();
                if table.append_order {
                    row.remove(super::APPEND_ORDER);
                }
                row.insert("$key".into(), Value::String(key.clone()));
                Value::Object(row)
            })
            .collect(),
    ))
}

/// A source relation sufficient to recompute one public, unfiltered view field.
pub struct PublicWindow {
    pub output: String,
    pub table: String,
    pub order: Vec<(String, bool)>,
    pub limit: Option<u32>,
    /// Projected output names and their source columns, including field-lock aliases.
    pub projection: Option<BTreeMap<String, String>>,
}

impl super::CompiledPlan {
    /// Returns sufficient source windows when every view field is a direct row
    /// selection. A prediction snapshot always requires the full relation.
    pub fn public_windows(&self) -> Option<Vec<PublicWindow>> {
        if !self.all_rows_visible() || self.needs_host_allocations() {
            return None;
        }
        let Expr::Object(fields) = &self.view else {
            return None;
        };
        let mut windows = Vec::with_capacity(fields.len());
        for (output, expr) in fields {
            let (source, aliases) = match expr {
                Expr::Map { source, value } => {
                    let Expr::Object(fields) = value.as_ref() else {
                        return None;
                    };
                    (source.as_ref(), Some(fields))
                }
                direct => (direct, None),
            };
            let Expr::Rows { table, query } = source else {
                return None;
            };
            let projection = if let Some(fields) = aliases {
                let selected = query.project.as_ref()?;
                let mut columns = BTreeMap::new();
                for (output, expr) in fields {
                    let Expr::Item(column) = expr else {
                        return None;
                    };
                    if !selected.contains(column) {
                        return None;
                    }
                    columns.insert(output.clone(), column.clone());
                }
                Some(columns)
            } else {
                query.project.as_ref().map(|fields| {
                    fields
                        .iter()
                        .map(|field| (field.clone(), field.clone()))
                        .collect()
                })
            };
            if !query.filters.is_empty() || query.require_key.is_some() {
                return None;
            }
            // Query.limit uses usize::MAX for "all"; an explicit maximum u32
            // on wasm also denotes the full representable collection.
            let limit = (query.limit != usize::MAX)
                .then(|| u32::try_from(query.limit).ok())
                .flatten();
            let mut order = Vec::new();
            if limit.is_some() {
                for col in &query.columns {
                    if col.field != "$key"
                        && !matches!(
                            self.tables[table].fields.get(&col.field),
                            Some(super::FieldType::Integer | super::FieldType::Boolean)
                        )
                    {
                        return None;
                    }
                    order.push((col.field.clone(), col.descending));
                }
            }
            windows.push(PublicWindow {
                output: output.clone(),
                table: table.clone(),
                order,
                limit,
                projection,
            });
        }
        windows.iter().any(|w| w.limit.is_some()).then_some(windows)
    }
}

/// The exact authorized lookup that supplies a window's equality operand.
#[derive(Clone, PartialEq)]
pub struct WindowParameter {
    pub table: String,
    /// None selects the caller's row key.
    pub key: Option<String>,
    pub field: String,
    /// Used only when this authorized point read evaluates to null.
    pub fallback: Option<Value>,
}

/// An equality operand that can be resolved without reading the selected relation.
#[derive(Clone)]
pub enum EqualityOperand {
    Literal(Value),
    Parameter(WindowParameter),
}

/// A bounded equality selection over authorized source rows.
#[derive(Clone)]
pub struct EqualityWindow {
    pub table: String,
    pub filters: Vec<(String, EqualityOperand)>,
    pub order: Vec<(String, bool)>,
    pub audience: super::ReadClass,
    pub limit: u32,
}

fn point_parameter(expr: &Expr) -> Option<(&str, Option<&str>, &str)> {
    let Expr::Get {
        table,
        key,
        field: Some(field),
    } = expr
    else {
        return None;
    };
    let row = match key.as_ref() {
        Expr::Actor => None,
        Expr::Literal(Value::String(value)) => Some(value.as_str()),
        _ => return None,
    };
    Some((table, row, field))
}

fn equality_parameter(expr: &Expr) -> Option<(&str, Option<&str>, &str, Option<&Value>)> {
    if let Expr::If { test, yes, no } = expr {
        let Expr::Eq(probe, missing) = test.as_ref() else {
            return None;
        };
        let Expr::Literal(Value::Null) = missing.as_ref() else {
            return None;
        };
        let Expr::Literal(fallback) = yes.as_ref() else {
            return None;
        };
        let parameter = point_parameter(no)?;
        if point_parameter(probe)? != parameter {
            return None;
        }
        return Some((parameter.0, parameter.1, parameter.2, Some(fallback)));
    }
    let (table, row, field) = point_parameter(expr)?;
    Some((table, row, field, None))
}

impl super::CompiledPlan {
    /// Recognizes entire views that can be reconstructed from bounded equality
    /// windows and their same-snapshot point reads.
    pub fn equality_windows(&self) -> Option<Vec<EqualityWindow>> {
        let mut windows = Vec::new();
        self.collect_equality_windows(&self.view, &mut windows)?;
        (!windows.is_empty()).then_some(windows)
    }

    fn collect_equality_windows(
        &self,
        expr: &Expr,
        windows: &mut Vec<EqualityWindow>,
    ) -> Option<()> {
        if let Expr::Object(fields) = expr {
            for (_, field) in fields {
                self.collect_equality_windows(field, windows)?;
            }
            return Some(());
        }
        if let Expr::If { test, yes, no } = expr {
            let Expr::Eq(probe, missing) = test.as_ref() else {
                return None;
            };
            if !matches!(missing.as_ref(), Expr::Literal(Value::Null))
                || !matches!(yes.as_ref(), Expr::Literal(_))
            {
                return None;
            }
            let Expr::Get {
                table,
                key,
                field: Some(_),
            } = no.as_ref()
            else {
                return None;
            };
            let search = |key: &Expr| {
                let Expr::FindKey {
                    table: source,
                    field,
                    value,
                } = key
                else {
                    return None;
                };
                if source != table {
                    return None;
                }
                Some((field.clone(), self.window_parameter(table, field, value)?))
            };
            let filter = search(key)?;
            if filter != search(probe)? || self.tables[table].append_order {
                return None;
            }
            windows.push(self.equality_window(
                table,
                vec![(filter.0, EqualityOperand::Parameter(filter.1))],
                vec![],
                1,
            )?);
            return Some(());
        }
        let source = if let Expr::Map { source, value } = expr {
            let Expr::Object(fields) = value.as_ref() else {
                return None;
            };
            if !fields
                .iter()
                .all(|(_, value)| matches!(value, Expr::Item(_)))
            {
                return None;
            }
            source.as_ref()
        } else {
            expr
        };
        let Expr::Rows { table, query } = source else {
            return None;
        };
        if !(1..=2).contains(&query.filters.len()) {
            return None;
        }
        let schema = &self.tables[table];
        let filters = query
            .filters
            .iter()
            .map(|(field, filter)| {
                let operand = match filter {
                    Expr::Literal(value)
                        if matches!(
                            (schema.fields.get(field)?, value),
                            (FieldType::Boolean, Value::Bool(_))
                                | (FieldType::String, Value::String(_))
                        ) || matches!(schema.fields.get(field)?, FieldType::Integer)
                            && safe_integer(value).is_some() =>
                    {
                        EqualityOperand::Literal(value.clone())
                    }
                    _ => EqualityOperand::Parameter(self.window_parameter(table, field, filter)?),
                };
                Some((field.clone(), operand))
            })
            .collect::<Option<Vec<_>>>()?;
        let mut order = Vec::new();
        for (index, column) in query.columns.iter().enumerate() {
            if column.field == "$key" && !column.descending && index + 1 == query.columns.len() {
                break;
            }
            if !matches!(schema.fields.get(&column.field), Some(FieldType::Integer))
                || order.len() == 3
            {
                return None;
            }
            order.push((column.field.clone(), column.descending));
        }
        if query.require_key.is_some()
            || query.limit > 4096
            || (query.columns.is_empty() && schema.append_order)
        {
            return None;
        }
        windows.push(self.equality_window(table, filters, order, query.limit as u32)?);
        Some(())
    }

    fn window_parameter(
        &self,
        relation: &str,
        field: &str,
        filter: &Expr,
    ) -> Option<WindowParameter> {
        let (parameter_table, key, parameter_field, fallback) = equality_parameter(filter)?;
        let parameter_schema = &self.tables[parameter_table];
        match parameter_schema.read {
            super::Read::All => {}
            super::Read::SelfOnly if key.is_none() => {}
            _ => return None,
        }
        let kind = self.tables[relation].fields.get(field)?;
        let parameter_kind = parameter_schema.fields.get(parameter_field)?;
        if !matches!(
            (kind, parameter_kind),
            (FieldType::String, FieldType::String)
                | (FieldType::Integer, FieldType::Integer)
                | (FieldType::Boolean, FieldType::Boolean)
        ) || fallback.is_some_and(|value| match kind {
            FieldType::String => !value.is_string(),
            FieldType::Integer => safe_integer(value).is_none(),
            FieldType::Boolean => !value.is_boolean(),
            FieldType::Json => true,
        }) {
            return None;
        }
        Some(WindowParameter {
            table: parameter_table.to_owned(),
            key: key.map(str::to_owned),
            field: parameter_field.to_owned(),
            fallback: fallback.cloned(),
        })
    }

    fn equality_window(
        &self,
        table: &str,
        filters: Vec<(String, EqualityOperand)>,
        order: Vec<(String, bool)>,
        limit: u32,
    ) -> Option<EqualityWindow> {
        let schema = &self.tables[table];
        let audience = match schema.read {
            super::Read::All => super::ReadClass::Public,
            super::Read::SelfOnly => super::ReadClass::ActorKey,
            super::Read::Issuer
                if matches!(schema.fields.get("issuer"), Some(FieldType::String)) =>
            {
                super::ReadClass::Issuer
            }
            _ => return None,
        };
        Some(EqualityWindow {
            table: table.to_owned(),
            filters,
            order,
            audience,
            limit,
        })
    }
}

impl super::CompiledPlan {
    /// Describes the public projected fields of an installed row selection.
    /// Opaque JSON and private tables require richer contracts.
    pub fn public_export_schema(&self, output: &str) -> Option<BTreeMap<String, &'static str>> {
        let (_, expr) = self.public_selection(output)?;
        let Expr::Rows { table, query } = expr else {
            return None;
        };
        let schema = &self.tables[table];
        let projected = query.project.as_ref()?;
        projected
            .iter()
            .map(|key| {
                let kind = if key == "$key" {
                    "string"
                } else {
                    match schema.fields.get(key)? {
                        FieldType::String => "string",
                        FieldType::Integer => "integer",
                        FieldType::Boolean => "boolean",
                        FieldType::Json => return None,
                    }
                };
                Some((key.clone(), kind))
            })
            .collect()
    }

    fn public_selection(&self, output: &str) -> Option<&(String, Expr)> {
        self.public_windows()?
            .into_iter()
            .find(|window| window.output == output && window.limit.is_some())?;
        let Expr::Object(fields) = &self.view else {
            return None;
        };
        fields.iter().find(|(name, expr)| name==output && matches!(expr,Expr::Rows{query,..} if query.filters.is_empty() && query.require_key.is_none() && query.limit!=usize::MAX))
    }

    /// Runs the installed export expression under the requesting actor.
    pub fn read_public_export(
        &self,
        output: &str,
        actor_id: &str,
        input: Value,
    ) -> std::result::Result<Value, String> {
        if actor_id.is_empty() {
            return Err("Missing export viewer".into());
        }
        let (_, expr) = self.public_selection(output).ok_or("Unavailable export")?;
        let snapshot = serde_json::from_value(input).map_err(|e| e.to_string())?;
        super::validate_snapshot(&self.tables, &snapshot, "invalid_snapshot")
            .map_err(|e| e.message)?;
        let actor = super::Actor {
            id: actor_id.to_owned(),
            role: super::Role::Reader,
        };
        eval(
            &Context {
                plan: self,
                actor: &actor,
                snapshot: &snapshot,
                args: &Row::new(),
                id: None,
                time: None,
                item: None,
                callback: None,
                base: None,
                fold_fuel: None,
                locals: &[],
            },
            expr,
        )
        .map_err(|e| e.message)
    }
}

impl super::CompiledPlan {
    /// Projects a host-supplied bounded root and direct children under the viewer.
    pub fn read_related_view(
        &self,
        relation: &str,
        max_rows: usize,
        request: Value,
    ) -> std::result::Result<Value, String> {
        let evaluate = || {
            let request = self.prepare(request)?;
            if !matches!(request.op, super::Operation::Read)
                || request.actor.id.is_empty()
                || !(1..=51).contains(&max_rows)
                || request
                    .snapshot
                    .get(relation)
                    .is_none_or(|rows| rows.len() > max_rows)
            {
                return Err(invalid("Invalid related read"));
            }
            super::validate_snapshot(&self.tables, &request.snapshot, "invalid_snapshot")?;
            let Expr::Object(expressions) = &self.view else {
                return Err(invalid("Unavailable related projection"));
            };
            let context = Context {
                plan: self,
                actor: &request.actor,
                snapshot: &request.snapshot,
                args: &request.args,
                id: None,
                time: request.time,
                item: None,
                callback: None,
                base: None,
                fold_fuel: None,
                locals: &[],
            };
            let mut fields = Row::new();
            for (name, expr) in expressions {
                let value = match expr {
                    Expr::Rows { table, query } if table == relation => {
                        rows_with_limit(&context, table, query, max_rows)?
                    }
                    _ => eval(&context, expr)?,
                };
                fields.insert(name.clone(), value);
            }
            Ok(Value::Object(fields))
        };
        evaluate().map_err(|error| error.message)
    }

    /// Checks a compiler-proposed append-only physical layout against the
    /// installed executable operations. An absent limit is a full collection read.
    pub fn append_collection_window(
        &self,
        name: &str,
        order_field: &str,
        parent_field: &str,
    ) -> Option<Option<u32>> {
        use super::{FieldType, Instruction, Mutation, Read};
        let table = self.tables.get(name)?;
        if !matches!(table.read, Read::All)
            || !matches!(table.fields.get(order_field), Some(FieldType::Integer))
            || !matches!(table.fields.get(parent_field), Some(FieldType::String))
            || self.initial.get(name).is_some_and(|rows| !rows.is_empty())
        {
            return None;
        }
        fn validate(
            steps: &[Mutation],
            name: &str,
            order_field: &str,
            parent_field: &str,
            found: &mut bool,
        ) -> bool {
            steps.iter().all(|step| match &step.operation {
                Instruction::Put { table, key, fields, .. } => {
                    if table != name { return true; }
                    if let Expr::Arg(target) = key {
                        return [order_field, parent_field].into_iter().all(|field| {
                            fields.iter().any(|(name, expr)| name == field && matches!(expr,
                                Expr::Get { table: source, key: selected, field: saved }
                                    if source == table && saved.as_deref() == Some(field)
                                        && matches!(selected.as_ref(), Expr::Arg(arg) if arg == target)
                            ))
                        });
                    }
                    *found = true;
                    matches!(key, Expr::Key(parts) if matches!(parts.as_slice(), [Expr::Actor, Expr::EventId]))
                        && fields.iter().any(|(field, expr)| field == parent_field
                            && match expr { Expr::Arg(_) => true, Expr::Literal(value) => value.as_str() == Some(""), _ => false })
                        && fields.iter().any(|(field, expr)| field == order_field && matches!(
                            expr,
                            Expr::Arithmetic(Arithmetic::Add, left, right) if matches!(right.as_ref(), Expr::Literal(value) if value.as_i64() == Some(1))
                                && matches!(left.as_ref(), Expr::Aggregate {source,field,kind:Aggregate::Max}
                                    if field == order_field && scans_collection(source, name))
                        ))
                }
                Instruction::Delete { table, .. } => table != name,
                Instruction::If { then_steps, else_steps, .. } => {
                    validate(then_steps, name, order_field, parent_field, found)
                        && validate(else_steps, name, order_field, parent_field, found)
                }
                Instruction::Require { .. } | Instruction::Capture(_) => true,
                Instruction::Schedule { .. } | Instruction::Each { .. } | Instruction::EachInput { .. } => false,
            })
        }
        let mut found = false;
        if !self
            .events
            .values()
            .all(|steps| validate(steps, name, order_field, parent_field, &mut found))
            || !found
        {
            return None;
        }
        let Expr::Object(fields) = &self.view else {
            return None;
        };
        let mut selections = fields
            .iter()
            .filter_map(|(_, expression)| match expression {
                Expr::Rows { table, query } if table == name => Some(query),
                _ => None,
            });
        let query = selections.next()?;
        if selections.next().is_some()
            || !fields.iter().all(|(_, expression)| match expression {
                Expr::Rows { .. } => true,
                Expr::Get { table, key, field } => {
                    matches!(key.as_ref(), Expr::Actor)
                        && field.is_some()
                        && self
                            .tables
                            .get(table)
                            .is_some_and(|relation| matches!(relation.read, Read::SelfOnly))
                }
                _ => false,
            })
            || !query.filters.is_empty()
            || query.require_key.is_some()
            || !matches!(query.columns.as_slice(), [column] if column.field == order_field && !column.descending)
        {
            return None;
        }
        Some(
            (query.limit != usize::MAX)
                .then(|| u32::try_from(query.limit).ok())
                .flatten(),
        )
    }
}

fn scans_collection(source: &Expr, name: &str) -> bool {
    matches!(source, Expr::Rows { table, query }
        if table == name && query.filters.is_empty() && query.require_key.is_none() && query.project.is_none()
            && query.limit == usize::MAX)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn key_filter_requires_a_visible_referenced_row_before_limiting() {
        let plan = json!({
            "tables": {
                "marks":{"fields":{"option":"string"},"write":"writer","read":"all"},
                "options":{"fields":{"issuer":"string"},"write":"issuer","read":"issuer"}
            },
            "events":{},
            "view":{"marks":{"$":"rows","table":"marks",
                "requireKey":{"table":"options","field":"option"},"project":["$key"],"limit":1}}
        });
        let key = json!(["owner", "local-row"]).to_string();
        let snapshot = json!({
            "marks":{"a":{"option":"missing"},"b":{"option":key}},
            "options":{(key):{"issuer":"owner"}}
        });
        let read = |actor| {
            super::super::evaluate_json(
                &serde_json::to_vec(&json!({
                    "op":"read","plan":plan,"snapshot":snapshot,"actor":{"id":actor,"role":"reader"}
                }))
                .unwrap(),
            )
        };
        let visible: serde_json::Value = serde_json::from_slice(&read("owner")).unwrap();
        let hidden: serde_json::Value = serde_json::from_slice(&read("guest")).unwrap();
        assert_eq!(visible["view"]["marks"], json!([{"$key":"b"}]), "{visible}");
        assert_eq!(hidden["view"]["marks"], json!([]));
    }
}

/// A complete public projection plus the key argument of each verified lookup.
pub struct HeldRowPrediction {
    pub output: String,
    pub relation: String,
    pub actions: BTreeMap<String, String>,
}

impl super::CompiledPlan {
    /// Checks the first installed prediction subset. A successful event reads
    /// and updates exactly one existing row named by an argument, and its
    /// entire relation is reconstructible from the public view.
    pub fn held_row_prediction(&self) -> Option<HeldRowPrediction> {
        use super::{Instruction, Mutation, Read, Write};

        let Expr::Object(outputs) = &self.view else {
            return None;
        };
        let [(output, Expr::Rows { table, query })] = outputs.as_slice() else {
            return None;
        };
        let schema = &self.tables[table];
        let projection = query.project.as_ref()?;
        if self.tables.len() != 1
            || !matches!(schema.read, Read::All)
            || !matches!(schema.write, Write::Writer)
            || !query.filters.is_empty()
            || query.require_key.is_some()
            || query.limit != usize::MAX
            || projection.len() != schema.fields.len() + 1
            || !projection.iter().any(|field| field == "$key")
            || !schema
                .fields
                .iter()
                .all(|(field, kind)| !matches!(kind, FieldType::Json) && projection.contains(field))
        {
            return None;
        }
        let actions: BTreeMap<_, _> = self
            .events
            .iter()
            .filter_map(|(action, steps)| {
                let [
                    Mutation {
                        condition: None,
                        operation:
                            Instruction::Require {
                                test:
                                    Expr::Get {
                                        table: required,
                                        key: lookup,
                                        field: None,
                                    },
                                ..
                            },
                    },
                    Mutation {
                        condition: None,
                        operation:
                            Instruction::Put {
                                table: target,
                                key: Expr::Arg(key),
                                fields,
                                allocation_site: None,
                            },
                    },
                ] = steps.as_slice()
                else {
                    return None;
                };
                let same_key = |expr: &Expr| matches!(expr, Expr::Arg(name) if name == key);
                if required != table
                    || target != table
                    || !same_key(lookup)
                    || !fields.iter().all(|(_, value)| match value {
                        Expr::Arg(_) | Expr::Literal(_) => true,
                        Expr::Get {
                            table: source,
                            field: Some(field),
                            key,
                        } if source == table && schema.fields.contains_key(field) => same_key(key),
                        _ => false,
                    })
                {
                    return None;
                }
                Some((action.clone(), key.clone()))
            })
            .collect();
        (!actions.is_empty()).then(|| HeldRowPrediction {
            output: output.clone(),
            relation: table.clone(),
            actions,
        })
    }
}

#[cfg(test)]
mod held_row_tests {
    use super::*;

    #[test]
    fn verify_same_row_lookup_with_complete_public_projection() {
        let plan = json!({
            "tables": {"items": {"read":"all", "write":"writer", "fields":{"title":"string","done":"boolean"}}},
            "events": {"check": [
                {"op":"require","test":{"$":"exists","table":"items","key":{"$":"arg","name":"id"}}},
                {"op":"put","table":"items","key":{"$":"arg","name":"id"},"fields":{
                    "title":{"$":"get","table":"items","key":{"$":"arg","name":"id"},"field":"title"},
                    "done":{"$":"arg","name":"done"}
                }}
            ]},
            "view": {"items":{"$":"rows","table":"items","project":["$key","title","done"]}}
        });
        let compile = |plan| crate::CompiledPlan::compile(plan).unwrap();
        assert_eq!(
            compile(plan.clone()).held_row_prediction().unwrap().actions["check"],
            "id"
        );

        let mut other_key = plan.clone();
        other_key["events"]["check"][1]["fields"]["title"]["key"]["name"] = json!("other");
        assert!(compile(other_key).held_row_prediction().is_none());

        let mut partial = plan.clone();
        partial["view"]["items"]["project"] = json!(["$key", "done"]);
        assert!(compile(partial).held_row_prediction().is_none());

        let mut bounded = plan;
        bounded["view"]["items"]["limit"] = json!(64);
        assert!(compile(bounded).held_row_prediction().is_none());
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[test]
#[ignore = "local release-mode relation quantifier benchmark"]
fn measure_quantified_reads() {
    use std::{hint::black_box, time::Instant};

    let make = |view| {
        super::CompiledPlan::compile(json!({
            "tables":{"items":{"fields":{"available":"boolean"},"write":"writer"}},
            "events":{}, "view":{"available":view}
        }))
        .unwrap()
    };
    let quantifier = make(
        json!({"$":"quantify","table":"items","field":"available","value":true,
        "all":false,"unequal":false}),
    );
    let legacy = make(json!({"$":"lt","left":0,"right":{"$":"count","rows":{
        "$":"rows","table":"items","where":{"available":true},"project":["available"]
    }}}));
    let actor = super::Actor {
        id: "ada".into(),
        role: super::Role::Reader,
    };
    let args = Row::new();
    for length in [10_000, 100_000] {
        for first_hit in [true, false] {
            let rows = (0..length)
                .map(|key| {
                    (
                        format!("{key:08}"),
                        Row::from_iter([("available".into(), json!(first_hit && key == 0))]),
                    )
                })
                .collect();
            let snapshot = BTreeMap::from([("items".into(), rows)]);
            let sample = |plan: &super::CompiledPlan| {
                let context = Context {
                    plan,
                    actor: &actor,
                    snapshot: &snapshot,
                    args: &args,
                    id: None,
                    time: None,
                    item: None,
                    callback: None,
                    base: None,
                    fold_fuel: None,
                    locals: &[],
                };
                assert_eq!(eval(&context, &plan.view).unwrap()["available"], first_hit);
                let mut durations: Vec<_> = (0..21)
                    .map(|_| {
                        let start = Instant::now();
                        black_box(eval(black_box(&context), &plan.view).unwrap());
                        start.elapsed().as_secs_f64() * 1_000_000.0
                    })
                    .collect();
                durations.sort_by(f64::total_cmp);
                durations[10]
            };
            let base = sample(&legacy);
            let selected = sample(&quantifier);
            println!(
                "{length} rows, early match {first_hit}: filter/count {base:.3} µs, quantified read {selected:.3} µs"
            );
        }
    }
}
