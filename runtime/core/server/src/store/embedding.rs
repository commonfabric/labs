//! Maintains the public index for explicitly event-owned embedding requests.

use std::collections::BTreeMap;

use commonfabric_core_engine::Nearest;
use commonfabric_core_oplib::vector::Metric;
use commonfabric_core_store::vectors::{self, Entry};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Change, Program, Session, Turn, hash, row_storage};
use crate::{
    Event, Failure, Result,
    effects::embedding::{MAX_DIMENSION, Profile, Request, Response, SINK},
};

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Declaration {
    relation: String,
    key: String,
    text: String,
    write: String,
    remove: String,
    output: String,
    target: Vec<f64>,
    limit: usize,
}

impl Declaration {
    pub(super) fn verify(&self, program: &Program) -> Result<()> {
        let bad = || Failure::new(422, "Unsupported event-owned embedding binding");
        if program.private_space
            || program.predict
            || !program.layouts.is_empty()
            || !program.child_bindings.is_empty()
            || self.key == self.text
            || self.write == self.remove
            || !(1..=MAX_DIMENSION).contains(&self.target.len())
            || !(1..=200).contains(&self.limit)
            || ![
                &self.relation,
                &self.key,
                &self.text,
                &self.write,
                &self.remove,
                &self.output,
            ]
            .into_iter()
            .all(|name| {
                !name.is_empty()
                    && name.len() <= 64
                    && name.as_str() != "__proto__"
                    && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
            })
        {
            return Err(bad());
        }
        let tables = json!({(&self.relation):{
            "fields":{(&self.key):"string",(&self.text):"string"},
            "read":"all","write":"writer"
        }});
        let write = json!({
            "op":"put","table":self.relation,"key":{"$":"arg","name":self.key},
            "fields":{
                (&self.key):{"$":"arg","name":self.key},
                (&self.text):{"$":"arg","name":self.text}
            }
        });
        let delete = json!([{
            "op":"delete","table":self.relation,"key":{"$":"arg","name":self.key}
        }]);
        let steps = program.plan["events"][&self.write]
            .as_array()
            .ok_or_else(bad)?;
        if program.plan["tables"] != tables
            || program.plan["initial"] != json!({})
            || program.plan["events"]
                .as_object()
                .map(|events| events.len())
                != Some(2)
            || steps.len() != 2
            || steps[0] != write
            || steps[1]["op"] != "schedule"
            || steps[1]["sink"] != "loopback-embedding"
            || steps[1]["payload"] != json!({"$":"arg","name":self.text})
            || program.plan["events"][&self.remove] != delete
            || program.plan["view"] != json!({(&self.output):null})
            || self
                .target
                .iter()
                .any(|value| !value.is_finite() || !(*value as f32).is_finite())
        {
            return Err(bad());
        }
        Ok(())
    }

    pub(super) fn request(
        &self,
        event: &Event,
        text: String,
        profile: &Profile,
    ) -> Result<(String, Request)> {
        let key = event.args[&self.key]
            .as_str()
            .filter(|key| !key.is_empty() && key.len() <= 128)
            .ok_or_else(|| Failure::new(422, "Invalid embedding row key"))?;
        if event.action != self.write
            || event.args[&self.text].as_str() != Some(&text)
            || text.is_empty()
            || text.len() > 8 * 1024
            || !self.supports(profile)
        {
            return Err(Failure::new(422, "Invalid embedding text or bound profile"));
        }
        Ok((
            key.to_owned(),
            Request {
                profile: profile.clone(),
                text,
            },
        ))
    }

    fn supports(&self, profile: &Profile) -> bool {
        profile.dimension == self.target.len()
    }
}

/// Retain the executable identity of a pre-binding store so its receipts and
/// vector index continue to address the same admitted plan.
pub(super) fn restore_identity(program: &mut Program, persisted: &str) -> Result<()> {
    if program.digest == persisted || program.embedding.is_none() {
        return Ok(());
    }
    let mut legacy = program.plan.clone();
    let removed = legacy
        .as_object_mut()
        .and_then(|plan| plan.remove("embedding"));
    if removed.is_none() || hash(legacy.to_string().as_bytes()) != persisted {
        return Err(Failure::new(
            409,
            "Conflicting installed embedding identity",
        ));
    }
    program.plan = legacy;
    program.digest = persisted.to_owned();
    Ok(())
}

