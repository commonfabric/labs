//! Evaluates trusted, hand-authored relational plans for a bounded row runtime.

#![forbid(unsafe_code)]

use std::{cell::Cell, collections::BTreeMap};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

mod nearest;
pub mod observation;
pub use nearest::Nearest;
mod view_inputs;
pub use view_inputs::{ReadClass, ViewInputs};
mod event_inputs;
mod expression;
#[cfg(feature = "flat-map")]
mod flat_map;
mod grouped;
mod join;
#[cfg(feature = "flat-map")]
pub use flat_map::KeptFlatMap;
mod row_source;
use event_inputs::{EventFields, Shape};
pub use expression::{
    EqualityOperand, EqualityWindow, HeldRowPrediction, PublicWindow, WindowParameter,
};
use expression::{Expr, InputScope, compile as compile_expr, eval};
pub use row_source::{RowSource, iteration_row_bytes};
mod numbers;
mod prepared_view;
use prepared_view::evaluate_view;
pub use prepared_view::{ParkedView, PreparedView};

const NUMBER_FOLD_FUEL: u64 = 131_072;
const MAX_HANDLER_LOCALS: usize = 32;

type Tables = BTreeMap<String, Table>;
type Row = Map<String, Value>;
type Snapshot = BTreeMap<String, BTreeMap<String, Row>>;
type TouchedRows = BTreeMap<(String, String), Option<Row>>;
type Result<T> = std::result::Result<T, Failure>;

#[derive(Clone, Debug, Serialize)]
struct Failure {
    code: &'static str,
    message: String,
    #[serde(skip)]
    request_site: Option<usize>,
}

#[cold]
#[inline(never)]
fn failure(code: &'static str, message: impl Into<String>) -> Failure {
    Failure {
        code,
        message: message.into(),
        request_site: None,
    }
}

#[cold]
#[inline(never)]
fn invalid(message: impl Into<String>) -> Failure {
    failure("invalid_plan", message)
}

#[cold]
#[inline(never)]
fn refused(message: impl Into<String>) -> Failure {
    failure("refused", message)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Actor {
    id: String,
    role: Role,
}

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Role {
    Owner,
    Writer,
    Reader,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "snake_case")]
enum Read {
    #[default]
    All,
    #[serde(rename = "self")]
    SelfOnly,
    Issuer,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Write {
    Owner,
    Writer,
    #[serde(rename = "self")]
    SelfOnly,
    Issuer,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum FieldType {
    String,
    Integer,
    Boolean,
    Json,
}

const MAX_ROW_INTEGER: i64 = 9_007_199_254_740_991;
/// Compiler-owned storage field for the position of each ordered append.
pub const APPEND_ORDER: &str = "__cf_append_order";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Table {
    fields: BTreeMap<String, FieldType>,
    #[serde(default)]
    read: Read,
    write: Write,
    #[serde(default, rename = "appendOrder")]
    append_order: bool,
}

impl Table {
    fn has_field(&self, field: &str) -> bool {
        field == "$key" || self.fields.contains_key(field)
    }

    fn allows_read(&self, actor: &Actor, key: &str, row: &Row) -> bool {
        match self.read {
            Read::All => true,
            Read::SelfOnly => key == actor.id,
            Read::Issuer => row.get("issuer").and_then(Value::as_str) == Some(&actor.id),
        }
    }

    fn allows_write(&self, actor: &Actor, key: &str, existing: Option<&Row>) -> bool {
        if actor.role == Role::Reader {
            return false;
        }
        match self.write {
            Write::Owner => actor.role == Role::Owner,
            Write::Writer => true,
            Write::SelfOnly => key == actor.id,
            Write::Issuer => {
                (!matches!(self.read, Read::Issuer) || actor_key(key, &actor.id))
                    && existing.is_none_or(|row| {
                        row.get("issuer").and_then(Value::as_str) == Some(&actor.id)
                    })
            }
        }
    }

    fn validate_row(&self, key: &str, row: &Row) -> bool {
        !key.is_empty()
            && row.len() == self.fields.len()
            && self.fields.iter().all(|(name, field)| {
                row.get(name).is_some_and(|value| match field {
                    FieldType::String => value.is_string(),
                    FieldType::Integer => safe_integer(value).is_some(),
                    FieldType::Boolean => value.is_boolean(),
                    FieldType::Json => true,
                })
            })
            && (self.write != Write::Issuer
                || row.get("issuer").and_then(Value::as_str).is_some_and(|id| {
                    !id.is_empty() && (!matches!(self.read, Read::Issuer) || actor_key(key, id))
                }))
    }
}

fn actor_key(key: &str, actor: &str) -> bool {
    serde_json::from_str::<Vec<Value>>(key)
        .is_ok_and(|parts| parts.first().and_then(Value::as_str) == Some(actor))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    tables: Tables,
    #[serde(default)]
    initial: Snapshot,
    events: BTreeMap<String, Vec<Value>>,
    #[serde(default, rename = "eventInputs")]
    event_inputs: BTreeMap<String, Value>,
    view: Value,
    #[serde(
        default,
        rename = "viewInputs",
        deserialize_with = "view_inputs::present"
    )]
    view_inputs: Option<ViewInputs>,
}

fn table<'a>(tables: &'a Tables, name: &str) -> Result<&'a Table> {
    tables
        .get(name)
        .ok_or_else(|| invalid(format!("Unknown table `{name}`")))
}

fn validate_snapshot(tables: &Tables, snapshot: &Snapshot, code: &'static str) -> Result<()> {
    for (name, rows) in snapshot {
        let table = tables
            .get(name)
            .ok_or_else(|| failure(code, format!("Unknown table `{name}`")))?;
        for (key, row) in rows {
            if !table.validate_row(key, row) {
                return Err(failure(
                    code,
                    format!("Row does not match schema for `{name}`"),
                ));
            }
        }
    }
    Ok(())
}

/// A verified plan that can be reused across evaluation requests.
pub struct CompiledPlan {
    tables: Tables,
    initial: Snapshot,
    event_inputs: BTreeMap<String, EventFields>,
    events: BTreeMap<String, Vec<Mutation>>,
    view: Expr,
    view_inputs: ViewInputs,
    shared_fields: Vec<usize>,
    timed_events: std::collections::BTreeSet<String>,
}

