//! Durable, read-only query bindings between installed patterns in one space.

use std::collections::{BTreeMap, BTreeSet};

use commonfabric_core_engine::ReadClass;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::{
    Program, Store, has_cfc_metadata, locked_primitive, locked_text, mixed_rows, row_storage,
    windows::RangeRead,
};
use crate::{Failure, Result};

#[derive(Clone, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Declaration {
    Provider {
        relation: String,
        key: String,
        fields: Vec<String>,
        limit: u32,
    },
    Consumer {
        relation: String,
        key: String,
        parameter_relation: String,
        parameter_field: String,
    },
    ReferenceProvider {
        relation: String,
        key: String,
        fields: Vec<String>,
    },
    ReferenceConsumer {
        relation: String,
        key: String,
    },
}

#[derive(Clone)]
pub(super) enum Definition {
    Provider(Provider),
    Consumer(Consumer),
}

#[derive(Clone)]
pub(super) struct Provider {
    relation: String,
    key: Column,
    fields: Vec<Column>,
    limit: u32,
    reference: bool,
}

#[derive(Clone)]
pub(super) struct Consumer {
    relation: String,
    key_id: String,
    fields: Vec<Column>,
    parameter: Option<Parameter>,
}

#[derive(Clone)]
struct Parameter {
    relation: String,
    field: String,
}

#[derive(Clone)]
pub(super) struct Column {
    pub id: String,
    pub name: String,
    pub storage: String,
    pub kind: String,
    pub former: Vec<String>,
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
struct Match {
    consumer: String,
    source: String,
}

fn invalid() -> Failure {
    Failure::new(409, "Invalid local query binding declaration")
}

pub(super) fn install(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS crr_query_bindings(
           consumer TEXT PRIMARY KEY REFERENCES crr_installed_patterns(name),
           source TEXT NOT NULL REFERENCES crr_installed_patterns(name),
           consumer_digest TEXT NOT NULL,
           source_digest TEXT NOT NULL,
           matches TEXT NOT NULL CHECK(json_valid(matches))
         ) STRICT, WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS crr_reference_targets(
           consumer TEXT PRIMARY KEY REFERENCES crr_query_bindings(consumer),
           row_key TEXT NOT NULL
         ) STRICT, WITHOUT ROWID;",
    )?;
    Ok(())
}

pub(super) fn verify(program: &Program, value: &Value) -> Result<Definition> {
    let decl: Declaration = serde_json::from_value(value.clone()).map_err(|_| invalid())?;
    if program.private_space
        || program.predict
        || !program.layouts.is_empty()
        || !program.child_bindings.is_empty()
        || program.observation.is_some()
        || program.embedding.is_some()
    {
        return Err(invalid());
    }
    match decl {
        Declaration::Provider {
            relation,
            key,
            fields,
            limit,
        } => verify_provider(program, relation, key, fields, limit, false),
        Declaration::ReferenceProvider {
            relation,
            key,
            fields,
        } => {
            if !stable_reference_allocations(program, &relation) {
                return Err(Failure::new(
                    409,
                    "Reference rows must use fresh native allocation identities",
                ));
            }
            verify_provider(program, relation, key, fields, 2, true)
        }
        Declaration::Consumer {
            relation,
            key,
            parameter_relation,
            parameter_field,
        } => {
            let source = &program.plan["tables"][&parameter_relation];
            if source["read"] != "self" || source["write"] != "self" {
                return Err(invalid());
            }
            let parameter = program
                .query_columns(&parameter_relation)?
                .into_iter()
                .find(|column| column.name == parameter_field && column.kind == "string")
                .ok_or_else(invalid)?;
            verify_consumer(
                program,
                relation,
                key,
                Some(Parameter {
                    relation: parameter_relation,
                    field: parameter.storage,
                }),
            )
        }
        Declaration::ReferenceConsumer { relation, key } => {
            verify_consumer(program, relation, key, None)
        }
    }
}