pub(super) fn pin(db: &Connection, workload: &str, program: &Program) -> Result<()> {
    let bound = program.embedding.as_ref().map(|binding| {
        hash(
            json!(["embedding-binding/v1", program.digest, binding])
                .to_string()
                .as_bytes(),
        )
    });
    let old: Option<String> = db
        .query_row(
            "SELECT binding FROM crr_embedding_bindings WHERE workload=?1",
            [workload],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(old) = old {
        if bound.as_deref() != Some(old.as_str()) {
            return Err(Failure::new(409, "Conflicting installed embedding binding"));
        }
    } else if let Some(bound) = bound {
        db.execute(
            "INSERT INTO crr_embedding_bindings VALUES(?1,?2)",
            params![workload, bound],
        )?;
    }
    Ok(())
}

pub(super) fn install(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS crr_embedding_bindings(
            workload TEXT PRIMARY KEY, binding TEXT NOT NULL
         ) STRICT, WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS crr_embedding_jobs(
            id TEXT PRIMARY KEY REFERENCES crr_outbox(id),
            workload TEXT NOT NULL, row_key TEXT NOT NULL, model TEXT NOT NULL,
            dimension INTEGER NOT NULL, generation INTEGER NOT NULL,
            text_hash TEXT NOT NULL
         ) STRICT, WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS crr_embedding_current(
            workload TEXT NOT NULL, row_key TEXT NOT NULL,
            id TEXT NOT NULL REFERENCES crr_embedding_jobs(id), index_id TEXT,
            PRIMARY KEY(workload,row_key)
         ) STRICT, WITHOUT ROWID;",
    )?;
    Ok(())
}

fn generation(tx: &Transaction<'_>) -> Result<i64> {
    Ok(tx.query_row(
        "SELECT generation FROM writer_meta WHERE singleton=1",
        [],
        |row| row.get(0),
    )?)
}

fn index(name: &str, program: &Program, profile: &Profile, generation: i64) -> String {
    json!([
        "embedding",
        name,
        program.digest,
        profile.model,
        profile.dimension,
        generation
    ])
    .to_string()
}

fn invalidate(tx: &Transaction<'_>, name: &str, key: &str) -> Result<()> {
    let old: Option<Option<String>> = tx
        .query_row(
            "DELETE FROM crr_embedding_current WHERE workload=? AND row_key=? RETURNING index_id",
            params![name, key],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(index) = old.flatten() {
        vectors::remove(tx, &index, key)?;
    }
    Ok(())
}

pub(super) fn stage(
    tx: &Transaction<'_>,
    id: &str,
    workload: &str,
    key: &str,
    req: &Request,
) -> Result<()> {
    tx.execute(
        "INSERT INTO crr_embedding_jobs VALUES(?,?,?,?,?,?,?)",
        params![
            id,
            workload,
            key,
            req.profile.model,
            req.profile.dimension,
            generation(tx)?,
            hash(req.text.as_bytes())
        ],
    )?;
    invalidate(tx, workload, key)?;
    tx.execute(
        "INSERT INTO crr_embedding_current VALUES(?,?,?,NULL)",
        params![workload, key, id],
    )?;
    Ok(())
}

pub(super) fn remove_deleted(tx: &Transaction<'_>, workload: &str, patches: &Value) -> Result<()> {
    let patches = patches
        .as_array()
        .ok_or_else(|| Failure::new(500, "Invalid embedding row patches"))?;
    for patch in patches {
        if patch["row"].is_null() {
            let key = patch["key"]
                .as_str()
                .ok_or_else(|| Failure::new(500, "Invalid embedding row key"))?;
            invalidate(tx, workload, key)?;
        }
    }
    Ok(())
}

pub(super) fn dispatchable(
    tx: &Transaction<'_>,
    id: &str,
    profile: Option<&Profile>,
) -> Result<bool> {
    let Some(profile) = profile else {
        return Ok(false);
    };
    if super::has_cfc_metadata(tx)? {
        return Ok(false);
    }
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM crr_embedding_jobs j JOIN crr_embedding_current c USING(id)
         WHERE id=? AND model=? AND dimension=? AND generation=?)",
        params![id, profile.model, profile.dimension, generation(tx)?],
        |row| row.get(0),
    )?)
}

