//! Reads the rows sufficient for verified view windows.

use std::collections::BTreeMap;

use commonfabric_core_engine::{EqualityOperand, EqualityWindow, PublicWindow, ReadClass};
use rusqlite::{
    Connection, Row, Statement, StatementStatus, Transaction, params, types::Value as SqlValue,
};
use serde_json::{Map, Value};

use super::{
    hash,
    locked_primitive::{Layout, literal},
    row_storage,
};
use crate::Result;

#[derive(Clone)]
pub(super) struct WindowRead {
    pub(super) output: String,
    relation: String,
    index: Option<String>,
    select: String,
    typed: Option<Layout>,
}

impl WindowRead {
    pub(super) fn compile(
        workload: &str,
        window: PublicWindow,
        typed: Option<&Layout>,
    ) -> Option<Self> {
        if workload.contains('\0') || window.table.contains('\0') {
            return None;
        }
        let source = WindowSource::new(workload, &window.table, typed);
        let WindowSource {
            table,
            body,
            predicate,
            index_keys,
            index_filter,
        } = &source;
        let mut select =
            format!("SELECT row_key,{body} FROM {table} WHERE {predicate} AND scope=?1");
        let mut index = None;
        if let Some(limit) = window.limit {
            let mut terms = Vec::new();
            for (field, descending) in window.order {
                let value = column(typed, &field)?;
                terms.push(format!(
                    "{value} {}",
                    if descending { "DESC" } else { "ASC" }
                ));
            }
            terms.push("row_key ASC".to_owned());
            let order = terms.join(", ");
            let identity = if typed.is_some() {
                format!("{table} {predicate} ORDER BY {order}")
            } else {
                format!("{predicate} ORDER BY {order}")
            };
            let index_name = hash(identity.as_bytes());
            index = Some(format!(
                "CREATE INDEX IF NOT EXISTS window_{index_name} ON {table}({index_keys},{order}){index_filter}"
            ));
            select.push_str(&format!(" ORDER BY {order} LIMIT {limit}"));
        }
        Some(Self {
            relation: window.table,
            output: window.output,
            index,
            select,
            typed: typed.cloned(),
        })
    }

    fn read(&self, row: &Row<'_>) -> Result<Value> {
        decode(&self.typed, row)
    }

    fn read_rows(
        &self,
        statement: &mut Statement<'_>,
        scope: &str,
        rows: &mut Map<String, Value>,
    ) -> Result<usize> {
        let mut cursor = statement.query([scope])?;
        let mut decoded = 0;
        while let Some(row) = cursor.next()? {
            rows.insert(row.get(0)?, self.read(row)?);
            decoded += 1;
        }
        Ok(decoded)
    }

    pub(super) fn install(&self, db: &Connection) -> Result<()> {
        if let Some(sql) = &self.index {
            db.execute(sql, [])?;
        }
        Ok(())
    }
}

pub(super) fn load(tx: &Transaction<'_>, scope: &str, windows: &[WindowRead]) -> Result<Value> {
    let mut tables = BTreeMap::<&str, Map<String, Value>>::new();
    for window in windows {
        let mut stmt = tx.prepare_cached(&window.select)?;
        window.read_rows(
            &mut stmt,
            scope,
            tables.entry(&window.relation).or_default(),
        )?;
    }
    Ok(serde_json::to_value(tables)?)
}

struct WindowSource {
    table: String,
    body: String,
    predicate: String,
    index_keys: &'static str,
    index_filter: String,
}

impl WindowSource {
    fn new(workload: &str, relation: &str, typed: Option<&Layout>) -> Self {
        if let Some(layout) = typed {
            return Self {
                table: layout.table(workload),
                body: layout.columns(),
                predicate: "visibility=0".into(),
                index_keys: "visibility,scope",
                index_filter: String::new(),
            };
        }
        let predicate = format!(
            "workload={} AND relation={}",
            literal(workload),
            literal(relation)
        );
        Self {
            table: "rows".into(),
            body: "body".into(),
            index_filter: format!(" WHERE {predicate}"),
            predicate,
            index_keys: "scope",
        }
    }
}