fn lookup_kind(kind: &str, reference: bool) -> bool {
    kind == "string" || (reference && kind == "integer")
}

fn verify_provider(
    program: &Program,
    relation: String,
    key: String,
    fields: Vec<String>,
    limit: u32,
    reference: bool,
) -> Result<Definition> {
    if program.plan["tables"][&relation]["read"] != "all"
        || !matches!(limit, 1..=128)
        || !matches!(fields.len(), 1..=64)
    {
        return Err(invalid());
    }
    let columns = program.query_columns(&relation)?;
    let key = columns
        .iter()
        .find(|column| column.name == key && lookup_kind(&column.kind, reference))
        .ok_or_else(invalid)?
        .clone();
    let mut seen = BTreeSet::new();
    let fields = fields
        .into_iter()
        .map(|field| {
            if !seen.insert(field.clone()) {
                return Err(invalid());
            }
            columns
                .iter()
                .find(|column| column.name == field)
                .cloned()
                .ok_or_else(invalid)
        })
        .collect::<Result<Vec<_>>>()?;
    if !fields.iter().any(|column| column.id == key.id) {
        return Err(invalid());
    }
    Ok(Definition::Provider(Provider {
        relation,
        key,
        fields,
        limit,
        reference,
    }))
}

fn verify_consumer(
    program: &Program,
    relation: String,
    key: String,
    parameter: Option<Parameter>,
) -> Result<Definition> {
    let read = &program.plan["tables"][&relation];
    if read["read"] != "all"
        || read["write"] != "owner"
        || program.plan["initial"].get(&relation).is_some()
        || mentions_relation(&program.plan["events"], &relation)
        || !mentions_relation(&program.plan["view"], &relation)
    {
        return Err(invalid());
    }
    let fields = program.query_columns(&relation)?;
    let key_id = fields
        .iter()
        .find(|column| column.name == key && lookup_kind(&column.kind, parameter.is_none()))
        .ok_or_else(invalid)?
        .id
        .clone();
    Ok(Definition::Consumer(Consumer {
        relation,
        key_id,
        fields,
        parameter,
    }))
}

/// Only host allocations create referenceable rows. Any explicit-key update
/// must prove the row already exists in the same event before writing.
fn stable_reference_allocations(program: &Program, relation: &str) -> bool {
    if program.plan["initial"].get(relation).is_some() {
        return false;
    }
    let Some(events) = program.plan["events"].as_object() else {
        return false;
    };
    events.values().all(|event| {
        event.as_array().is_some_and(|steps| {
            steps.iter().enumerate().all(|(index, step)| {
                if step["table"] != relation {
                    // Nested writes are outside this allocation proof.
                    return ["steps", "then", "else"].iter().all(|branch| {
                        step.get(branch)
                            .is_none_or(|steps| !mentions_relation(steps, relation))
                    });
                }
                match step["op"].as_str() {
                    Some("delete") => true,
                    Some("put") if step["key"] == json!({"$":"eventId"}) => true,
                    Some("put") if index > 0 && step["key"]["$"] == "arg" => {
                        let guard = &steps[index - 1];
                        guard["op"] == "require"
                            && guard.get("when").is_none()
                            && guard["test"]
                                == json!({
                                    "$":"exists","table":relation,"key":step["key"]
                                })
                    }
                    _ => false,
                }
            })
        })
    })
}

fn mentions_relation(value: &Value, relation: &str) -> bool {
    match value {
        Value::String(value) => value == relation,
        Value::Array(values) => values
            .iter()
            .any(|value| mentions_relation(value, relation)),
        Value::Object(fields) => fields
            .values()
            .any(|value| mentions_relation(value, relation)),
        _ => false,
    }
}