pub(super) fn finish(
    tx: &Transaction<'_>,
    id: &str,
    profile: Option<&Profile>,
    programs: &BTreeMap<String, Program>,
) -> Result<Option<Change>> {
    let current = tx
        .query_row(
            "SELECT j.workload,j.row_key,j.text_hash,r.body
         FROM crr_embedding_current c JOIN crr_embedding_jobs j USING(id)
         JOIN crr_effect_response r USING(id) JOIN crr_outbox o USING(id)
         WHERE id=? AND c.index_id IS NULL AND r.kind='record' AND o.sink=?
           AND EXISTS(SELECT 1 FROM sessions WHERE actor=o.actor)
           AND NOT EXISTS(SELECT 1 FROM session_observers WHERE actor=o.actor)",
            params![id, SINK],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            },
        )
        .optional()?;
    let Some(((name, key, text_hash, body), profile)) = current.zip(profile) else {
        return Ok(None);
    };
    if !dispatchable(tx, id, Some(profile))? {
        return Ok(None);
    }
    let Some(program) = programs.get(&name) else {
        return Ok(None);
    };
    let Some(binding) = program
        .embedding
        .as_ref()
        .filter(|binding| binding.supports(profile))
    else {
        return Ok(None);
    };
    let Some(row) = row_storage::seek(tx, &name, "", &binding.relation, &key)? else {
        return Ok(None);
    };
    if row
        .get(&binding.text)
        .and_then(Value::as_str)
        .is_none_or(|text| hash(text.as_bytes()) != text_hash)
    {
        return Ok(None);
    }
    let response: Response = serde_json::from_str(&body)?;
    let Some(vector) = (response.profile == *profile)
        .then(|| profile.vector(&response.vector))
        .flatten()
    else {
        return Err(Failure::new(500, "Invalid retained embedding"));
    };
    let index = index(&name, program, profile, generation(tx)?);
    vectors::put(
        tx,
        Entry {
            index: &index,
            key: &key,
            class: 0,
            position: 0,
            vector: &vector,
        },
    )?;
    tx.execute(
        "UPDATE crr_embedding_current SET index_id=? WHERE id=?",
        params![index, id],
    )?;
    tx.execute(
        "UPDATE spaces SET revision=revision+1 WHERE workload=? AND scope=''",
        [&name],
    )?;
    Ok(Some(Change {
        workload: name,
        scope: String::new(),
    }))
}

pub(super) fn read(
    tx: &Transaction<'_>,
    name: &str,
    program: &Program,
    binding: &Declaration,
    actor: &Session,
    profile: Option<&Profile>,
    cache: &mut super::nearest::Cache,
) -> Result<(Change, Turn)> {
    let mut hits = Vec::new();
    let public = !super::has_cfc_metadata(tx)?;
    if public && let Some(profile) = profile.filter(|profile| binding.supports(profile)) {
        let index = index(name, program, profile, generation(tx)?);
        let neighbors = cache.query(tx, index, Metric::Euclidean, binding.limit, || {
            profile
                .vector(&binding.target)
                .ok_or_else(|| Failure::new(500, "Invalid embedding search target"))
        })?;
        for neighbor in neighbors.iter() {
            let row = row_storage::seek(tx, name, "", &binding.relation, &neighbor.key)?
                .ok_or_else(|| Failure::new(500, "Missing embedding source row"))?;
            hits.push(Nearest::hit(&neighbor.key, &row, neighbor.distance));
        }
    }
    let revision = if public {
        tx.query_row(
            "SELECT revision FROM spaces WHERE workload=? AND scope=''",
            [name],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or(0i64)
    } else {
        0i64
    };
    Ok((
        Change {
            workload: name.into(),
            scope: String::new(),
        },
        Turn {
            status: 200,
            change: None,
            reply: json!({"ok":true,"revision":revision,"actor":actor,"view":{(&binding.output): hits}}),
        },
    ))
}