fn column(typed: Option<&Layout>, field: &str) -> Option<String> {
    if let Some(layout) = typed {
        return layout.order_column(field);
    }
    if field == "$key" {
        return Some("row_key".into());
    }
    if field.is_empty()
        || !field
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_')
    {
        return None;
    }
    Some(format!(r#"json_extract(body,'$."{field}"')"#))
}

fn decode(typed: &Option<Layout>, row: &Row<'_>) -> Result<Value> {
    if let Some(layout) = typed {
        return Ok(Value::Object(layout.read(row, 1)?.decode()?));
    }
    Ok(serde_json::from_str(row_storage::text(row, 1)?)?)
}

#[derive(Clone)]
pub(super) struct EqualityRead {
    window: EqualityWindow,
    range: RangeRead,
}

impl EqualityRead {
    pub(super) fn compile(
        workload: &str,
        window: EqualityWindow,
        typed: Option<&Layout>,
    ) -> Option<Self> {
        let fields: Vec<_> = window
            .filters
            .iter()
            .map(|(field, _)| field.as_str())
            .collect();
        let range = RangeRead::compile_fields(
            workload,
            &window.table,
            &fields,
            &window.order,
            window.audience.clone(),
            window.limit,
            typed,
        )?;
        Some(Self { window, range })
    }

    pub(super) fn install(&self, db: &Connection) -> Result<()> {
        self.range.install(db)
    }
}

/// One verified equality extent over canonical rows.
#[derive(Clone)]
pub(super) struct RangeRead {
    audience: ReadClass,
    index: String,
    select: String,
    count: String,
    bounded: String,
    typed: Option<Layout>,
    bind_blob: Vec<bool>,
}

impl RangeRead {
    pub(super) fn compile(
        workload: &str,
        relation: &str,
        field: &str,
        audience: ReadClass,
        limit: u32,
        typed: Option<&Layout>,
    ) -> Option<Self> {
        Self::compile_fields(workload, relation, &[field], &[], audience, limit, typed)
    }

    fn compile_fields(
        workload: &str,
        relation: &str,
        fields: &[&str],
        ordering: &[(String, bool)],
        audience: ReadClass,
        limit: u32,
        typed: Option<&Layout>,
    ) -> Option<Self> {
        if workload.contains('\0') || relation.contains('\0') {
            return None;
        }
        let WindowSource {
            table,
            body,
            predicate,
            index_keys,
            index_filter,
        } = WindowSource::new(workload, relation, typed);
        let equalities = fields
            .iter()
            .map(|field| column(typed, field))
            .collect::<Option<Vec<_>>>()?;
        let mut order = format!("{index_keys},{}", equalities.join(","));
        let actor_parameter = equalities.len() + 2;
        let admission = match audience {
            ReadClass::Public => String::new(),
            ReadClass::ActorKey => format!(" AND row_key=?{actor_parameter}"),
            ReadClass::Issuer => {
                let issuer = column(typed, "issuer")?;
                if !equalities.contains(&issuer) {
                    order.push_str(&format!(",{issuer}"));
                }
                format!(" AND {issuer}=?{actor_parameter}")
            }
        };
        let mut sort = ordering
            .iter()
            .map(|(field, descending)| {
                let field = column(typed, field)?;
                Some(if *descending {
                    format!("{field} DESC")
                } else {
                    field
                })
            })
            .collect::<Option<Vec<_>>>()?;
        sort.push("row_key".to_owned());
        let sort = sort.join(",");
        order.push(',');
        order.push_str(&sort);
        let index = hash(format!("{table} {predicate} {order}").as_bytes());
        let bind_blob = fields
            .iter()
            .map(|field| {
                typed.is_some_and(|layout| {
                    layout.fields.iter().any(|column| {
                        column.storage == *field
                            && column.kind == super::locked_primitive::Kind::String
                    })
                })
            })
            .collect();
        let mut condition = format!("{predicate} AND scope=?1");
        for (index, column) in equalities.iter().enumerate() {
            use std::fmt::Write as _;
            write!(&mut condition, " AND {column}=?{}", index + 2).ok()?;
        }
        condition.push_str(&admission);
        let from = format!("{table} INDEXED BY equality_{index} WHERE {condition}");
        let select = format!("SELECT row_key,{body} FROM {from} ORDER BY {sort} LIMIT {limit}");
        let count = format!("SELECT count(*) FROM {from}");
        let bounded =
            format!("SELECT row_key,{body} FROM {from} ORDER BY {sort} LIMIT ?{actor_parameter}");
        Some(Self {
            audience,
            index: format!(
                "CREATE INDEX IF NOT EXISTS equality_{index} ON {table}({order}){index_filter}"
            ),
            select,
            count,
            bounded,
            typed: typed.cloned(),
            bind_blob,
        })
    }

    pub(super) fn load(
        &self,
        db: &Connection,
        actor: &str,
        value: &Value,
    ) -> Result<Map<String, Value>> {
        let mut rows = Map::new();
        let mut statement = db.prepare_cached(&self.select)?;
        self.read_rows(&mut statement, "", actor, value, &mut rows)?;
        Ok(rows)
    }

    pub(super) fn install(&self, db: &Connection) -> Result<()> {
        db.execute(&self.index, [])?;
        Ok(())
    }

    fn bind(&self, value: &Value) -> Option<SqlValue> {
        let [blob] = self.bind_blob.as_slice() else {
            return None;
        };
        Self::bind_value(value, *blob)
    }

    fn bind_value(value: &Value, blob: bool) -> Option<SqlValue> {
        Some(match value {
            Value::String(value) if blob => SqlValue::Blob(value.as_bytes().to_vec()),
            Value::String(value) => SqlValue::Text(value.clone()),
            Value::Bool(value) => SqlValue::Integer(i64::from(*value)),
            Value::Number(value) => SqlValue::Integer(value.as_i64()?),
            _ => return None,
        })
    }

    pub(super) fn count_public(
        &self,
        db: &Connection,
        scope: &str,
        value: &Value,
    ) -> Result<Option<usize>> {
        if self.audience != ReadClass::Public {
            return Ok(None);
        }
        let Some(value) = self.bind(value) else {
            return Ok(None);
        };
        let count = db
            .prepare_cached(&self.count)?
            .query_row(params![scope, value], |row| row.get(0))?;
        Ok(Some(count))
    }

    pub(super) fn first_public(
        &self,
        db: &Connection,
        scope: &str,
        value: &Value,
        limit: usize,
    ) -> Result<Option<BTreeMap<String, Map<String, Value>>>> {
        if self.audience != ReadClass::Public {
            return Ok(None);
        }
        let Some(value) = self.bind(value) else {
            return Ok(None);
        };
        let mut statement = db.prepare_cached(&self.bounded)?;
        let mut cursor = statement.query(params![scope, value, limit])?;
        let mut rows = BTreeMap::new();
        while let Some(row) = cursor.next()? {
            let Value::Object(value) = decode(&self.typed, row)? else {
                return Err(crate::Failure::new(
                    500,
                    "An indexed row does not match its schema",
                ));
            };
            rows.insert(row.get(0)?, value);
        }
        Ok(Some(rows))
    }

    fn read_rows(
        &self,
        statement: &mut Statement<'_>,
        scope: &str,
        actor: &str,
        value: &Value,
        output: &mut Map<String, Value>,
    ) -> Result<usize> {
        self.read_bound_rows(statement, scope, actor, std::slice::from_ref(value), output)
    }

    fn read_bound_rows(
        &self,
        statement: &mut Statement<'_>,
        scope: &str,
        actor: &str,
        values: &[Value],
        output: &mut Map<String, Value>,
    ) -> Result<usize> {
        let mut bound = Vec::with_capacity(values.len() + 2);
        bound.push(SqlValue::Text(scope.to_owned()));
        for (value, blob) in values.iter().zip(&self.bind_blob) {
            let Some(value) = Self::bind_value(value, *blob) else {
                return Ok(0);
            };
            bound.push(value);
        }
        match self.audience {
            ReadClass::Public => {}
            ReadClass::Issuer if self.typed.is_some() => {
                bound.push(SqlValue::Blob(actor.as_bytes().to_vec()));
            }
            ReadClass::ActorKey | ReadClass::Issuer => {
                bound.push(SqlValue::Text(actor.to_owned()));
            }
        }
        let mut rows = statement.query(rusqlite::params_from_iter(bound.iter()))?;
        let mut count = 0;
        while let Some(row) = rows.next()? {
            output.insert(row.get(0)?, decode(&self.typed, row)?);
            count += 1;
        }
        Ok(count)
    }
}

pub(super) fn load_equalities(
    tx: &Transaction<'_>,
    workload: &str,
    scope: &str,
    actor: &str,
    windows: &[EqualityRead],
) -> Result<Value> {
    let mut tables = BTreeMap::<&str, Map<String, Value>>::new();
    let mut parameters = BTreeMap::new();
    'windows: for read in windows {
        let mut values = Vec::with_capacity(read.window.filters.len());
        for (_, operand) in &read.window.filters {
            let parameter = match operand {
                EqualityOperand::Literal(value) => {
                    values.push(value.clone());
                    continue;
                }
                EqualityOperand::Parameter(parameter) => parameter,
            };
            let key = parameter.key.as_deref().unwrap_or(actor);
            let locator = (parameter.table.as_str(), key);
            if let std::collections::btree_map::Entry::Vacant(slot) = parameters.entry(locator) {
                let row = row_storage::seek(tx, workload, scope, &parameter.table, key)?;
                if let Some(row) = &row {
                    tables
                        .entry(&parameter.table)
                        .or_default()
                        .insert(key.to_owned(), Value::Object(row.clone()));
                }
                slot.insert(row);
            }
            let Some(value) = parameters[&locator]
                .as_ref()
                .and_then(|row| row.get(&parameter.field))
                .filter(|value| !value.is_null())
                .or(parameter.fallback.as_ref())
            else {
                continue 'windows;
            };
            values.push(value.clone());
        }
        let mut stmt = tx.prepare_cached(&read.range.select)?;
        read.range.read_bound_rows(
            &mut stmt,
            scope,
            actor,
            &values,
            tables.entry(&read.window.table).or_default(),
        )?;
    }
    Ok(serde_json::to_value(tables)?)
}

pub(super) struct WindowCost {
    pub decoded: usize,
    pub steps: i32,
    pub fullscan: i32,
    pub sorts: i32,
    pub page_hits: u32,
    pub page_misses: u32,
}

/// Measures the same row decoder and statement used by a normal window read.
pub(super) fn load_export(
    tx: &Transaction<'_>,
    scope: &str,
    window: &WindowRead,
) -> Result<(Value, WindowCost)> {
    let mut stmt = tx.prepare_cached(&window.select)?;
    stmt.reset_status(StatementStatus::VmStep);
    stmt.reset_status(StatementStatus::FullscanStep);
    stmt.reset_status(StatementStatus::Sort);
    let before = commonfabric_core_store::binding::page_counts(tx)?;
    let mut rows = Map::new();
    let decoded = window.read_rows(&mut stmt, scope, &mut rows)?;
    let after = commonfabric_core_store::binding::page_counts(tx)?;
    let cost = WindowCost {
        decoded,
        steps: stmt.get_status(StatementStatus::VmStep),
        fullscan: stmt.get_status(StatementStatus::FullscanStep),
        sorts: stmt.get_status(StatementStatus::Sort),
        page_hits: after.hits.wrapping_sub(before.hits),
        page_misses: after.misses.wrapping_sub(before.misses),
    };
    Ok((serde_json::json!({&window.relation: rows}), cost))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Program, Store, batch_tests::TempDirectory, snapshot};
    use rusqlite::params;
    use serde_json::json;
    use std::path::Path;

    fn historical_board(path: &Path) -> Store {
        let artifact: Value = serde_json::from_str(include_str!(
            "../../../../../row-patterns/playable/history/topics-v2.json"
        ))
        .unwrap();
        let plan = artifact["plan"].clone();
        Store::open(
            path,
            [("topics".into(), Program::load(plan, false, false).unwrap())].into(),
        )
        .unwrap()
    }

    #[test]
    fn bounded_equality_windows_seek_only_authorized_rows() {
        for (fallback, composite, find) in [
            (false, false, false),
            (true, false, false),
            (true, true, false),
            (false, false, true),
        ] {
            bounded_equality_cost(fallback, composite, find);
        }
    }

    #[test]
    fn chronological_windows_seek_first_rows_among_matching_history() {
        let plan = json!({
            "tables": {
                "choice": {"fields":{"topic":"string"},"write":"self","read":"self"},
                "comments": {"fields":{"topic":"string","postedAt":"integer","removed":"boolean"},"write":"writer"},
            },
            "events": {},
            "view": {"comments":{
                "$":"rows","table":"comments",
                "where":{"topic":{"$":"get","table":"choice","key":{"$":"actor"},"field":"topic"},"removed":false},
                "sort":[{"field":"postedAt","desc":true}],"limit":2,"project":["$key","postedAt"],
            }},
        });
        let mut measurements = Vec::new();
        for size in [100, 1_000, 10_000] {
            let temp = TempDirectory::new();
            let mut store = Store::open(
                &temp.0.join("comments.sqlite"),
                [(
                    "comments".into(),
                    Program::load(plan.clone(), false, false).unwrap(),
                )]
                .into(),
            )
            .unwrap();
            store.read("comments", "actor", None).unwrap();
            let windows = store.programs["comments"]
                .equality_windows
                .as_ref()
                .unwrap();
            let tx = store.db.transaction().unwrap();
            {
                let mut insert = tx
                    .prepare("INSERT INTO rows VALUES ('comments','',?,?,?)")
                    .unwrap();
                insert
                    .execute(params!["choice", "actor", json!({"topic":"A"}).to_string()])
                    .unwrap();
                for posted in 0..size {
                    insert
                        .execute(params![
                            "comments",
                            format!("old-{posted:05}"),
                            json!({"topic":"A","postedAt":posted,"removed":false}).to_string()
                        ])
                        .unwrap();
                }
                for (key, posted, removed) in [
                    ("z", size, false),
                    ("a", size, false),
                    ("hidden", size + 1, true),
                ] {
                    insert
                        .execute(params![
                            "comments",
                            key,
                            json!({"topic":"A","postedAt":posted,"removed":removed}).to_string()
                        ])
                        .unwrap();
                }
            }
            let expected =
                json!({"comments":[{"$key":"a","postedAt":size},{"$key":"z","postedAt":size}]});
            for rows in [
                load_equalities(&tx, "comments", "", "actor", windows).unwrap(),
                snapshot(&tx, "comments", "").unwrap(),
            ] {
                let reply = store.programs["comments"].compiled.evaluate(
                    json!({"op":"read","snapshot":rows,"actor":{"id":"actor","role":"writer"}}),
                );
                assert_eq!(reply["view"], expected, "{reply}");
            }
            let range = &windows[0].range;
            let mut sql = tx.prepare(&range.select).unwrap();
            let mut counts = Vec::new();
            for (topic, expected) in [("A", 2), ("Missing", 0)] {
                for status in [
                    StatementStatus::VmStep,
                    StatementStatus::FullscanStep,
                    StatementStatus::Sort,
                ] {
                    sql.reset_status(status);
                }
                assert_eq!(
                    range
                        .read_bound_rows(
                            &mut sql,
                            "",
                            "actor",
                            &[json!(false), json!(topic)],
                            &mut Map::new()
                        )
                        .unwrap(),
                    expected
                );
                assert_eq!(sql.get_status(StatementStatus::FullscanStep), 0);
                assert_eq!(sql.get_status(StatementStatus::Sort), 0);
                counts.push(sql.get_status(StatementStatus::VmStep));
            }
            eprintln!("chronological statements for {size} matching historical rows: {counts:?}");
            measurements.push(counts);
        }
        assert!(measurements.windows(2).all(|pair| pair[0] == pair[1]));
    }

    fn bounded_equality_cost(fallback: bool, composite: bool, find: bool) {
        let parameter = |field, default: Value| {
            let point = json!({"$":"get","table":"choices","key":{"$":"actor"},"field":field});
            if fallback {
                json!({"$":"if","test":{"$":"eq","left":point,"right":null},"then":default,"else":point})
            } else {
                point
            }
        };
        let mut constraints = json!({"route":parameter("route", json!("A"))});
        if composite {
            constraints["service"] = parameter("service", json!(1));
        }
        let filter = |table: &str| {
            if find {
                let key = json!({"$":"findKey","table":table,"field":"route","value":parameter("route",Value::Null)});
                return json!({
                    "$":"if","test":{"$":"eq","left":key,"right":null},"then":"Missing",
                    "else":{"$":"get","table":table,"key":key,"field":"$key"}
                });
            }
            json!({
                "$":"rows","table":table,"where":constraints,
                "sort":[{"field":"$key"}],"limit":2,"project":["$key","route"],
            })
        };
        let mut plan = json!({
            "tables":{
                "choices":{"fields":{"route":"string"},"write":"self","read":"self"},
                "board":{"fields":{"route":"string"},"write":"writer"},
                "notes":{"fields":{"route":"string","issuer":"string"},"write":"issuer","read":"issuer"}
            },
            "events":{},
            "view":{"board":{"rows":filter("board")},"notes":{"rows":filter("notes")}}
        });
        if composite {
            for relation in ["choices", "board", "notes"] {
                plan["tables"][relation]["fields"]["service"] = json!("integer");
            }
        }
        let body = |route, service, issuer| {
            let mut body = json!({"route":route});
            if composite {
                body["service"] = json!(service);
            }
            if let Some(issuer) = issuer {
                body["issuer"] = json!(issuer);
            }
            body.to_string()
        };
        let mut costs = Vec::new();
        for size in [100, 1_000, 10_000] {
            let temp = TempDirectory::new();
            let mut store = Store::open(
                &temp.0.join("routes.sqlite"),
                [(
                    "routes".into(),
                    Program::load(plan.clone(), false, false).unwrap(),
                )]
                .into(),
            )
            .unwrap();
            store.read("routes", "ada", None).unwrap();
            let session = crate::session_role::Session {
                id: "ada".into(),
                role: crate::session_role::Role::Writer,
            };
            assert!(
                store
                    .demand_view_image("routes", &session, None)
                    .unwrap()
                    .is_none()
            );
            let windows = store.programs["routes"].equality_windows.as_ref().unwrap();
            assert_eq!(windows.len(), 2);
            let tx = store.db.transaction().unwrap();
            {
                let mut insert = tx
                    .prepare("INSERT INTO rows VALUES ('routes','',?,?,?)")
                    .unwrap();
                for (actor, route) in [("ada", "A"), ("bo", "Empty")] {
                    if fallback && actor == "ada" {
                        continue;
                    }
                    insert
                        .execute(params!["choices", actor, body(route, 1, None)])
                        .unwrap();
                }
                for n in 0..size {
                    let (route, service) = if composite && n % 2 == 0 {
                        ("A", 2)
                    } else {
                        ("Other", 1)
                    };
                    let id = format!("history-{n:05}");
                    insert
                        .execute(params!["board", id, body(route, service, None)])
                        .unwrap();
                    let key = json!(["bo", id]).to_string();
                    insert
                        .execute(params!["notes", key, body("A", 1, Some("bo"))])
                        .unwrap();
                    if composite {
                        let owned = json!(["ada", id]).to_string();
                        insert
                            .execute(params!["notes", owned, body(route, service, Some("ada"))])
                            .unwrap();
                    }
                }
                for n in 0..3 {
                    insert
                        .execute(params![
                            "board",
                            format!("selected-{n}"),
                            body("A", 1, None)
                        ])
                        .unwrap();
                    let key = json!(["ada", format!("selected-{n}")]).to_string();
                    insert
                        .execute(params!["notes", key, body("A", 1, Some("ada"))])
                        .unwrap();
                }
            }
            let full = snapshot(&tx, "routes", "").unwrap();
            let bounded = load_equalities(&tx, "routes", "", "ada", windows).unwrap();
            let hit = if find { 1 } else { 2 };
            assert_eq!(bounded["board"].as_object().unwrap().len(), hit);
            assert_eq!(bounded["notes"].as_object().unwrap().len(), hit);
            if fallback {
                assert!(bounded.get("choices").is_none());
            } else {
                assert_eq!(bounded["choices"].as_object().unwrap().len(), 1);
            }
            let output = |snapshot: Value, actor: &str| {
                store.programs["routes"].compiled.evaluate(
                    json!({"op":"read","snapshot":snapshot,"actor":{"id":actor,"role":"writer"}}),
                )
            };
            let ada = output(bounded, "ada");
            assert_eq!(ada["ok"], true, "{ada}");
            assert_eq!(ada["view"], output(full.clone(), "ada")["view"]);
            let bo = output(
                load_equalities(&tx, "routes", "", "bo", windows).unwrap(),
                "bo",
            );
            assert_eq!(bo["ok"], true, "{bo}");
            assert_eq!(bo["view"], output(full, "bo")["view"]);
            if find {
                assert_eq!(
                    ada["view"],
                    json!({"board":{"rows":"selected-0"},
                    "notes":{"rows":json!(["ada","selected-0"]).to_string()}})
                );
                assert_eq!(
                    bo["view"],
                    json!({"board":{"rows":"Missing"},"notes":{"rows":"Missing"}})
                );
            } else {
                assert_eq!(bo["view"], json!({"board":{"rows":[]},"notes":{"rows":[]}}));
            }
            let mut measurement = Vec::new();
            for window in windows {
                let mut explain = tx
                    .prepare(&format!("EXPLAIN QUERY PLAN {}", window.range.select))
                    .unwrap();
                let mut bind = vec![SqlValue::Text(String::new()), SqlValue::Text("A".into())];
                if composite {
                    bind.push(SqlValue::Integer(1));
                }
                if window.range.audience != ReadClass::Public {
                    bind.push(SqlValue::Text("ada".into()));
                }
                let plan = explain
                    .query_map(rusqlite::params_from_iter(&bind), |row| {
                        row.get::<_, String>(3)
                    })
                    .unwrap()
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .unwrap();
                assert!(
                    plan.iter()
                        .any(|line| line.contains("SEARCH") && line.contains("equality_")),
                    "{plan:?}"
                );
                let mut stmt = tx.prepare(&window.range.select).unwrap();
                for (actor, selector, expected) in [("ada", "A", hit), ("bo", "Empty", 0)] {
                    for status in [
                        StatementStatus::VmStep,
                        StatementStatus::FullscanStep,
                        StatementStatus::Sort,
                    ] {
                        stmt.reset_status(status);
                    }
                    let mut result = Map::new();
                    let mut values = vec![json!(selector)];
                    if composite {
                        values.push(json!(1));
                    }
                    assert_eq!(
                        window
                            .range
                            .read_bound_rows(&mut stmt, "", actor, &values, &mut result)
                            .unwrap(),
                        expected
                    );
                    assert_eq!(stmt.get_status(StatementStatus::FullscanStep), 0);
                    assert_eq!(stmt.get_status(StatementStatus::Sort), 0);
                    measurement.push(stmt.get_status(StatementStatus::VmStep));
                }
            }
            eprintln!(
                "{size} base history rows (default {fallback}, composite {composite}, find {find}), public and issuer steps [hit, miss]: {measurement:?}"
            );
            costs.push(measurement);
            tx.commit().unwrap();
            assert_eq!(
                store.read("routes", "ada", None).unwrap().reply["view"],
                ada["view"]
            );
            assert_eq!(
                store.read("routes", "bo", None).unwrap().reply["view"],
                bo["view"]
            );
        }
        assert!(costs.windows(2).all(|pair| pair[0] == pair[1]), "{costs:?}");
    }

    #[test]
    fn query_binding_source_counts_only_matching_rows_in_both_layouts() {
        use crate::store::locked_primitive::{Field, Kind};
        for typed in [false, true] {
            let mut db = Connection::open_in_memory().unwrap();
            db.execute_batch(
                "CREATE TABLE spaces(workload TEXT,scope TEXT,PRIMARY KEY(workload,scope));
                 INSERT INTO spaces VALUES('feed','');
                 CREATE TABLE rows(workload TEXT,scope TEXT,relation TEXT,row_key TEXT,body TEXT);",
            )
            .unwrap();
            let tx = db.transaction().unwrap();
            let layout = typed.then(|| Layout {
                relation_id: "1".repeat(64),
                fields: vec![
                    Field {
                        id: "2".repeat(64),
                        storage: "route".into(),
                        kind: Kind::String,
                    },
                    Field {
                        id: "3".repeat(64),
                        storage: "caption".into(),
                        kind: Kind::String,
                    },
                ],
            });
            if let Some(layout) = &layout {
                layout
                    .create_table(&tx, "feed", &layout.table("feed"))
                    .unwrap();
            }
            let write = |key: &str, route: &str| {
                let value = json!({"route":route,"caption": key});
                if let Some(layout) = &layout {
                    layout
                        .write(&tx, "feed", "", key, value.as_object().unwrap())
                        .unwrap();
                } else {
                    tx.execute(
                        "INSERT INTO rows VALUES('feed','','departures',?,?)",
                        params![key, value.to_string()],
                    )
                    .unwrap();
                }
            };
            write("matching-1", "A");
            write("matching-2", "A");
            write("matching-single", "single");
            let range = RangeRead::compile(
                "feed",
                "departures",
                "route",
                ReadClass::Public,
                20,
                layout.as_ref(),
            )
            .unwrap();
            range.install(&tx).unwrap();
            let mut previous = 0;
            let mut steps = Vec::new();
            let mut count_steps = Vec::new();
            let mut find_steps = Vec::new();
            for size in [100, 1_000, 10_000] {
                for n in previous..size {
                    write(&format!("history-{n:05}"), "B");
                }
                previous = size;
                let mut stmt = tx.prepare(&range.select).unwrap();
                let mut rows = Map::new();
                assert_eq!(
                    range
                        .read_rows(&mut stmt, "", "viewer", &json!("A"), &mut rows)
                        .unwrap(),
                    2
                );
                assert_eq!(rows, range.load(&tx, "viewer", &json!("A")).unwrap());
                assert_eq!(stmt.get_status(StatementStatus::FullscanStep), 0);
                assert_eq!(stmt.get_status(StatementStatus::Sort), 0);
                let count = stmt.get_status(StatementStatus::VmStep);
                steps.push(count);
                eprintln!(
                    "bound source typed={typed} history={size}: transferred={} statement steps={count}",
                    rows.len()
                );
                let mut count = tx.prepare(&range.count).unwrap();
                for (needle, expected) in [("single", 1), ("missing", 0), ("A", 2)] {
                    let value = range.bind(&json!(needle)).unwrap();
                    count.reset_status(StatementStatus::VmStep);
                    count.reset_status(StatementStatus::FullscanStep);
                    assert_eq!(
                        count
                            .query_row(params!["", value], |row| row.get::<_, usize>(0))
                            .unwrap(),
                        expected
                    );
                    assert_eq!(
                        range.count_public(&tx, "", &json!(needle)).unwrap(),
                        Some(expected)
                    );
                    assert_eq!(count.get_status(StatementStatus::FullscanStep), 0);
                    let vm_steps = count.get_status(StatementStatus::VmStep);
                    count_steps.push(vm_steps);
                    eprintln!(
                        "writer count typed={typed} history={size} match={expected} VM steps={vm_steps}"
                    );
                }
                let mut first = tx.prepare(&range.bounded).unwrap();
                let value = range.bind(&json!("A")).unwrap();
                let key: String = first
                    .query_row(params!["", value, 1], |row| row.get(0))
                    .unwrap();
                assert_eq!(key, "matching-1");
                assert_eq!(
                    range
                        .first_public(&tx, "", &json!("A"), 1)
                        .unwrap()
                        .unwrap()
                        .into_keys()
                        .collect::<Vec<_>>(),
                    vec!["matching-1"]
                );
                assert_eq!(first.get_status(StatementStatus::FullscanStep), 0);
                assert_eq!(first.get_status(StatementStatus::Sort), 0);
                let vm_steps = first.get_status(StatementStatus::VmStep);
                find_steps.push(vm_steps);
                eprintln!(
                    "writer find typed={typed} history={size} candidates=1 VM steps={vm_steps}"
                );
            }
            assert!(
                steps
                    .iter()
                    .all(|steps_for_scale| *steps_for_scale == steps[0])
            );
            assert!(find_steps.iter().all(|measure| *measure == find_steps[0]));
            assert!(
                count_steps
                    .chunks_exact(3)
                    .all(|cases| cases == &count_steps[..3])
            );
        }
    }

    #[test]
    fn bound_export_refuses_a_different_installed_plan_digest() {
        let temporary = TempDirectory::new();
        let plan = serde_json::from_str(crate::TOPICS_PLAN).unwrap();
        let program = Program::load(plan, false, false).unwrap();
        let mut store = Store::open(
            &temporary.0.join("bound.sqlite"),
            [("topics".into(), program)].into(),
        )
        .unwrap();
        let digest = store.programs["topics"].digest.clone();
        assert!(
            store
                .public_export("topics", "topics", &digest, "reader", false)
                .is_ok()
        );
        assert!(
            store
                .public_export("topics", "comments", &digest, "reader", false)
                .is_err()
        );
        assert!(
            store
                .public_export("topics", "topics", "stale-digest", "reader", false)
                .is_err()
        );
    }

    #[test]
    fn indexed_board_window_matches_recomputation_with_constant_statement_steps() {
        let mut costs = Vec::new();
        for size in [100, 1_000, 10_000] {
            let temp = TempDirectory::new();
            let path = temp.0.join("window.sqlite");
            let mut store = historical_board(&path);
            store.read("topics", "reader", None).unwrap();
            let tx = store.db.transaction().unwrap();
            {
                let mut insert = tx
                    .prepare("INSERT INTO rows VALUES ('topics','','topics',?,?)")
                    .unwrap();
                for n in 0..size {
                    let body = json!({"title":format!("Topic {n}"),"body":"","number":n/2,"issuer":"writer"});
                    insert
                        .execute(params![format!("[{n}]"), body.to_string()])
                        .unwrap();
                }
            }
            tx.execute("UPDATE spaces SET revision=1 WHERE workload='topics'", [])
                .unwrap();
            tx.commit().unwrap();
            drop(store);
            let mut store = historical_board(&path);
            let expected = {
                let tx = store.db.transaction().unwrap();
                let rows = snapshot(&tx, "topics", "").unwrap();
                store.programs["topics"].compiled.evaluate(
                    json!({"op":"read","snapshot":rows,"actor":{"id":"reader","role":"writer"}}),
                )["view"]
                    .clone()
            };
            let read = store.read("topics", "reader", None).unwrap().reply;
            assert_eq!(read["view"], expected);
            let windows = store.programs["topics"].windows.as_ref().unwrap();
            let window = windows.iter().find(|w| w.relation == "topics").unwrap();
            let sql = &window.select;
            let mut plan = store
                .db
                .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
                .unwrap();
            let explain = plan
                .query_map([""], |r| r.get::<_, String>(3))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap();
            assert!(explain.iter().any(|s| s.contains("window_")), "{explain:?}");
            let mut cold =
                Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                    .unwrap();
            let tx = cold.transaction().unwrap();
            let (rows, cost) = load_export(&tx, "", window).unwrap();
            assert_eq!(rows["topics"].as_object().unwrap().len(), 50);
            assert_eq!(cost.decoded, 50);
            assert_eq!((cost.fullscan, cost.sorts), (0, 0));
            assert!(
                (1..=2 * 50 + 8).contains(&cost.page_misses),
                "cold pages at {size}: {}",
                cost.page_misses
            );
            let (again, warm) = load_export(&tx, "", window).unwrap();
            assert_eq!(rows, again);
            assert_eq!(warm.page_misses, 0);
            eprintln!(
                "{size} topics: {} decoded, {} cold page misses, {} warm page hits, {} VM steps",
                cost.decoded, cost.page_misses, warm.page_hits, cost.steps
            );
            costs.push(cost.steps);
        }
        assert!(costs.windows(2).all(|pair| pair[0] == pair[1]), "{costs:?}");
        eprintln!("Topics first 50, SQLite statement steps at 100/1000/10000: {costs:?}");
    }
}
