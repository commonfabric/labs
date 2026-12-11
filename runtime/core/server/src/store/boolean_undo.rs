//! Conditional reversal of a verified, local single-column boolean write.

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{Failure, Program, Result};

use super::{lifecycle, row_storage};

const LOOKBACK_BATCHES: u32 = 257;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Request {
    pub(crate) id: uuid::Uuid,
    pub(crate) original_event_id: uuid::Uuid,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Declaration {
    pub(super) verb: String,
    relation: String,
    field: String,
    key_argument: String,
    value_argument: String,
}

impl Declaration {
    pub(super) fn verify(&self, program: &Program) -> Result<()> {
        let refused = || Failure::new(409, "Undo requires a guarded single-row boolean assignment");
        let schema = &program.plan["tables"][&self.relation];
        let fields = schema["fields"].as_object().ok_or_else(refused)?;
        if program.private_space
            || !program.compiled.all_rows_visible()
            || program.compiled.has_scheduled_effects()
            || program.compiled.kept_flat_map().is_some()
            || !program.child_bindings.is_empty()
            || program.observation.is_some()
            || program.embedding.is_some()
            || !program.dialogs.is_empty()
            || schema["write"] != "writer"
            || fields.get(&self.field).is_none_or(|kind| kind != "boolean")
            || self.key_argument == self.value_argument
        {
            return Err(refused());
        }
        let key = json!({"$":"arg","name":self.key_argument});
        let args = json!({"$":"arg","name":self.value_argument});
        let steps = program.plan["events"][&self.verb]
            .as_array()
            .ok_or_else(refused)?;
        let [guard, update] = steps.as_slice() else {
            return Err(refused());
        };
        let assignment = update["fields"].as_object().ok_or_else(refused)?;
        let allowed_update = json!({
            "op":"put","table":self.relation,"key":key,"fields":assignment
        });
        let allow = json!({
            "op":"require","test":{"$":"exists","table":self.relation,"key":key}
        });
        if guard != &allow
            || update != &allowed_update
            || assignment.len() != fields.len()
            || fields.keys().any(|field| {
                let expected = if field == &self.field {
                    args.clone()
                } else {
                    json!({"$":"get","table":self.relation,"key":key,"field":field})
                };
                assignment.get(field) != Some(&expected)
            })
        {
            return Err(refused());
        }
        Ok(())
    }

    fn input<'a>(&self, args: &'a Value) -> Option<(&'a str, bool)> {
        Some((
            args[&self.key_argument].as_str()?,
            args[&self.value_argument].as_bool()?,
        ))
    }
}

pub(super) fn adopt_legacy(db: &Connection, name: &str, program: &mut Program) -> Result<()> {
    if name != "checklist" {
        return Ok(());
    }
    let exact = program.digest == lifecycle::PLAN;
    let predecessor = !exact
        && db.query_row(
            "SELECT EXISTS(SELECT 1 FROM crr_plan_versions WHERE workload=?1 AND digest=?2)",
            params![name, lifecycle::PLAN],
            |row| row.get::<_, bool>(0),
        )?;
    if exact || predecessor {
        let binding = Declaration {
            verb: "check".into(),
            relation: "items".into(),
            field: "done".into(),
            key_argument: "id".into(),
            value_argument: "done".into(),
        };
        if program
            .boolean_undo
            .as_deref()
            .is_some_and(|declared| declared != &binding)
        {
            return Err(Failure::new(
                409,
                "Undo changes a previously installed binding",
            ));
        }
        program.legacy_undo = true;
        if exact || program.boolean_undo.is_some() {
            binding.verify(program)?;
            program.inferred_boolean_undo = program.boolean_undo.is_none();
            program.boolean_undo = Some(Box::new(binding));
        }
    }
    Ok(())
}

