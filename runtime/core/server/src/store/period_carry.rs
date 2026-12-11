//! Retained evidence for a stopped, field-checked civil-period row carry.

use rusqlite::{Connection, Transaction, params};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    Program, civil_calendar, row_storage,
    view_clock::{MILLIS_PER_DAY, host_millis},
};
use crate::{Failure, Result};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Recipe {
    pub(super) from: String,
    pub(super) to: String,
    source: String,
    target: String,
    identity: String,
    day: String,
    round: String,
    referenced_relation: Option<String>,
    enum_field: Option<String>,
    #[serde(default)]
    allowed: Vec<String>,
}

fn refused() -> Failure {
    Failure::new(
        409,
        "A civil-period carry requires a checked public issuer transition",
    )
}

impl Recipe {
    pub(super) fn selected(
        old: &Program,
        next: &Program,
        declaration: &Value,
    ) -> Result<Option<Self>> {
        let recipe: Self = serde_json::from_value(declaration.clone()).map_err(|_| refused())?;
        if recipe.from != old.digest && old.display.get("periodCarry") == Some(declaration) {
            return Ok(None);
        }
        recipe.verify(old, next)?;
        Ok(Some(recipe))
    }

    pub(super) fn historical_lunch(old: &Program, next: &Program) -> Result<Self> {
        let recipe = Self {
            from: old.digest.clone(),
            to: next.digest.clone(),
            source: "votes".into(),
            target: "periodVotes".into(),
            identity: "optionId".into(),
            day: "day".into(),
            round: "round".into(),
            referenced_relation: Some("options".into()),
            enum_field: Some("color".into()),
            allowed: ["red", "yellow", "green"].map(str::to_owned).into(),
        };
        // A retained V6 declared an empty dated relation in the same immutable plan.
        recipe.verify(old, next)?;
        Ok(recipe)
    }

    fn verify(&self, old: &Program, next: &Program) -> Result<()> {
        if self.from != old.digest
            || self.to != next.digest
            || old.digest == next.digest
            || old.private_space
            || next.private_space
            || !next.civil_calendar
            || old.plan["tables"].get(&self.target).is_some()
            || old.plan["tables"][&self.source] != next.plan["tables"][&self.source]
            || self.identity == "issuer"
            || self.day == self.round
        {
            return Err(refused());
        }
        let source = &old.plan["tables"][&self.source];
        let target = &next.plan["tables"][&self.target];
        if [source, target]
            .into_iter()
            .any(|table| table["read"] != "all" || table["write"] != "issuer")
        {
            return Err(refused());
        }
        let old_fields = source["fields"].as_object().ok_or_else(refused)?;
        let new_fields = target["fields"].as_object().ok_or_else(refused)?;
        if old_fields
            .get(&self.identity)
            .is_none_or(|kind| kind != "string")
            || old_fields.get("issuer").is_none_or(|kind| kind != "string")
            || old_fields
                .values()
                .any(|kind| !matches!(kind.as_str(), Some("string" | "integer" | "boolean")))
            || old_fields
                .iter()
                .any(|(field, kind)| new_fields.get(field) != Some(kind))
            || old_fields.contains_key(&self.day)
            || old_fields.contains_key(&self.round)
            || new_fields.len() != old_fields.len() + 2
            || new_fields
                .get(&self.day)
                .is_none_or(|kind| kind != "integer")
            || new_fields
                .get(&self.round)
                .is_none_or(|kind| kind != "integer")
            || next.plan["initial"][&self.target]
                .as_object()
                .is_some_and(|rows| !rows.is_empty())
        {
            return Err(refused());
        }
        if self.referenced_relation.as_ref().is_some_and(|relation| {
            let prior = &old.plan["tables"][relation];
            prior["read"] != "all" || prior != &next.plan["tables"][relation]
        }) || match &self.enum_field {
            Some(field) => {
                self.allowed.is_empty()
                    || self.allowed.len() > 32
                    || old_fields.get(field).is_none_or(|kind| kind != "string")
            }
            None => !self.allowed.is_empty(),
        } {
            return Err(refused());
        }
        Ok(())
    }