impl CompiledPlan {
    /// Lowers a plan and checks every branch before dispatch can use it.
    pub fn compile(plan: Value) -> std::result::Result<Self, String> {
        Self::from_source(plan).map_err(|error| error.message)
    }

    /// Reports whether every declared table exposes its rows to each admitted actor.
    pub fn all_rows_visible(&self) -> bool {
        self.tables
            .values()
            .all(|table| matches!(table.read, Read::All))
    }

    /// Checks one stored row against the verified relation schema.
    pub fn valid_stored_row(&self, relation: &str, key: &str, row: &Map<String, Value>) -> bool {
        self.tables
            .get(relation)
            .is_some_and(|table| table.validate_row(key, row))
    }

    /// Evaluates a request that omits the already installed plan.
    pub fn evaluate(&self, request: Value) -> Value {
        message(
            self.prepare(request)
                .and_then(|request| self.execute(request)),
        )
    }

    fn prepare(&self, request: Value) -> Result<Request> {
        serde_json::from_value(request)
            .map_err(|error| failure("invalid_request", error.to_string()))
    }

    fn from_source(source: Value) -> Result<Self> {
        fn reads_clock(value: &Value, include_day: bool) -> bool {
            match value {
                Value::Object(object) => {
                    let op = object.get("$").and_then(Value::as_str);
                    op == Some("time")
                        || include_day && op == Some("utcDay")
                        || object.values().any(|value| reads_clock(value, include_day))
                }
                Value::Array(values) => values.iter().any(|value| reads_clock(value, include_day)),
                _ => false,
            }
        }
        if reads_clock(&source["view"], false) {
            return Err(invalid(
                "Admission time is available only in events".to_owned(),
            ));
        }
        let timed_events = source["events"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, instructions)| reads_clock(instructions, true))
            .map(|(name, _)| name.clone())
            .collect();

        let Plan {
            tables,
            initial,
            events: event_sources,
            event_inputs: input_sources,
            view,
            view_inputs: declared_inputs,
        } = serde_json::from_value(source).map_err(|error| invalid(error.to_string()))?;
        for (name, schema) in &tables {
            if name.is_empty()
                || schema.fields.contains_key("$key")
                || (matches!(schema.read, Read::SelfOnly) && schema.write != Write::SelfOnly)
                || (matches!(schema.read, Read::Issuer) && schema.write != Write::Issuer)
                || (schema.write == Write::Issuer
                    && !matches!(schema.fields.get("issuer"), Some(FieldType::String)))
            {
                return Err(invalid(format!("Invalid schema for `{name}`")));
            }
        }
        for (name, table) in &tables {
            if table.append_order
                && (!matches!(table.read, Read::All)
                    || table.write == Write::SelfOnly
                    || !matches!(table.fields.get(APPEND_ORDER), Some(FieldType::Integer))
                    || initial.get(name).is_some_and(|rows| !rows.is_empty()))
            {
                return Err(invalid(
                    "An ordered append requires an unseeded public table and an Integer order field",
                ));
            }
        }
        validate_snapshot(&tables, &initial, "invalid_plan")?;
        let view = expression::compile_view(&tables, view)?;
        let view_inputs = ViewInputs::of(&tables, &view);
        if declared_inputs.is_some_and(|declared| declared != view_inputs) {
            return Err(invalid("Declared view inputs do not match verified reads"));
        }
        let shared_fields = match &view {
            Expr::Object(fields) => fields
                .iter()
                .enumerate()
                .filter_map(|(index, (_, expr))| {
                    let inputs = ViewInputs::of(&tables, expr);
                    (!inputs.viewer && !inputs.request).then_some(index)
                })
                .collect(),
            _ => Vec::new(),
        };
        let mut event_inputs = BTreeMap::new();
        for (name, value) in input_sources {
            if !event_sources.contains_key(&name) {
                return Err(invalid("Event input shape has no declared handler"));
            }
            event_inputs.insert(name, event_inputs::compile_fields(&value)?);
        }
        let public = tables.values().all(|table| matches!(table.read, Read::All));
        let mut events = BTreeMap::new();
        for (event, mutations) in event_sources {
            let steps = compile_steps(
                &tables,
                &mutations,
                public,
                0,
                None,
                true,
                InputScope {
                    fields: event_inputs.get(&event),
                    ..InputScope::default()
                },
            )?;
            events.insert(event, steps);
        }
        Ok(Self {
            tables,
            initial,
            events,
            event_inputs,
            view,
            shared_fields,
            view_inputs,
            timed_events,
        })
    }
}

struct Mutation {
    condition: Option<Expr>,
    operation: Instruction,
}

enum Instruction {
    EachInput {
        source: event_inputs::Access,
        steps: Vec<Mutation>,
    },
    Each {
        table: String,
        steps: Vec<Mutation>,
    },
    Capture(Expr),
    Draw,
    Schedule {
        sink: ScheduledSink,
        site: String,
        payload: Expr,
        #[cfg(feature = "typed-effects")]
        response: Option<Value>,
    },
    Put {
        table: String,
        key: Expr,
        fields: Vec<(String, Expr)>,
        allocation_site: Option<String>,
    },
    Delete {
        table: String,
        key: Expr,
    },
    If {
        test: Expr,
        then_steps: Vec<Mutation>,
        else_steps: Vec<Mutation>,
    },
    Require {
        test: Expr,
        reason: Option<String>,
    },
}

fn has_random_draw(steps: &[Mutation]) -> bool {
    steps.iter().any(|step| match &step.operation {
        Instruction::Draw => true,
        Instruction::If {
            then_steps,
            else_steps,
            ..
        } => has_random_draw(then_steps) || has_random_draw(else_steps),
        _ => false,
    })
}