/// Import owner-scoped predecessor evidence before accepting requests.
pub(super) fn import_legacy_evidence(
    tx: &Transaction<'_>,
    workload: &str,
    program: &Program,
) -> Result<()> {
    if !program.legacy_undo {
        return Ok(());
    }
    let has_table = |name: &str| {
        tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?1)",
            [name],
            |row| row.get::<_, bool>(0),
        )
    };
    if has_table("crr_checklist_undo_receipts")? {
        tx.execute(
            "INSERT INTO crr_boolean_undo_receipts
             SELECT ?1,'',actor,event_id,request,status,response,ingress
             FROM crr_checklist_undo_receipts WHERE true
             ON CONFLICT(workload,scope,actor,event_id) DO NOTHING",
            [workload],
        )?;
    }
    if has_table("crr_checklist_event_changes")? {
        // The shared evidence table keys by host ingress. Store only evidence
        // backed by an event or inverse receipt in the imported scope.
        tx.execute(
            "INSERT INTO crr_boolean_event_changes
             SELECT old.ingress,old.row_key,old.before_done,old.after_done,old.direct_check
             FROM crr_checklist_event_changes AS old
             WHERE EXISTS (
                 SELECT 1 FROM receipts
                 WHERE ingress=old.ingress AND workload=?1 AND scope=''
             ) OR old.ingress IN (
                 SELECT ingress FROM crr_boolean_undo_receipts WHERE workload=?1 AND scope=''
             )
             ON CONFLICT(ingress,row_key) DO NOTHING",
            [workload],
        )?;
    }
    Ok(())
}

pub(super) enum Outcome {
    Restore(Map<String, Value>),
    Changed,
    Unavailable,
}

pub(super) fn allowed(tx: &Transaction<'_>, program: &Program, workload: &str) -> Result<bool> {
    // A public successor can replay this actor's receipt after the inferred
    // inverse expires. A new undo still needs a verified assignment.
    if (program.boolean_undo.is_none() && !program.legacy_undo)
        || program.private_space
        || !program.compiled.all_rows_visible()
        || super::has_cfc_metadata(tx)?
    {
        return Ok(false);
    }
    Ok(tx.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM spaces WHERE workload=?1 AND scope<>'')",
        [workload],
        |row| row.get(0),
    )?)
}

pub(super) struct Target<'a> {
    pub(super) workload: &'a str,
    pub(super) scope: &'a str,
    pub(super) program: &'a Program,
}