    pub(super) fn apply(
        &self,
        tx: &Transaction<'_>,
        workload: &str,
        old: &Program,
    ) -> Result<Value> {
        let revision = tx.query_row(
            "SELECT revision FROM spaces WHERE workload=?1 AND scope=''",
            [workload],
            |row| row.get(0),
        )?;
        let (_, clock) = civil_calendar::observe(tx, workload, "", host_millis()?, revision)?;
        let day = clock.day_start / MILLIS_PER_DAY;
        let fields = old.plan["tables"][&self.source]["fields"]
            .as_object()
            .ok_or_else(refused)?;
        let mut marks = 0;
        let malformed = || Failure::new(409, "Cannot carry a malformed legacy issuer row");
        row_storage::visit(
            tx,
            workload,
            "",
            Some(&self.source),
            |_, old_key, source| {
                let mut row = source.decode()?;
                if row.len() != fields.len()
                    || fields.iter().any(|(name, kind)| match kind.as_str() {
                        Some("string") => !row.get(name).is_some_and(Value::is_string),
                        Some("integer") => row.get(name).and_then(Value::as_i64).is_none(),
                        Some("boolean") => !row.get(name).is_some_and(Value::is_boolean),
                        _ => true,
                    })
                {
                    return Err(malformed());
                }

                let issuer = row
                    .get("issuer")
                    .and_then(Value::as_str)
                    .ok_or_else(malformed)?;
                let identity = row
                    .get(&self.identity)
                    .and_then(Value::as_str)
                    .ok_or_else(malformed)?;
                let canonical_key = json!([issuer, identity]).to_string();
                if issuer.is_empty()
                    || canonical_key.as_str() != old_key
                    || self.enum_field.as_ref().is_some_and(|field| {
                        row.get(field)
                            .and_then(Value::as_str)
                            .is_none_or(|value| !self.allowed.iter().any(|entry| entry == value))
                    })
                {
                    return Err(malformed());
                }
                if let Some(relation) = &self.referenced_relation
                    && row_storage::seek(tx, workload, "", relation, identity)?.is_none()
                {
                    return Ok(true);
                }
                let target = json!([issuer, identity, day, 0]).to_string();
                if row_storage::seek(tx, workload, "", &self.target, &target)?.is_some() {
                    return Err(Failure::new(
                        409,
                        "A dated mark already occupies a carry key",
                    ));
                }
                row.insert(self.day.clone(), json!(day));
                row.insert(self.round.clone(), json!(0));
                row_storage::write(tx, workload, "", &self.target, &target, Some(&row))?;
                tx.execute(
                "INSERT INTO crr_period_carries(workload,scope,relation,row_key,source_relation,source_key,carried_day)
                 VALUES (?1,'',?2,?3,?4,?5,?6)",
                params![workload, self.target, target, self.source, old_key, day],
            )?;
                marks += 1;
                Ok(true)
            },
        )?;
        Ok(json!({"day":day,"marks":marks}))
    }
}

pub(super) fn install(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS crr_period_carries(
           workload TEXT NOT NULL, scope TEXT NOT NULL, relation TEXT NOT NULL, row_key TEXT NOT NULL,
           source_relation TEXT NOT NULL, source_key TEXT NOT NULL,
           carried_day INTEGER NOT NULL CHECK(carried_day>0),
           superseded INTEGER NOT NULL DEFAULT 0 CHECK(superseded IN(0,1)),
           PRIMARY KEY(workload,scope,relation,row_key),
           UNIQUE(workload,scope,relation,source_relation,source_key)
         ) STRICT, WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS crr_pending_period_carry
           ON crr_period_carries(workload,scope) WHERE superseded=0;"
    )?;
    Ok(())
}

pub(super) fn mark_superseded(
    tx: &Transaction<'_>,
    workload: &str,
    scope: &str,
    patches: &Value,
) -> Result<()> {
    if !tx.prepare_cached(
        "SELECT 1 FROM crr_period_carries WHERE workload=?1 AND scope=?2 AND superseded=0 LIMIT 1"
    )?.exists(params![workload, scope])? {
        return Ok(());
    }
    let malformed = || Failure::new(500, "Invalid patch from the engine");
    let mut update = tx.prepare_cached(
        "UPDATE crr_period_carries SET superseded=1
         WHERE workload=?1 AND scope=?2 AND relation=?3 AND row_key=?4 AND superseded=0",
    )?;
    for patch in patches.as_array().ok_or_else(malformed)? {
        let relation = patch["table"].as_str().ok_or_else(malformed)?;
        let key = patch["key"].as_str().ok_or_else(malformed)?;
        update.execute(params![workload, scope, relation, key])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supersedes_only_the_committed_patch_in_its_workload_and_scope() {
        let mut db = Connection::open_in_memory().unwrap();
        install(&db).unwrap();
        db.execute_batch(
            "INSERT INTO crr_period_carries VALUES
              ('first','','dated','key','old','key',20600,0),
              ('first','private','dated','key','old','key',20600,0),
              ('second','','dated','key','old','key',20600,0),
              ('first','','other','key','old','key',20600,0);",
        )
        .unwrap();
        let patch = json!([{"table":"dated","key":"key","row":null}]);
        let tx = db.transaction().unwrap();
        mark_superseded(&tx, "first", "", &patch).unwrap();
        tx.rollback().unwrap();
        let tx = db.transaction().unwrap();
        mark_superseded(&tx, "first", "", &patch).unwrap();
        tx.commit().unwrap();
        let mutated: (String, String, String, i64) = db
            .query_row(
                "SELECT workload,scope,relation,carried_day FROM crr_period_carries WHERE superseded=1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert_eq!(mutated, ("first".into(), "".into(), "dated".into(), 20600));
        let count: i64 = db
            .query_row(
                "SELECT count(*) FROM crr_period_carries WHERE superseded=1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 1);
    }
}