fn compile_steps(
    tables: &Tables,
    steps: &[Value],
    allow_schedule: bool,
    mut locals: usize,
    item: Option<(&str, usize)>,
    outer: bool,
    inputs: InputScope<'_>,
) -> Result<Vec<Mutation>> {
    use expression::{array, field, record, string, verify_keys};

    let mut can_schedule = allow_schedule;
    let mut can_iterate = outer
        && steps.iter().all(|step| {
            matches!(
                step["op"].as_str(),
                Some("require" | "capture" | "each" | "eachInput")
            )
        });
    let mut compiled = Vec::new();
    for step in steps {
        let object = record(step)?;
        let compile = |expression| {
            let result = compile_expr(tables, expression, locals, item.is_some(), inputs)?;
            if let Some((name, first_slot)) = item
                && !result.iteration_scalar(&tables[name], first_slot)
            {
                return Err(invalid(
                    "Loop expressions must use scalar input or captured row fields",
                ));
            }
            Ok(result)
        };
        let operand = |name| compile(field(object, name)?);
        let operation = match string(object, "op")? {
            "eachInput" => {
                verify_keys(object, &["op", "source", "steps"])?;
                let Expr::Input {
                    access: source,
                    presence: false,
                } = operand("source")?
                else {
                    return Err(invalid("Iterate a declared event array"));
                };
                let Some((Shape::Array(element), true)) = source.shape(InputScope {
                    item: None,
                    ..inputs
                }) else {
                    return Err(invalid("Iterate a required event array"));
                };
                let steps = array(object, "steps")?;
                if !can_iterate || steps.len() > 32 {
                    return Err(invalid("Use one bounded event-array loop per handler"));
                }
                can_iterate = false;
                let inner = InputScope {
                    fields: inputs.fields,
                    item: Some(element),
                    ..InputScope::default()
                };
                let body = compile_steps(tables, steps, false, locals, None, false, inner)?;
                let Some((write, setup)) = body.split_last() else {
                    return Err(invalid("An input loop must end in an existing-row update"));
                };
                if !setup.iter().all(|op| {
                    matches!(
                        op.operation,
                        Instruction::Require { .. } | Instruction::Capture(_)
                    )
                }) {
                    return Err(invalid(
                        "An input loop allows only checks and locals before its row update",
                    ));
                }
                let Instruction::Put {
                    table: name,
                    key:
                        Expr::Input {
                            access,
                            presence: false,
                        },
                    ..
                } = &write.operation
                else {
                    return Err(invalid(
                        "Target the update by a String key from the current element",
                    ));
                };
                let valid = |expr: &Expr| expr.bounded_input_scalar(Some(name));
                if !body.iter().all(|step| {
                    step.condition.as_ref().is_none_or(valid)
                        && match &step.operation {
                            Instruction::Require { test, .. } | Instruction::Capture(test) => {
                                valid(test)
                            }
                            Instruction::Put { fields, .. } => {
                                fields.iter().all(|(_, value)| valid(value))
                            }
                            _ => false,
                        }
                }) {
                    return Err(invalid(
                        "Use scalar expressions and indexed reads of the updated relation",
                    ));
                }
                let schema = table(tables, name)?;
                if !access.reads_item()
                    || !matches!(
                        access.shape(inner),
                        Some((
                            Shape::Scalar {
                                kind: FieldType::String,
                                nullable: false
                            },
                            true
                        ))
                    )
                    || !matches!(schema.read, Read::All)
                    || !matches!(schema.write, Write::Writer | Write::Owner)
                    || schema
                        .fields
                        .values()
                        .any(|field| matches!(field, FieldType::Json))
                {
                    return Err(invalid(
                        "Update a public scalar relation by the current element's required String key",
                    ));
                }
                Instruction::EachInput {
                    source,
                    steps: body,
                }
            }
            "each" => {
                verify_keys(object, &["op", "table", "steps"])?;
                let name = string(object, "table")?;
                let relation = table(tables, name)?;
                if !can_iterate
                    || !matches!(relation.read, Read::All)
                    || !matches!(relation.write, Write::Owner | Write::Writer)
                    || relation.fields.contains_key("$key")
                    || relation
                        .fields
                        .values()
                        .any(|field| matches!(field, FieldType::Json))
                {
                    return Err(invalid(
                        "Iterate one complete public scalar relation per handler",
                    ));
                }
                can_iterate = false;
                let body = compile_steps(
                    tables,
                    array(object, "steps")?,
                    false,
                    locals,
                    Some((name, locals)),
                    false,
                    inputs,
                )?;
                let mut budget = 32;
                if count_loop_writes(&body, name, &mut budget) != Some(1) {
                    return Err(invalid(
                        "Loop body needs one current-row write site within 32 steps",
                    ));
                }
                Instruction::Each {
                    table: name.to_owned(),
                    steps: body,
                }
            }
            "capture" => {
                verify_keys(object, &["op", "value"])?;
                if locals == MAX_HANDLER_LOCALS {
                    return Err(invalid("Too many handler locals"));
                }
                if step["value"]["$"] == "random" {
                    verify_keys(record(&step["value"])?, &["$"])?;
                    if item.is_some() || inputs.item.is_some() {
                        return Err(invalid(
                            "Random draws are unavailable in collection iteration",
                        ));
                    }
                    locals += 1;
                    compiled.push(Mutation {
                        condition: None,
                        operation: Instruction::Draw,
                    });
                    continue;
                }
                let initial = operand("value")?;
                if matches!(&initial, Expr::Array(items) if items.len() > event_inputs::MAX_ARRAY) {
                    return Err(invalid("Handler array exceeds the element bound"));
                }
                locals += 1;
                compiled.push(Mutation {
                    condition: None,
                    operation: Instruction::Capture(initial),
                });
                continue;
            }
            "schedule" => {
                verify_keys(
                    object,
                    &[
                        "op",
                        "sink",
                        "site",
                        "payload",
                        #[cfg(feature = "typed-effects")]
                        "response",
                    ],
                )?;
                let sink = string(object, "sink")?;
                let site = string(object, "site")?;
                #[cfg(feature = "typed-effects")]
                let response = object.get("response").filter(|value| !value.is_null());
                if !can_schedule || !valid_site(site) {
                    return Err(invalid(
                        "Scheduled effects require a single public handler site",
                    ));
                }
                let sink = match sink {
                    "loopback" => ScheduledSink::Loopback,
                    "loopback-record" => ScheduledSink::LoopbackRecord,
                    #[cfg(feature = "typed-effects")]
                    "loopback-typed-record" => ScheduledSink::LoopbackTypedRecord,
                    "loopback-tool" => ScheduledSink::LoopbackTool,
                    "loopback-embedding" => ScheduledSink::LoopbackEmbedding,
                    _ => return Err(invalid("Unknown scheduled sink")),
                };
                #[cfg(feature = "typed-effects")]
                if match response {
                    Some(fields) => {
                        !matches!(sink, ScheduledSink::LoopbackTypedRecord)
                            || response_fields(fields).is_none()
                    }
                    None => matches!(sink, ScheduledSink::LoopbackTypedRecord),
                } {
                    return Err(invalid("Invalid scheduled response contract"));
                }
                let payload = operand("payload")?;
                if !payload.is_explicit_effect_text() {
                    return Err(invalid(
                        "Scheduled effect text must be explicit handler input",
                    ));
                }
                can_schedule = false;
                Instruction::Schedule {
                    sink,
                    site: site.to_owned(),
                    payload,
                    #[cfg(feature = "typed-effects")]
                    response: response.cloned(),
                }
            }
            "put" => {
                verify_keys(
                    object,
                    &[
                        "op",
                        "table",
                        "key",
                        "fields",
                        "when",
                        "caseSite",
                        "allocationSite",
                    ],
                )?;
                if let Some(site) = object.get("caseSite")
                    && !site
                        .as_str()
                        .is_some_and(|s| !s.is_empty() && s.len() <= 1024)
                {
                    return Err(invalid("Invalid switch write site"));
                }
                let name = string(object, "table")?;
                let schema = table(tables, name)?;
                let allocation_site = object
                    .get("allocationSite")
                    .map(|site| {
                        site.as_str()
                            .filter(|site| valid_site(site))
                            .map(str::to_owned)
                            .ok_or_else(|| invalid("Invalid allocation site"))
                    })
                    .transpose()?;
                let key = operand("key")?;
                if schema.append_order != allocation_site.is_some()
                    || allocation_site.is_some()
                        && (item.is_some()
                            || !matches!(schema.read, Read::All)
                            || schema.write == Write::SelfOnly
                            || !matches!(schema.fields.get(APPEND_ORDER), Some(FieldType::Integer))
                            || !matches!(key, Expr::EventId))
                {
                    return Err(invalid("An ordered append requires a fresh locked site"));
                }
                let mut fields = Vec::new();
                for (field, value) in record(field(object, "fields")?)? {
                    if !schema.fields.contains_key(field)
                        || (field == "issuer" && schema.write == Write::Issuer)
                        || (schema.append_order && field == APPEND_ORDER)
                    {
                        return Err(invalid(format!("Unwritable field `{field}` in `{name}`")));
                    }
                    fields.push((field.clone(), compile(value)?));
                }
                Instruction::Put {
                    table: name.to_owned(),
                    key,
                    fields,
                    allocation_site,
                }
            }
            "delete" => {
                verify_keys(object, &["op", "table", "key", "when"])?;
                let name = string(object, "table")?;
                table(tables, name)?;
                Instruction::Delete {
                    table: name.to_owned(),
                    key: operand("key")?,
                }
            }
            "if" => {
                verify_keys(object, &["op", "test", "then", "else", "when"])?;
                let test = operand("test")?;
                let guard = inputs.positive_guard(&test);
                let then_steps = compile_steps(
                    tables,
                    array(object, "then")?,
                    false,
                    locals,
                    item,
                    false,
                    InputScope {
                        variant: guard.as_ref().or(inputs.variant),
                        ..inputs
                    },
                )?;
                Instruction::If {
                    test,
                    then_steps,
                    else_steps: compile_steps(
                        tables,
                        array(object, "else")?,
                        false,
                        locals,
                        item,
                        false,
                        inputs,
                    )?,
                }
            }
            "require" => {
                verify_keys(object, &["op", "test", "when", "reason"])?;
                let reason = object
                    .get("reason")
                    .map(|value| {
                        value
                            .as_str()
                            .filter(|text| !text.is_empty() && text.len() <= 512)
                            .map(str::to_owned)
                            .ok_or_else(|| invalid("Invalid literal refusal reason"))
                    })
                    .transpose()?;
                Instruction::Require {
                    test: operand("test")?,
                    reason,
                }
            }
            _ => return Err(invalid("Unknown mutation operation")),
        };
        compiled.push(Mutation {
            condition: object
                .get("when")
                .filter(|value| !value.is_null())
                .map(compile)
                .transpose()?,
            operation,
        });
    }
    Ok(compiled)
}