impl Target<'_> {
    pub(super) fn record(
        &self,
        tx: &Transaction<'_>,
        ingress: u64,
        patches: &Value,
        direct: bool,
    ) -> Result<()> {
        let Some(binding) = &self.program.boolean_undo else {
            return Ok(());
        };
        let invalid = || Failure::new(500, "Invalid patch for an undo-enabled relation");
        let patches = patches.as_array().ok_or_else(invalid)?;
        for patch in patches
            .iter()
            .filter(|patch| patch["table"] == binding.relation)
        {
            let key = patch["key"].as_str().ok_or_else(invalid)?;
            let after = (!patch["row"].is_null())
                .then(|| patch["row"][&binding.field].as_bool().ok_or_else(invalid))
                .transpose()?;
            let before = row_storage::seek(tx, self.workload, self.scope, &binding.relation, key)?
                .map(|row| row[&binding.field].as_bool().ok_or_else(invalid))
                .transpose()?;
            tx.execute(
                "INSERT INTO crr_boolean_event_changes VALUES(?,?,?,?,?)",
                params![ingress.to_be_bytes(), key, before, after, direct],
            )?;
        }
        Ok(())
    }

    fn event_change(
        &self,
        tx: &Transaction<'_>,
        ingress: &[u8; 8],
        key: &str,
    ) -> Result<Option<Change>> {
        let read = |row: &rusqlite::Row<'_>| {
            Ok(Change {
                before: row.get(0)?,
                after: row.get(1)?,
                direct: row.get(2)?,
            })
        };
        Ok(tx
            .query_row(
                "SELECT before_value,after_value,direct FROM crr_boolean_event_changes
                 WHERE ingress=?1 AND row_key=?2",
                params![ingress, key],
                read,
            )
            .optional()?)
    }

    fn later_changed(
        &self,
        tx: &Transaction<'_>,
        events: &[String],
        key: &str,
        batch_touched: bool,
    ) -> Result<bool> {
        let mut observed = false;
        for event in events {
            let Ok(position) = event.parse::<u64>() else {
                return Ok(true);
            };
            if let Some(change) = self.event_change(tx, &position.to_be_bytes(), key)? {
                observed = true;
                if change.before != change.after || self.program.legacy_undo {
                    return Ok(true);
                }
            }
        }
        // A historical batch may have no row-level evidence for its touches.
        Ok(batch_touched && !observed)
    }

    pub(super) fn prepare(
        &self,
        tx: &Transaction<'_>,
        actor: &str,
        undo: &Request,
    ) -> Result<Outcome> {
        let binding = self
            .program
            .boolean_undo
            .as_ref()
            .ok_or_else(|| Failure::internal("Missing verified undo binding"))?;
        let receipt: Option<(String, [u8; 8])> = tx
            .query_row(
                "SELECT request,ingress FROM receipts
             WHERE workload=?1 AND scope=?2 AND actor=?3 AND action=?4
             AND event_id=?5 AND status=200 AND length(ingress)=8",
                params![
                    self.workload,
                    self.scope,
                    actor,
                    binding.verb,
                    undo.original_event_id.to_string()
                ],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((request, ingress)) = receipt else {
            return Ok(Outcome::Unavailable);
        };
        let (action, input): (String, Value) = serde_json::from_str(&request)?;
        let Some((key, after)) = binding.input(&input).filter(|_| action == binding.verb) else {
            return Ok(Outcome::Unavailable);
        };
        let original = u64::from_be_bytes(ingress).to_string();
        let mut logs = tx.prepare_cached(
            "SELECT batch.events,batch.prior_rows,plan.digest FROM event_batches batch
             LEFT JOIN crr_batch_plan plan USING(sequence)
             WHERE batch.workload=?1 AND batch.scope=?2
             ORDER BY batch.sequence DESC LIMIT ?3",
        )?;
        let mut records = logs.query(params![self.workload, self.scope, LOOKBACK_BATCHES])?;
        let mut touched_later = false;
        while let Some(row) = records.next()? {
            let events: Vec<String> = serde_json::from_str(&row.get::<_, String>(0)?)?;
            let prior: Value = serde_json::from_str(&row.get::<_, String>(1)?)?;
            let previous = prior[&binding.relation].get(key);
            if let Some(index) = events.iter().position(|event| event == &original) {
                if row.get::<_, Option<String>>(2)?.as_deref() != Some(self.program.digest.as_str())
                {
                    return Ok(Outcome::Unavailable);
                }
                let before = match self.event_change(tx, &ingress, key)? {
                    Some(Change {
                        before: Some(before),
                        after: Some(written),
                        direct: true,
                    }) if written == after => {
                        touched_later |=
                            self.later_changed(tx, &events[index + 1..], key, false)?;
                        before
                    }
                    // Only the exact retained historical binding can use the
                    // old singleton image as evidence.
                    None if self.program.legacy_undo && events.len() == 1 => {
                        let Some(before) = previous.and_then(|row| row[&binding.field].as_bool())
                        else {
                            return Ok(Outcome::Unavailable);
                        };
                        if before == after {
                            return Ok(Outcome::Unavailable);
                        }
                        before
                    }
                    _ => return Ok(Outcome::Unavailable),
                };
                let current =
                    row_storage::seek(tx, self.workload, self.scope, &binding.relation, key)?;
                if touched_later
                    || current
                        .as_ref()
                        .and_then(|row| row[&binding.field].as_bool())
                        != Some(after)
                {
                    return Ok(Outcome::Changed);
                }
                return Ok(Outcome::Restore(Map::from_iter([
                    (binding.key_argument.clone(), Value::String(key.to_owned())),
                    (binding.value_argument.clone(), Value::Bool(before)),
                ])));
            }
            if previous.is_some() && !touched_later {
                touched_later = self.later_changed(tx, &events, key, true)?;
            }
        }
        Ok(Outcome::Unavailable)
    }

    pub(super) fn receipt(
        &self,
        tx: &Transaction<'_>,
        actor: &str,
        id: &str,
    ) -> Result<Option<(String, u16, String)>> {
        let read = |row: &rusqlite::Row<'_>| Ok((row.get(0)?, row.get(1)?, row.get(2)?));
        Ok(tx
            .query_row(
                "SELECT request,status,response FROM crr_boolean_undo_receipts
                 WHERE workload=?1 AND scope=?2 AND actor=?3 AND event_id=?4",
                params![self.workload, self.scope, actor, id],
                read,
            )
            .optional()?)
    }
}

struct Change {
    before: Option<bool>,
    after: Option<bool>,
    direct: bool,
}

