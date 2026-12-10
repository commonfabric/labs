//! SQLite-backed turns. The evaluator alone constructs row patches and views.

use commonfabric_core_engine::CompiledPlan;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::Path};
use uuid::Uuid;

use crate::{Failure, Result};

pub(crate) struct Program {
    pub(crate) plan: Value,
    compiled: CompiledPlan,
    digest: String,
    private_space: bool,
    predict: bool,
}

impl Program {
    pub(crate) fn load(
        plan: Value,
        private_space: bool,
        predict: bool,
    ) -> std::result::Result<Self, String> {
        let digest = hash(plan.to_string().as_bytes());
        let compiled = CompiledPlan::compile(plan.clone())?;
        let predict = predict && compiled.all_rows_visible();
        Ok(Self {
            plan,
            compiled,
            digest,
            private_space,
            predict,
        })
    }
}

fn hash(input: &[u8]) -> String {
    format!("{:x}", Sha256::digest(input))
}

pub(crate) struct Store {
    db: Connection,
    pub(crate) programs: BTreeMap<String, Program>,
}

#[derive(Clone)]
pub(crate) struct Change {
    pub(crate) workload: String,
    /// Empty for the shared local workspace; the Home partition is per principal.
    pub(crate) scope: String,
}

pub(crate) struct Turn {
    pub(crate) reply: Value,
    pub(crate) status: u16,
    pub(crate) change: Option<Change>,
}

impl Store {
    pub(crate) fn open(path: &Path, programs: BTreeMap<String, Program>) -> Result<Self> {
        let db = Connection::open(path)?;
        db.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=FULL;
             PRAGMA fullfsync=ON;
             PRAGMA foreign_keys=ON;
             CREATE TABLE IF NOT EXISTS sessions(
               token_hash TEXT PRIMARY KEY, actor TEXT UNIQUE NOT NULL
             );
             CREATE TABLE IF NOT EXISTS spaces(
               workload TEXT NOT NULL, scope TEXT NOT NULL, plan_hash TEXT NOT NULL,
               revision INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(workload,scope)
             );
             CREATE TABLE IF NOT EXISTS rows(
               workload TEXT NOT NULL, scope TEXT NOT NULL, relation TEXT NOT NULL,
               row_key TEXT NOT NULL, body TEXT NOT NULL,
               PRIMARY KEY(workload,scope,relation,row_key),
               FOREIGN KEY(workload,scope) REFERENCES spaces(workload,scope)
             );
             CREATE TABLE IF NOT EXISTS receipts(
               workload TEXT NOT NULL, scope TEXT NOT NULL, actor TEXT NOT NULL,
               event_id TEXT NOT NULL, request TEXT NOT NULL, status INTEGER NOT NULL,
               response TEXT NOT NULL, PRIMARY KEY(workload,scope,actor,event_id),
               FOREIGN KEY(workload,scope) REFERENCES spaces(workload,scope)
             );",
        )?;
        Ok(Self { db, programs })
    }

    pub(crate) fn principal(&self, cookie: Option<&str>) -> Result<Option<String>> {
        let Some(cookie) = cookie.filter(|s| s.len() == 64) else {
            return Ok(None);
        };
        Ok(self
            .db
            .query_row(
                "SELECT actor FROM sessions WHERE token_hash=?1",
                [hash(cookie.as_bytes())],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub(crate) fn register(&self) -> Result<(String, String)> {
        let actor = Uuid::new_v4().to_string();
        let cookie = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        self.db.execute(
            "INSERT INTO sessions(token_hash,actor) VALUES (?1,?2)",
            params![hash(cookie.as_bytes()), actor],
        )?;
        Ok((actor, cookie))
    }

    /// A private room link must be present in the viewer's own Home projection.
    pub(crate) fn instance_scope(
        &mut self,
        name: &str,
        actor: &str,
        instance: Option<Uuid>,
    ) -> Result<Option<String>> {
        let Some(id) = instance else { return Ok(None) };
        if name != "fabrichat" {
            return Err(Failure::new(404, "Unknown instance"));
        }
        let directory = self.turn("home", actor, None, None)?;
        let key = id.to_string();
        let present = directory.reply["view"]["privateRooms"]
            .as_array()
            .is_some_and(|rows| {
                rows.iter()
                    .any(|row| row["$key"].as_str() == Some(key.as_str()))
            });
        if !present {
            return Err(Failure::new(404, "Unknown instance"));
        }
        Ok(Some(format!("{actor}/{id}")))
    }

    pub(crate) fn turn(
        &mut self,
        name: &str,
        actor: &str,
        instance: Option<&str>,
        event: Option<&crate::Event>,
    ) -> Result<Turn> {
        let program = self
            .programs
            .get(name)
            .ok_or_else(|| Failure::new(404, "Unknown workload"))?;
        let scope = instance.unwrap_or(if program.private_space { actor } else { "" });
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut revision = open_space(&tx, name, scope, program)?;
        let context = json!({"id":actor,"role":"writer"});
        if let Some(event) = event {
            let request = json!([event.action, event.args]).to_string();
            let prior: Option<(String,u16,String)> = tx.query_row(
                "SELECT request,status,response FROM receipts WHERE workload=? AND scope=? AND actor=? AND event_id=?",
                params![name,scope,actor,event.id.to_string()], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?))
            ).optional()?;
            if let Some((saved, status, reply)) = prior {
                if request != saved {
                    return Err(Failure::new(
                        409,
                        "Event ID was already used with different input",
                    ));
                }
                return Ok(Turn {
                    reply: serde_json::from_str(&reply)?,
                    status,
                    change: None,
                });
            }
            let output = program
                .compiled
                .evaluate(json!({"op":"event","snapshot": snapshot(&tx,name,scope)?,
                "actor":context,"event":event.action,"args":event.args,"id":event.id.to_string()}));
            let (reply, status, changed) = if output["ok"] == true {
                let changed = apply(&tx, name, scope, &output["patches"])?;
                if changed {
                    revision += 1;
                    tx.execute(
                        "UPDATE spaces SET revision=? WHERE workload=? AND scope=?",
                        params![revision, name, scope],
                    )?;
                }
                (json!({"ok":true,"revision":revision}), 200, changed)
            } else {
                (
                    json!({"ok":false,"error":output["error"],"revision":revision}),
                    422,
                    false,
                )
            };
            tx.execute(
                "INSERT INTO receipts VALUES (?,?,?,?,?,?,?)",
                params![
                    name,
                    scope,
                    actor,
                    event.id.to_string(),
                    request,
                    status,
                    reply.to_string()
                ],
            )?;
            tx.commit()?;
            return Ok(Turn {
                reply,
                status,
                change: changed.then(|| Change {
                    workload: name.to_owned(),
                    scope: scope.to_owned(),
                }),
            });
        }
        let output = program
            .compiled
            .evaluate(json!({"op":"read","snapshot":snapshot(&tx,name,scope)?,"actor":context}));
        require_success(&output)?;
        let mut reply =
            json!({"ok":true,"revision":revision,"view":output["view"],"actor":context});
        // Only a plan whose full prediction inputs are public may send them to a worker.
        if program.predict {
            reply["prediction"] = json!({"actor":context,"snapshot":output["snapshot"]});
        }
        tx.commit()?;
        Ok(Turn {
            reply,
            status: 200,
            change: None,
        })
    }
}