fn match_fields(input: &Consumer, source: &Provider) -> Result<Vec<Match>> {
    input
        .fields
        .iter()
        .map(|target| {
            let mut candidates = source
                .fields
                .iter()
                .filter(|field| field.name == target.name || field.former.contains(&target.name));
            let origin = candidates
                .next()
                .filter(|origin| {
                    origin.kind == target.kind
                        && matches!(origin.kind.as_str(), "string" | "integer" | "boolean")
                        && (origin.id == source.key.id) == (target.id == input.key_id)
                })
                .ok_or_else(|| Failure::new(409, "Incompatible source query field"))?;
            if candidates.next().is_some() {
                return Err(Failure::new(409, "Ambiguous source query field"));
            }
            Ok(Match {
                consumer: target.id.clone(),
                source: origin.id.clone(),
            })
        })
        .collect()
}

impl Provider {
    fn range(&self, db: &Connection, workload: &str) -> Result<RangeRead> {
        if locked_text::lookup(db, workload, &self.relation)?.is_some()
            || mixed_rows::lookup(db, workload, &self.relation)?.is_some()
        {
            return Err(Failure::new(409, "Source query storage is unsupported"));
        }
        let layout = locked_primitive::lookup(db, workload, &self.relation)?;
        RangeRead::compile(
            workload,
            &self.relation,
            &self.key.storage,
            ReadClass::Public,
            self.limit,
            layout.as_ref(),
        )
        .ok_or_else(invalid)
    }
}

pub(super) fn count_natural_key(
    db: &Connection,
    workload: &str,
    scope: &str,
    program: &Program,
    relation: &str,
    field: &str,
    value: &Value,
) -> Result<Option<usize>> {
    let Some(Definition::Provider(provider)) = program.query_binding.as_deref() else {
        return Ok(None);
    };
    if !provider.reference
        || provider.relation != relation
        || provider.key.storage != field
        || has_cfc_metadata(db)?
    {
        return Ok(None);
    }
    provider.range(db, workload)?.count_public(db, scope, value)
}

pub(super) fn install_index(db: &Connection, name: &str, program: &Program) -> Result<()> {
    if let Some(Definition::Provider(provider)) = program.query_binding.as_deref() {
        provider.range(db, name)?.install(db)?;
    }
    Ok(())
}

impl Program {
    pub(super) fn has_query_input(&self) -> bool {
        matches!(self.query_binding.as_deref(), Some(Definition::Consumer(_)))
    }

    pub(super) fn query_parameter_relation(&self) -> Option<&str> {
        match self.query_binding.as_deref() {
            Some(Definition::Consumer(input)) => input
                .parameter
                .as_ref()
                .map(|parameter| parameter.relation.as_str()),
            _ => None,
        }
    }
}

impl Store {
    pub(crate) fn query_source_change(&self, name: &str) -> Result<Option<super::Change>> {
        if !self
            .programs
            .get(name)
            .is_some_and(Program::has_query_input)
        {
            return Ok(None);
        }
        Ok(self
            .db
            .query_row(
                "SELECT source FROM crr_query_bindings WHERE consumer=?1",
                [name],
                |row| {
                    Ok(super::Change {
                        workload: row.get(0)?,
                        scope: String::new(),
                    })
                },
            )
            .optional()?)
    }