pub(super) fn install(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE INDEX IF NOT EXISTS crr_partition_batch_history ON event_batches(workload,scope,sequence);
         DROP INDEX IF EXISTS crr_checklist_batch_history;
         CREATE TABLE IF NOT EXISTS crr_boolean_event_changes(
             ingress BLOB NOT NULL CHECK(length(ingress)=8),
             row_key TEXT NOT NULL, before_value INTEGER CHECK(before_value IN (0,1)),
             after_value INTEGER CHECK(after_value IN (0,1)), direct INTEGER NOT NULL CHECK(direct IN (0,1)),
             PRIMARY KEY(ingress,row_key)
         ) STRICT, WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS crr_boolean_undo_receipts(
             workload TEXT NOT NULL, scope TEXT NOT NULL,
             actor TEXT NOT NULL, event_id TEXT NOT NULL, request TEXT NOT NULL,
             status INTEGER NOT NULL, response TEXT NOT NULL, ingress BLOB NOT NULL CHECK(length(ingress)=8),
             PRIMARY KEY(workload,scope,actor,event_id)
         ) STRICT, WITHOUT ROWID;",
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::store::{Store, batch_tests::TempDirectory};

    #[test]
    fn same_batch_aba_skips_earlier_check_and_restores_latest_prior_value() {
        let folder = TempDirectory::new();
        let mut store = Store::open(&folder.0.join("undo.db"), Default::default()).unwrap();
        let mut program =
            Program::load(json!({"tables":{},"events":{},"view":{}}), false, false).unwrap();
        program.digest = lifecycle::PLAN.to_owned();
        program.boolean_undo = Some(Box::new(Declaration {
            verb: "check".into(),
            relation: "items".into(),
            field: "done".into(),
            key_argument: "id".into(),
            value_argument: "done".into(),
        }));
        program.legacy_undo = true;
        let target = Target {
            workload: "checklist",
            scope: "",
            program: &program,
        };
        let tx = store.db.transaction().unwrap();
        tx.execute(
            "INSERT INTO spaces VALUES('checklist','',?,0)",
            [lifecycle::PLAN],
        )
        .unwrap();
        let update = |done: bool| {
            let row = Map::from_iter([
                ("done".into(), json!(done)),
                ("title".into(), json!("Item")),
            ]);
            row_storage::write(&tx, "checklist", "", "items", "key", Some(&row)).unwrap();
        };
        update(false);
        let mut inputs = Vec::new();
        for (position, actor, done) in [
            (1u64, "first", true),
            (2, "second", false),
            (3, "second", true),
        ] {
            let event = uuid::Uuid::from_u128(position.into());
            target
                .record(
                    &tx,
                    position,
                    &json!([{"table":"items","key":"key","row":{"title":"Item","done":done}}]),
                    true,
                )
                .unwrap();
            update(done);
            tx.execute(
                "INSERT INTO receipts(workload,scope,actor,action,event_id,request,status,response,ingress)
                 VALUES('checklist','',?,'check',?,?,200,'{}',?)",
                params![actor, event.to_string(), json!(["check", {"id":"key","done":done}]).to_string(), position.to_be_bytes()],
            ).unwrap();
            inputs.push(Request {
                id: uuid::Uuid::new_v4(),
                original_event_id: event,
            });
        }
        tx.execute(
            "INSERT INTO event_batches(sequence,workload,scope,events,prior_rows)
             VALUES(1,'checklist','','[\"1\",\"2\",\"3\"]',?)",
            [json!({"items":{"key":{"title":"Item","done":false}}}).to_string()],
        )
        .unwrap();
        tx.execute(
            "INSERT INTO crr_batch_plan(sequence,digest) VALUES(1,?)",
            [lifecycle::PLAN],
        )
        .unwrap();
        assert!(matches!(
            target.prepare(&tx, "first", &inputs[0]).unwrap(),
            Outcome::Changed
        ));
        assert!(matches!(
            target.prepare(&tx, "first", &inputs[2]).unwrap(),
            Outcome::Unavailable
        ));
        let Outcome::Restore(args) = target.prepare(&tx, "second", &inputs[2]).unwrap() else {
            panic!("latest check should use its own before value");
        };
        assert_eq!(args["done"], false);
        tx.execute("DELETE FROM crr_boolean_event_changes", [])
            .unwrap();
        assert!(matches!(
            target.prepare(&tx, "first", &inputs[0]).unwrap(),
            Outcome::Unavailable
        ));
        tx.execute(
            "UPDATE event_batches SET events=? WHERE sequence=1",
            [r#"["1"]"#],
        )
        .unwrap();
        assert!(matches!(
            target.prepare(&tx, "first", &inputs[0]).unwrap(),
            Outcome::Restore(_)
        ));
        tx.execute(
            "WITH RECURSIVE recent(n) AS (
                 VALUES(2) UNION ALL SELECT n+1 FROM recent WHERE n<=?1
             ) INSERT INTO event_batches(sequence,workload,scope,events,prior_rows)
               SELECT n,'checklist','','[]','{}' FROM recent",
            [LOOKBACK_BATCHES],
        )
        .unwrap();
        assert!(matches!(
            target.prepare(&tx, "first", &inputs[0]).unwrap(),
            Outcome::Unavailable
        ));
    }
}