fn count_loop_writes(steps: &[Mutation], relation: &str, budget: &mut usize) -> Option<usize> {
    let mut writes = 0;
    for step in steps {
        *budget = budget.checked_sub(1)?;
        writes += match &step.operation {
            Instruction::Put { table, key, .. } | Instruction::Delete { table, key }
                if table == relation && matches!(key, Expr::Item(field) if field == "$key") =>
            {
                1
            }
            Instruction::If {
                then_steps,
                else_steps,
                ..
            } => count_loop_writes(then_steps, relation, budget)?
                .max(count_loop_writes(else_steps, relation, budget)?),
            Instruction::Require { .. } | Instruction::Capture(_) => 0,
            _ => return None,
        };
    }
    Some(writes)
}

/// A public fixture intent emitted by one verified handler site.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduledEffect {
    #[serde(default, skip_serializing_if = "ScheduledSink::is_text")]
    pub sink: ScheduledSink,
    pub site: String,
    pub payload: String,
    #[cfg(feature = "typed-effects")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response: Option<Value>,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ScheduledSink {
    #[default]
    Loopback,
    LoopbackRecord,
    #[cfg(feature = "typed-effects")]
    LoopbackTypedRecord,
    LoopbackTool,
    LoopbackEmbedding,
}

/// Validates the bounded flat response contract shared by native and portable plans.
#[cfg(feature = "typed-effects")]
pub fn response_fields(value: &Value) -> Option<&Map<String, Value>> {
    let fields = value.as_object()?;
    ((1..=16).contains(&fields.len())
        && fields.iter().all(|(name, field)| {
            let mut bytes = name.bytes();
            name.len() <= 64
                && bytes.next().is_some_and(|byte| byte.is_ascii_alphabetic())
                && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
                && !matches!(name.as_str(), "constructor" | "prototype")
                && matches!(field.as_str(), Some("string" | "number" | "boolean"))
        }))
    .then_some(fields)
}