    pub(crate) fn bind_query(
        &mut self,
        name: &str,
        source: &str,
        natural_key: Option<Value>,
    ) -> Result<Value> {
        let refused = || Failure::new(409, "Choose a local installed query consumer and provider");
        let consumer = self.programs.get(name).ok_or_else(refused)?;
        let provider = self.programs.get(source).ok_or_else(refused)?;
        let (Some(Definition::Consumer(input)), Some(Definition::Provider(output))) = (
            consumer.query_binding.as_deref(),
            provider.query_binding.as_deref(),
        ) else {
            return Err(refused());
        };
        if input.parameter.is_none() != output.reference
            || output.reference != natural_key.is_some()
        {
            return Err(Failure::new(
                409,
                "Choose a matching input and source; a reference needs one natural key",
            ));
        }
        let matches = match_fields(input, output)?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        self.writer.check_epoch(&tx)?;
        if has_cfc_metadata(&tx)? {
            return Err(Failure::new(
                409,
                "Query bindings require an unlabeled local store",
            ));
        }
        // The foreign keys exclude catalog built-ins and refer to installed artifacts.
        let installed: i64 = tx.query_row(
            "SELECT count(*) FROM crr_installed_patterns WHERE name IN (?1,?2)",
            params![name, source],
            |row| row.get(0),
        )?;
        if installed != 2 {
            return Err(refused());
        }
        let target = natural_key
            .map(|key| {
                let valid = match output.key.kind.as_str() {
                    "string" => key.as_str().is_some_and(|key| key.len() <= 1024),
                    "integer" => key
                        .as_i64()
                        .is_some_and(|key| key.unsigned_abs() < (1_u64 << 53)),
                    _ => false,
                };
                if !valid {
                    return Err(Failure::new(400, "Invalid natural reference key"));
                }
                let rows = output.range(&tx, source)?.load(&tx, "", &key)?;
                if rows.len() != 1 {
                    return Err(Failure::new(
                        409,
                        "The natural key must identify exactly one source row",
                    ));
                }
                Ok(rows.into_iter().next().expect("exactly one row").0)
            })
            .transpose()?;
        tx.execute(
            "INSERT INTO crr_query_bindings VALUES(?1,?2,?3,?4,?5)
             ON CONFLICT(consumer) DO UPDATE SET source=excluded.source,
               consumer_digest=excluded.consumer_digest, source_digest=excluded.source_digest,
               matches=excluded.matches",
            params![
                name,
                source,
                consumer.digest,
                provider.digest,
                serde_json::to_string(&matches)?
            ],
        )?;
        if let Some(target) = target {
            tx.execute(
                "INSERT INTO crr_reference_targets VALUES(?1,?2)
                 ON CONFLICT(consumer) DO UPDATE SET row_key=excluded.row_key",
                params![name, target],
            )?;
        }
        tx.commit()?;
        Ok(json!({"consumer":name,"source":source,"fields":matches}))
    }
}