fn require_success(output: &Value) -> Result<()> {
    if output["ok"] != true {
        eprintln!(
            "Core rejected a trusted plan or stored state: {}",
            output["error"]
        );
        return Err(Failure::new(500, "The engine could not open the workload"));
    }
    Ok(())
}

fn open_space(tx: &Transaction<'_>, name: &str, scope: &str, program: &Program) -> Result<i64> {
    let existing: Option<(String, i64)> = tx
        .query_row(
            "SELECT plan_hash,revision FROM spaces WHERE workload=? AND scope=?",
            params![name, scope],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    if let Some((digest, revision)) = existing {
        if digest != program.digest {
            return Err(Failure::new(
                409,
                "Stored rows belong to a different plan version",
            ));
        }
        return Ok(revision);
    }
    let result = program.compiled.evaluate(
        json!({"op":"initialize","snapshot":{},"actor":{"id":"fixture-owner","role":"owner"}}),
    );
    require_success(&result)?;
    tx.execute(
        "INSERT INTO spaces(workload,scope,plan_hash) VALUES (?,?,?)",
        params![name, scope, program.digest],
    )?;
    apply(tx, name, scope, &result["patches"])?;
    Ok(0)
}

fn snapshot(tx: &Transaction<'_>, name: &str, scope: &str) -> Result<Value> {
    let mut query = tx.prepare("SELECT relation,row_key,body FROM rows WHERE workload=? AND scope=? ORDER BY relation,row_key")?;
    let mut cursor = query.query(params![name, scope])?;
    let mut tables = BTreeMap::<String, Map<String, Value>>::new();
    while let Some(row) = cursor.next()? {
        let body: String = row.get(2)?;
        tables
            .entry(row.get(0)?)
            .or_default()
            .insert(row.get(1)?, serde_json::from_str(&body)?);
    }
    Ok(serde_json::to_value(tables)?)
}

fn apply(tx: &Transaction<'_>, name: &str, scope: &str, patches: &Value) -> Result<bool> {
    let malformed = || Failure::new(500, "Invalid patch from the engine");
    let items = patches.as_array().ok_or_else(malformed)?;
    for patch in items {
        let relation = patch["table"].as_str().ok_or_else(malformed)?;
        let key = patch["key"].as_str().ok_or_else(malformed)?;
        match patch.get("row") {
            Some(Value::Null) => {
                tx.execute(
                    "DELETE FROM rows WHERE workload=? AND scope=? AND relation=? AND row_key=?",
                    params![name, scope, relation, key],
                )?;
            }
            Some(row) if row.is_object() => {
                tx.execute("INSERT INTO rows VALUES (?,?,?,?,?) ON CONFLICT(workload,scope,relation,row_key) DO UPDATE SET body=excluded.body",params![name,scope,relation,key,row.to_string()])?;
            }
            _ => return Err(malformed()),
        }
    }
    Ok(!items.is_empty())
}