impl ScheduledSink {
    fn is_text(&self) -> bool {
        matches!(self, Self::Loopback)
    }
}

/// The trusted host's stable event identity and admission context.
pub struct EventStamp<'a> {
    pub allocation: &'a str,
    pub time: Option<i64>,
    pub random_seed: Option<u64>,
}

struct EventInputs<'a> {
    plan: &'a CompiledPlan,
    actor: &'a Actor,
    args: &'a Row,
    id: Option<&'a str>,
    time: Option<i64>,
    source: Option<&'a dyn RowSource>,
    fold_fuel: &'a Cell<u64>,
    allocations: &'a Row,
    random: Cell<Option<u64>>,
}

fn next_random(random: &Cell<Option<u64>>) -> Result<f64> {
    // SplitMix64 with the high 53 bits mapped exactly to binary64 [0, 1).
    let seed = random.get().ok_or_else(|| {
        failure(
            "invalid_request",
            "A random handler requires an admitted seed",
        )
    })?;
    let state = seed.wrapping_add(0x9e3779b97f4a7c15);
    random.set(Some(state));
    let mixed = (state ^ (state >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    let mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d049bb133111eb);
    Ok(((mixed ^ (mixed >> 31)) >> 11) as f64 * (1.0 / 9007199254740992.0))
}

fn parse_random_seed(seed: String) -> Result<u64> {
    let invalid = || {
        failure(
            "invalid_request",
            "An admitted seed is 16 lower-case hex digits",
        )
    };
    if seed.len() != 16 {
        return Err(invalid());
    }
    seed.bytes().try_fold(0, |value, byte| {
        let digit = match byte {
            b'0'..=b'9' => byte - b'0',
            b'a'..=b'f' => byte - b'a' + 10,
            _ => return Err(invalid()),
        };
        Ok((value << 4) | u64::from(digit))
    })
}

impl EventInputs<'_> {
    fn created(&self, site: &str) -> Result<String> {
        // A verified append site runs at most once per event; iteration
        // cannot contain allocation. Its ordinal within that site is zero.
        let id = if let Some(source) = self.source {
            source
                .mint_created(site, 0)
                .map_err(|error| failure("store_read_failed", error))?
        } else {
            self.allocations
                .get(site)
                .and_then(Value::as_str)
                .map(str::to_owned)
        };
        id.filter(|key| !key.is_empty())
            .ok_or_else(|| failure("invalid_value", "A fresh write requires a host allocation"))
    }
}

impl Mutation {
    fn apply(
        &self,
        inputs: &EventInputs<'_>,
        snapshot: &mut Snapshot,
        touched: &mut TouchedRows,
        scheduled: &mut Option<ScheduledEffect>,
        locals: &mut Vec<LocalValue>,
        item: Option<(&Value, Option<&Row>)>,
    ) -> Result<()> {
        let plan = inputs.plan;
        let actor = inputs.actor;
        let context = Context {
            plan,
            actor,
            snapshot,
            args: inputs.args,
            id: inputs.id,
            time: inputs.time,
            item: item.map(|(projected, _)| projected),
            callback: None,
            base: inputs.source.map(|s| (s, &*touched)),
            fold_fuel: Some(inputs.fold_fuel),
            locals,
        };
        if let Some(condition) = &self.condition
            && !boolean(&eval(&context, condition)?)?
        {
            return Ok(());
        }
        let (name, key, fields, allocation) = match &self.operation {
            Instruction::EachInput { source, steps } => {
                let members = source
                    .read(inputs.args, None, None)
                    .and_then(Value::as_array)
                    .ok_or_else(|| failure("invalid_args", "Expected a validated event array"))?;
                let outer = locals.len();
                for member in members {
                    for step in steps {
                        step.apply(
                            inputs,
                            snapshot,
                            touched,
                            scheduled,
                            locals,
                            Some((member, None)),
                        )?;
                    }
                    locals.truncate(outer);
                }
                return Ok(());
            }
            Instruction::Each { table, steps } => {
                let rows = context.iteration_rows(table)?;
                let outer = locals.len();
                let mut output_bytes = 0_usize;
                for (key, before) in rows {
                    let mut projected = before.clone();
                    projected.insert("$key".to_owned(), Value::String(key.clone()));
                    let item = Value::Object(projected);
                    let prior_writes = touched.len();
                    for step in steps {
                        step.apply(
                            inputs,
                            snapshot,
                            touched,
                            scheduled,
                            locals,
                            Some((&item, Some(&before))),
                        )?;
                    }
                    if touched.len() != prior_writes
                        && let Some(row) = snapshot.get(table).and_then(|rows| rows.get(&key))
                    {
                        output_bytes = output_bytes.saturating_add(iteration_row_bytes(&key, row));
                        if output_bytes > row_source::ITERATION_BYTES {
                            return Err(refused("Rows exceed the handler iteration output budget"));
                        }
                    }
                    locals.truncate(outer);
                }
                return Ok(());
            }
            Instruction::Draw => {
                locals.push(LocalValue::Number(next_random(&inputs.random)?));
                return Ok(());
            }
            Instruction::Capture(expression) => {
                let value = capture(&context, expression)?;
                locals.push(value);
                return Ok(());
            }
            Instruction::If {
                test,
                then_steps,
                else_steps,
                ..
            } => {
                let steps = if boolean(&eval(&context, test)?)? {
                    then_steps
                } else {
                    else_steps
                };
                let outer = locals.len();
                for step in steps {
                    step.apply(inputs, snapshot, touched, scheduled, locals, item)?;
                }
                locals.truncate(outer);
                return Ok(());
            }
            Instruction::Schedule {
                sink,
                site,
                payload,
                #[cfg(feature = "typed-effects")]
                response,
            } => {
                let payload = eval(&context, payload)?;
                let payload = payload
                    .as_str()
                    .filter(|text| text.len() <= 32 * 1024)
                    .ok_or_else(|| failure("invalid_value", "Invalid scheduled effect text"))?;
                *scheduled = Some(ScheduledEffect {
                    sink: *sink,
                    site: site.clone(),
                    payload: payload.to_owned(),
                    #[cfg(feature = "typed-effects")]
                    response: response.clone(),
                });
                return Ok(());
            }
            Instruction::Require { test, .. } => {
                if !boolean(&eval(&context, test)?)? {
                    return Err(refused("Event precondition failed"));
                }
                return Ok(());
            }
            Instruction::Put {
                table,
                key,
                fields,
                allocation_site,
            } => (table, key, Some(fields), allocation_site.as_deref()),
            Instruction::Delete { table, key, .. } => (table, key, None, None),
        };
        let schema = table(&plan.tables, name)?;
        let key = if let Some(site) = allocation {
            let id = inputs.created(site)?;
            if schema.write == Write::Issuer {
                Value::String(json!([actor.id, id]).to_string())
            } else {
                Value::String(id)
            }
        } else {
            eval(&context, key)?
        };
        let key = key
            .as_str()
            .filter(|key| !key.is_empty())
            .ok_or_else(|| failure("invalid_value", "A row key must be a nonempty string"))?;
        let address = (name.clone(), key.to_owned());
        let first_write = !touched.contains_key(&address);
        // The verifier limits an iteration write to its captured existing row,
        // once per path, so its before-image is still the row seen at loop entry.
        let stored = if let Some((_, Some(before))) = item {
            Some(std::borrow::Cow::Borrowed(before))
        } else {
            context.row(name, key)?
        };
        let existing = stored.as_deref();
        if allocation.is_some() && (existing.is_some() || !first_write) {
            return Err(refused("A fresh identity already belongs to a row"));
        }
        if matches!(item, Some((_, None)))
            && !existing.is_some_and(|row| schema.allows_read(actor, key, row))
        {
            return Err(refused("The input row is unavailable"));
        }
        if !schema.allows_write(actor, key, existing) {
            return Err(refused("Actor may not write this row"));
        }
        let row = if let Some(fields) = fields {
            let mut row = existing.cloned().unwrap_or_default();
            if schema.write == Write::Issuer {
                row.insert("issuer".to_owned(), json!(actor.id));
            }
            for (name, value) in fields {
                row.insert(name.clone(), eval(&context, value)?);
            }
            if allocation.is_some() {
                let order = context.append_position(name)? + 1;
                row.insert(APPEND_ORDER.into(), Value::from(order));
            }
            if !schema.validate_row(key, &row) {
                return Err(failure(
                    "invalid_value",
                    format!("Row does not match schema for `{name}`"),
                ));
            }
            Some(row)
        } else {
            None
        };
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(source) = inputs.source {
            source.trace_write(name, key);
        }
        if !same_row(existing, row.as_ref()) {
            if first_write {
                let previous = existing.cloned();
                touched.insert(address, previous);
            }
            set_row(snapshot, name, key, row);
        }
        Ok(())
    }
}