pub(super) fn attach(
    tx: &Transaction<'_>,
    programs: &BTreeMap<String, Program>,
    name: &str,
    scope: &str,
    actor: &str,
    inputs: &mut Value,
) -> Result<()> {
    let consumer = &programs[name];
    let Some(Definition::Consumer(input)) = consumer.query_binding.as_deref() else {
        return Ok(());
    };
    let unavailable = || Failure::new(409, "The bound query source is unavailable");
    if !scope.is_empty() || has_cfc_metadata(tx)? {
        return Err(Failure::new(403, "The bound query source refused the read"));
    }
    let (source, consumer_digest, source_digest, mapping): (String, String, String, String) = tx.query_row(
        "SELECT source,consumer_digest,source_digest,matches FROM crr_query_bindings WHERE consumer=?1",
        [name], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    ).optional()?.ok_or_else(|| Failure::new(409, "The query input has no binding"))?;
    let provider = programs
        .get(&source)
        .filter(|provider| provider.digest == source_digest && consumer.digest == consumer_digest)
        .ok_or_else(unavailable)?;
    let Some(Definition::Provider(output)) = provider.query_binding.as_deref() else {
        return Err(unavailable());
    };
    let matches: Vec<Match> = serde_json::from_str(&mapping)?;
    let mut projection = Vec::new();
    for field in &input.fields {
        let origin = matches
            .iter()
            .find(|matched| matched.consumer == field.id)
            .and_then(|matched| {
                output
                    .fields
                    .iter()
                    .find(|candidate| candidate.id == matched.source)
            })
            .filter(|origin| {
                origin.kind == field.kind
                    && matches!(origin.kind.as_str(), "string" | "integer" | "boolean")
                    && (origin.id == output.key.id) == (field.id == input.key_id)
            })
            .ok_or_else(unavailable)?;
        projection.push((&field.storage, &origin.storage));
    }
    let selected = match &input.parameter {
        Some(parameter) if !output.reference => {
            let selector = row_storage::seek(tx, name, scope, &parameter.relation, actor)?;
            if let Some(value) = selector.as_ref().and_then(|row| row.get(&parameter.field)) {
                output.range(tx, &source)?.load(tx, actor, value)?
            } else {
                Map::new()
            }
        }
        None if output.reference => {
            let key: String = tx
                .query_row(
                    "SELECT row_key FROM crr_reference_targets WHERE consumer=?1",
                    [name],
                    |row| row.get(0),
                )
                .optional()?
                .ok_or_else(unavailable)?;
            row_storage::seek(tx, &source, scope, &output.relation, &key)?
                .map(|row| (key, Value::Object(row)))
                .into_iter()
                .collect()
        }
        _ => return Err(unavailable()),
    };
    let mut rows = Map::new();
    for (key, row) in selected {
        let projected = projection
            .iter()
            .map(|(consumer, source)| {
                let value = row.get(*source).ok_or_else(unavailable)?;
                Ok(((*consumer).clone(), value.clone()))
            })
            .collect::<Result<Map<_, _>>>()?;
        rows.insert(key, Value::Object(projected));
    }
    inputs[&input.relation] = Value::Object(rows);
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::{Mutex, atomic::Ordering};

    use super::*;
    use crate::{Event, Subscribers, store::batch_tests};

    #[test]
    fn indexed_uniqueness_reads_an_earlier_event_in_the_same_writer_batch() {
        let template = json!({
            "tables":{"items":{"fields":{"number":"integer"},"write":"writer","read":"all"}},
            "events":{"file":[
                {"op":"require","test":{"$":"eq","left":{
                    "$":"count","rows":{"$":"rows","table":"items",
                    "where":{"number":{"$":"arg","name":"number"}}}},
                    "right":0}},
                {"op":"put","table":"items","key":{"$":"eventId"},
                 "fields":{"number":{"$":"arg","name":"number"}}}
            ]},
            "view":{"items":{"$":"rows","table":"items"}},
        });
        let mut program = Program::load(template, false, false).unwrap();
        let number = Column {
            id: "1".repeat(64),
            name: "number".into(),
            storage: "number".into(),
            kind: "integer".into(),
            former: Vec::new(),
        };
        program.query_binding = Some(Box::new(Definition::Provider(Provider {
            relation: "items".into(),
            key: number.clone(),
            fields: vec![number],
            limit: 2,
            reference: true,
        })));
        let temporary = batch_tests::TempDirectory::new();
        let mut store = batch_tests::prime(&temporary.0.join("index.sqlite"));
        program.install_windows("probe", &store.db).unwrap();
        store.programs.insert("probe".into(), program);
        store.read("probe", "reader", None).unwrap();
        let commits = batch_tests::commit_count(&store.db);
        let store = Mutex::new(store);
        let events = [1_u128, 2].into_iter().map(|id| Event {
            id: uuid::Uuid::from_u128(id),
            workload: "probe".into(),
            action: "file".into(),
            args: json!({"number":701}),
            instance: None,
        });
        let results = batch_tests::run_queue(&store, &Subscribers::default(), events);
        let [first, second]: [_; 2] = results
            .try_into()
            .unwrap_or_else(|_| panic!("two receipts"));
        let first = first.unwrap();
        let second = second.unwrap();
        assert_eq!((first.status, second.status), (200, 422));
        assert_eq!(
            second.reply["error"]["message"],
            "Event precondition failed"
        );
        assert_eq!(commits.load(Ordering::Relaxed), 1);
        let reply = store
            .lock()
            .unwrap()
            .read("probe", "reader", None)
            .unwrap()
            .reply;
        assert_eq!(reply["view"]["items"].as_array().unwrap().len(), 1);
    }
}