#[derive(Serialize)]
struct Patch {
    table: String,
    key: String,
    row: Option<Row>,
}

fn set_row(snapshot: &mut Snapshot, table: &str, key: &str, row: Option<Row>) {
    let rows = snapshot.entry(table.to_owned()).or_default();
    match row {
        Some(row) => {
            rows.insert(key.to_owned(), row);
        }
        None => {
            rows.remove(key);
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Operation {
    Read,
    Event,
    Initialize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    op: Operation,
    #[serde(default)]
    snapshot: Snapshot,
    actor: Actor,
    event: Option<String>,
    id: Option<String>,
    time: Option<i64>,
    #[serde(rename = "randomSeed")]
    random_seed: Option<String>,
    #[serde(default)]
    args: Row,
    #[serde(default)]
    allocations: Row,
}

#[derive(Clone)]
enum LocalValue {
    Json(Value),
    Number(f64),
    Text(commonfabric_core_oplib::text::Text),
    Array(LocalArray),
}

/// Ordinary arrays retain their compact JSON values. An extended piece
/// moves the array to storage that also carries unpaired UTF-16.
#[derive(Clone)]
enum LocalArray {
    Json(Vec<Value>),
    Extended(Vec<LocalValue>),
}

impl LocalArray {
    fn new(capacity: usize) -> Self {
        Self::Json(Vec::with_capacity(capacity))
    }

    fn len(&self) -> usize {
        match self {
            Self::Json(items) => items.len(),
            Self::Extended(items) => items.len(),
        }
    }

    fn push(&mut self, value: LocalValue) {
        match (self, value) {
            (Self::Json(items), LocalValue::Json(value)) => items.push(value),
            (Self::Extended(items), value) => items.push(value),
            (array @ Self::Json(_), value) => {
                let Self::Json(items) = std::mem::replace(array, Self::Json(Vec::new())) else {
                    unreachable!("ordinary array");
                };
                let mut extended = Vec::with_capacity(items.capacity().max(items.len() + 1));
                extended.extend(items.into_iter().map(LocalValue::Json));
                extended.push(value);
                *array = Self::Extended(extended);
            }
        }
    }
}

impl LocalValue {
    fn as_json(&self) -> Option<&Value> {
        match self {
            Self::Json(value) => Some(value),
            Self::Number(_) | Self::Text(_) | Self::Array(_) => None,
        }
    }
}

struct Context<'a> {
    plan: &'a CompiledPlan,
    actor: &'a Actor,
    snapshot: &'a Snapshot,
    args: &'a Row,
    id: Option<&'a str>,
    time: Option<i64>,
    item: Option<&'a Value>,
    callback: Option<&'a event_inputs::Callback<'a, expression::LocalRef<'a>>>,
    base: Option<(&'a dyn RowSource, &'a TouchedRows)>,
    fold_fuel: Option<&'a Cell<u64>>,
    locals: &'a [LocalValue],
}

impl CompiledPlan {
    fn execute(&self, request: Request) -> Result<Value> {
        let Request {
            op,
            mut snapshot,
            actor,
            event,
            args,
            id,
            time,
            random_seed,
            allocations,
        } = request;
        if actor.id.is_empty() {
            return Err(failure("invalid_request", "Missing actor identity"));
        }
        let id = id.as_deref().filter(|id| !id.is_empty());
        validate_snapshot(&self.tables, &snapshot, "invalid_snapshot")?;
        let mut touched = TouchedRows::new();
        let mut scheduled = None;
        match op {
            Operation::Initialize => {
                if actor.role != Role::Owner || snapshot.values().any(|rows| !rows.is_empty()) {
                    return Err(refused("Initialization requires an owner and empty state"));
                }
                for (table, rows) in &self.initial {
                    for (key, row) in rows {
                        touched.insert((table.clone(), key.clone()), None);
                        set_row(&mut snapshot, table, key, Some(row.clone()));
                    }
                }
            }
            Operation::Event => {
                let seed = random_seed.map(parse_random_seed).transpose()?;
                if seed.is_none()
                    && event
                        .as_deref()
                        .is_some_and(|event| self.event_uses_random_seed(event))
                {
                    return Err(failure(
                        "invalid_request",
                        "A random handler requires an admitted seed",
                    ));
                }
                self.run_steps(
                    &EventInputs {
                        plan: self,
                        actor: &actor,
                        args: &args,
                        id,
                        time,
                        source: None,
                        allocations: &allocations,
                        random: Cell::new(seed),
                        fold_fuel: &Cell::new(NUMBER_FOLD_FUEL),
                    },
                    event.as_deref(),
                    &mut snapshot,
                    &mut touched,
                    &mut scheduled,
                )?;
            }
            Operation::Read => {}
        }
        let context = Context {
            plan: self,
            actor: &actor,
            snapshot: &snapshot,
            args: &args,
            id,
            time,
            item: None,
            callback: None,
            base: None,
            fold_fuel: None,
            locals: &[],
        };
        let view = evaluate_view(&context, &self.view, None)?;
        let patches = patches(&snapshot, touched);
        for (name, table) in &self.tables {
            let rows = snapshot.entry(name.clone()).or_default();
            rows.retain(|key, row| table.allows_read(&actor, key, row));
        }
        Ok(with_scheduled(
            json!({ "ok": true, "view": view, "patches": patches, "snapshot": snapshot }),
            scheduled,
        ))
    }
}

fn same_row(left: Option<&Row>, right: Option<&Row>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => commonfabric_core_oplib::value::same_record(left, right),
        (None, None) => true,
        _ => false,
    }
}

fn patches(snapshot: &Snapshot, touched: TouchedRows) -> Vec<Patch> {
    touched
        .into_iter()
        .filter_map(|((table, key), previous)| {
            let current = snapshot.get(&table).and_then(|rows| rows.get(&key));
            (!same_row(previous.as_ref(), current)).then(|| Patch {
                table,
                key,
                row: current.cloned(),
            })
        })
        .collect()
}

impl CompiledPlan {
    fn run_steps(
        &self,
        inputs: &EventInputs<'_>,
        event: Option<&str>,
        snapshot: &mut Snapshot,
        touched: &mut TouchedRows,
        scheduled: &mut Option<ScheduledEffect>,
    ) -> Result<()> {
        if inputs.actor.role == Role::Reader {
            return Err(refused("Actor may not dispatch events"));
        }
        let steps = event
            .and_then(|event| self.events.get(event))
            .ok_or_else(|| failure("unknown_event", "Unknown event"))?;
        if let Some(fields) = event.and_then(|name| self.event_inputs.get(name)) {
            event_inputs::validate(fields, inputs.args)?;
        }
        let mut locals = Vec::new();
        for (index, step) in steps.iter().enumerate() {
            if let Err(mut error) =
                step.apply(inputs, snapshot, touched, scheduled, &mut locals, None)
            {
                if error.code == "refused" && steps[..=index].iter().all(|earlier| {
                    earlier.condition.is_none()
                        && matches!(&earlier.operation, Instruction::Require { test, .. } if test.only_request_scalars())
                }) {
                    // This prefix depends only on arguments already supplied by the caller.
                    if let Instruction::Require { reason: Some(reason), .. } = &step.operation {
                        error.message.clone_from(reason);
                    }
                    error.request_site = Some(index);
                }
                return Err(error);
            }
        }
        Ok(())
    }

    /// Reports whether browser prediction must defer an effectful plan to its host.
    pub fn has_scheduled_effects(&self) -> bool {
        self.events
            .values()
            .flatten()
            .any(|step| matches!(step.operation, Instruction::Schedule { .. }))
    }

    /// Shows whether event execution needs identities supplied by the host.
    pub fn needs_host_allocations(&self) -> bool {
        self.tables.values().any(|table| table.append_order)
    }

    /// Checks that a configured local tool exports an ordinary non-effect verb.
    pub fn has_local_tool_verb(&self, event: &str) -> bool {
        self.events.get(event).is_some_and(|steps| {
            steps
                .iter()
                .all(|step| !matches!(step.operation, Instruction::Schedule { .. }))
        })
    }

    /// Reports verified whole-relation or event-array iteration in this handler.
    pub fn event_uses_iteration(&self, event: &str) -> bool {
        self.events.get(event).is_some_and(|steps| {
            steps.iter().any(|step| {
                matches!(
                    step.operation,
                    Instruction::Each { .. } | Instruction::EachInput { .. }
                )
            })
        })
    }

    /// Reports whether running this handler can read the recorded host time.
    pub fn event_uses_admission_time(&self, event: &str) -> bool {
        self.timed_events.contains(event)
    }

    /// Reports whether any handler reads host-admitted randomness.
    pub fn needs_random_seed(&self) -> bool {
        self.events.values().any(|steps| has_random_draw(steps))
    }

    /// Reports whether this handler reads host-admitted randomness.
    pub fn event_uses_random_seed(&self, event: &str) -> bool {
        self.events
            .get(event)
            .is_some_and(|steps| has_random_draw(steps))
    }

    /// Runs a handler on one stable host transaction and returns its net writes.
    /// View evaluation is a separate read and cannot change an event's verdict.
    pub fn event_on(
        &self,
        source: &dyn RowSource,
        actor_id: &str,
        role: &str,
        event: &str,
        args: &Row,
        stamp: EventStamp<'_>,
    ) -> Value {
        self.event_on_traced(source, actor_id, role, event, args, stamp)
            .0
    }

    /// The optional site describes a failed guard reached using request scalars alone.
    /// The caller keeps the site outside its ordinary event reply.
    pub fn event_on_traced(
        &self,
        source: &dyn RowSource,
        actor_id: &str,
        role: &str,
        event: &str,
        args: &Row,
        stamp: EventStamp<'_>,
    ) -> (Value, Option<usize>) {
        let result = (|| {
            let role = prepared_view::parse_role(role)
                .ok_or_else(|| failure("invalid_request", "Unknown actor role"))?;
            if actor_id.is_empty() || stamp.allocation.is_empty() {
                return Err(failure("invalid_request", "Missing event identity"));
            }
            if stamp.random_seed.is_none() && self.event_uses_random_seed(event) {
                return Err(failure(
                    "invalid_request",
                    "A random handler requires an admitted seed",
                ));
            }
            let actor = Actor {
                id: actor_id.to_owned(),
                role,
            };
            let mut snapshot = Snapshot::new();
            let mut touched = TouchedRows::new();
            let mut scheduled = None;
            self.run_steps(
                &EventInputs {
                    plan: self,
                    actor: &actor,
                    args,
                    id: Some(stamp.allocation),
                    time: stamp.time,
                    random: Cell::new(stamp.random_seed),
                    source: Some(source),
                    allocations: &Row::new(),
                    fold_fuel: &Cell::new(NUMBER_FOLD_FUEL),
                },
                Some(event),
                &mut snapshot,
                &mut touched,
                &mut scheduled,
            )?;
            Ok(with_scheduled(
                json!({"ok":true,"patches":patches(&snapshot,touched)}),
                scheduled,
            ))
        })();
        let site = result.as_ref().err().and_then(|error| error.request_site);
        (message(result), site)
    }
}
fn with_scheduled(mut reply: Value, scheduled: Option<ScheduledEffect>) -> Value {
    if let Some(intent) = scheduled {
        reply["scheduledEffect"] = json!(intent);
    }
    reply
}

fn capture(context: &Context, expression: &Expr) -> Result<LocalValue> {
    if let Expr::If { test, yes, no } = expression {
        return capture(
            context,
            if boolean(&eval(context, test)?)? {
                yes
            } else {
                no
            },
        );
    }
    let mut remaining = None;
    let mut debit = |value: &LocalValue| {
        let bytes = value.retained_text_bytes();
        if bytes > 0 {
            let remaining = remaining.get_or_insert_with(|| {
                let retained = context
                    .locals
                    .iter()
                    .map(LocalValue::retained_text_bytes)
                    .sum::<usize>();
                commonfabric_core_oplib::collections::MAX_VALUE_BYTES - retained
            });
            *remaining = remaining
                .checked_sub(bytes)
                .ok_or_else(|| failure("invalid_value", "Handler local storage limit exceeded"))?;
        }
        Ok(())
    };
    if let Expr::Array(items) = expression {
        let mut complete = LocalArray::new(items.len());
        for item in items {
            let value = expression::number_json(expression::eval_local(context, item)?)?;
            if !value.is_scalar() {
                return Err(failure(
                    "invalid_value",
                    "Handler arrays require dense scalar values",
                ));
            }
            debit(&value)?;
            complete.push(value);
        }
        return Ok(LocalValue::Array(complete));
    }
    let value = expression::eval_local(context, expression)?;
    if value
        .as_json()
        .is_some_and(|value| value.is_object() || value.is_array())
    {
        return Err(failure(
            "invalid_value",
            "Handler locals require a scalar value",
        ));
    }
    debit(&value)?;
    Ok(value)
}

impl LocalValue {
    fn retained_text_bytes(&self) -> usize {
        match self {
            Self::Json(value) => local_text_bytes(value),
            Self::Number(_) => 0,
            Self::Text(value) => value.index_key().len(),
            Self::Array(LocalArray::Json(values)) => values.iter().map(local_text_bytes).sum(),
            Self::Array(LocalArray::Extended(values)) => {
                values.iter().map(Self::retained_text_bytes).sum()
            }
        }
    }

    fn is_scalar(&self) -> bool {
        match self {
            Self::Json(value) => expression::scalar(value),
            Self::Number(_) | Self::Text(_) => true,
            Self::Array(_) => false,
        }
    }

    fn into_json(self) -> Result<Value> {
        match self {
            Self::Json(value) => Ok(value),
            Self::Number(value) => numbers::project(value),
            Self::Text(value) => std::str::from_utf8(value.index_key())
                .map(Value::from)
                .map_err(|_| {
                    failure(
                        "invalid_value",
                        "Unpaired UTF-16 surrogate at JSON boundary",
                    )
                }),
            Self::Array(LocalArray::Json(values)) => Ok(Value::Array(values)),
            Self::Array(LocalArray::Extended(values)) => values
                .into_iter()
                .map(Self::into_json)
                .collect::<Result<_>>()
                .map(Value::Array),
        }
    }
}

fn local_text_bytes(value: &Value) -> usize {
    if let Some(items) = value.as_array() {
        items.iter().filter_map(Value::as_str).map(str::len).sum()
    } else {
        value.as_str().map_or(0, str::len)
    }
}

fn boolean(value: &Value) -> Result<bool> {
    value
        .as_bool()
        .ok_or_else(|| failure("invalid_value", "Expected a boolean"))
}

fn valid_site(site: &str) -> bool {
    site.len() == 64
        && site
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn safe_integer(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .filter(|value| (-MAX_ROW_INTEGER..=MAX_ROW_INTEGER).contains(value))
}

/// Compiles and evaluates a complete request from a trusted host.
pub fn evaluate(mut request: Value) -> Value {
    let result = (|| {
        let source = request
            .as_object_mut()
            .and_then(|request| request.remove("plan"))
            .ok_or_else(|| failure("invalid_request", "Expected a request with a plan"))?;
        let plan = CompiledPlan::from_source(source)?;
        plan.execute(plan.prepare(request)?)
    })();
    message(result)
}

fn message(result: Result<Value>) -> Value {
    result.unwrap_or_else(|error| json!({ "ok": false, "error": error }))
}

/// Evaluates one JSON request. Failure replies carry no row patches.
pub fn evaluate_json(request: &[u8]) -> Vec<u8> {
    serde_json::from_slice(request)
        .map_or_else(
            |error| message(Err(failure("invalid_request", error.to_string()))),
            evaluate,
        )
        .to_string()
        .into_bytes()
}
