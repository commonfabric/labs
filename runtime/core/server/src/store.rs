//! SQLite-backed turns. The evaluator alone constructs row patches and views.

mod batch_log;
#[cfg(test)]
mod crash_tests;
mod event_source;
mod ingress;
mod windows;
use commonfabric_core_ir::identity::{Cause, SiteId, SpaceIdentity};
use ingress::Writer;
#[cfg(test)]
mod batch_tests;
#[cfg(test)]
mod lunch_batch_tests;
#[cfg(test)]
mod shared_view_tests;
use batch_log::BatchLog;

use commonfabric_core_engine::{CompiledPlan, PreparedView};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};
use uuid::Uuid;

use crate::{Failure, InstanceId, Result, sequencer::Admission};

pub(crate) struct Program {
    pub(crate) plan: Value,
    compiled: Arc<CompiledPlan>,
    digest: String,
    private_space: bool,
    predict: bool,
    windows: Option<Vec<windows::WindowRead>>,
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
            compiled: Arc::new(compiled),
            digest,
            private_space,
            predict,
            windows: None,
        })
    }
}

fn hash(input: &[u8]) -> String {
    format!("{:x}", Sha256::digest(input))
}

type SharedViews = BTreeMap<String, (i64, PreparedView)>;

pub(crate) struct Store {
    shared_views: SharedViews,
    db: Connection,
    writer: Writer,
    path: PathBuf,
    pub(crate) needs_reopen: bool,
    pub(crate) programs: BTreeMap<String, Program>,
}

#[derive(Clone, Eq, PartialEq, Ord, PartialOrd)]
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
    pub(crate) fn open(path: &Path, mut programs: BTreeMap<String, Program>) -> Result<Self> {
        // Resolve directory and file symlinks so aliases share the writer lock.
        let path = if path.exists() {
            path.canonicalize().map_err(Failure::internal)?
        } else {
            let parent = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            parent.canonicalize().map_err(Failure::internal)?.join(
                path.file_name()
                    .ok_or_else(|| Failure::new(500, "Missing database filename"))?,
            )
        };
        #[cfg(unix)]
        if path.exists() {
            use std::os::unix::fs::MetadataExt;
            if path.metadata().map_err(Failure::internal)?.nlink() != 1 {
                return Err(Failure::new(
                    500,
                    "The row database has multiple hard links",
                ));
            }
        }
        let lock = Writer::lock(&path)?;
        let mut db = Self::connection(&path)?;
        let writer = Writer::open(lock, &path, &mut db)?;
        for (name, program) in &mut programs {
            if !program.predict
                && let Some(windows) = program.compiled.public_windows()
            {
                program.windows = windows
                    .into_iter()
                    .map(|w| windows::WindowRead::compile(name, w))
                    .collect();
                for window in program.windows.iter().flatten() {
                    window.install(&db)?;
                }
            }
        }
        Ok(Self {
            db,
            writer,
            shared_views: SharedViews::new(),
            path,
            needs_reopen: false,
            programs,
        })
    }

    pub(crate) fn reopen(&mut self) -> Result<()> {
        self.db = Self::connection(&self.path)?;
        self.shared_views.clear();
        self.needs_reopen = false;
        Ok(())
    }

    fn connection(path: &Path) -> Result<Connection> {
        let mut db = Connection::open(path)?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        let version: u32 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
        let (tables, known): (u32,u32) = db.query_row(
            "SELECT count(*),count(CASE WHEN name IN ('sessions','spaces','rows','receipts') THEN 1 END)
             FROM sqlite_schema WHERE type='table' AND name NOT LIKE 'sqlite_%'",
            [], |r| Ok((r.get(0)?,r.get(1)?))
        )?;
        if version > 1 || (tables > 0 && known != 4) {
            return Err(Failure::new(500, "Unsupported row database format"));
        }
        db.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=FULL;
             PRAGMA fullfsync=ON;
             PRAGMA checkpoint_fullfsync=ON;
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
             CREATE TABLE IF NOT EXISTS event_batches(
               sequence INTEGER PRIMARY KEY, workload TEXT NOT NULL, scope TEXT NOT NULL,
               events TEXT NOT NULL, prior_rows TEXT NOT NULL,
               FOREIGN KEY(workload,scope) REFERENCES spaces(workload,scope)
             );
             CREATE TABLE IF NOT EXISTS space_mints(
               workload TEXT NOT NULL, scope TEXT NOT NULL, secret BLOB NOT NULL CHECK(length(secret)=32),
               PRIMARY KEY(workload,scope), FOREIGN KEY(workload,scope) REFERENCES spaces(workload,scope)
             );
             CREATE TABLE IF NOT EXISTS receipts(
               workload TEXT NOT NULL, scope TEXT NOT NULL, actor TEXT NOT NULL,
               event_id TEXT NOT NULL, request TEXT NOT NULL, status INTEGER NOT NULL,
               response TEXT NOT NULL, PRIMARY KEY(workload,scope,actor,event_id),
               FOREIGN KEY(workload,scope) REFERENCES spaces(workload,scope)
             );",
        )?;
        if version == 0 {
            let tx = db.transaction()?;
            tx.execute_batch(
                "ALTER TABLE receipts RENAME TO legacy_receipts;
                CREATE TABLE receipts(
                  workload TEXT NOT NULL, scope TEXT NOT NULL, actor TEXT NOT NULL,
                  action TEXT NOT NULL, event_id TEXT NOT NULL, request TEXT NOT NULL,
                  status INTEGER NOT NULL, response TEXT NOT NULL,
                  ingress BLOB UNIQUE CHECK(ingress IS NULL OR length(ingress)=8),
                  PRIMARY KEY(workload,scope,actor,action,event_id),
                  FOREIGN KEY(workload,scope) REFERENCES spaces(workload,scope)
                );
                INSERT INTO receipts SELECT workload,scope,actor,json_extract(request,'$[0]'),
                    event_id,request,status,response,NULL FROM legacy_receipts;
                DROP TABLE legacy_receipts;
                PRAGMA user_version=1;",
            )?;
            tx.commit()?;
        }
        Ok(db)
    }

    pub(crate) fn principal(&self, cookie: Option<&str>) -> Result<Option<String>> {
        principal(&self.db, cookie)
    }

    pub(crate) fn register(&self) -> Result<(String, String)> {
        let actor = Uuid::new_v4().to_string();
        let cookie = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let tx = self.db.unchecked_transaction()?;
        self.writer.check_epoch(&tx)?;
        tx.execute(
            "INSERT INTO sessions(token_hash,actor) VALUES (?1,?2)",
            params![hash(cookie.as_bytes()), actor],
        )?;
        tx.commit()?;
        Ok((actor, cookie))
    }

    pub(crate) fn same_space(&self, first: &Admission, next: &Admission) -> bool {
        let public = self
            .programs
            .get(&first.event.workload)
            .is_some_and(|program| !program.private_space && first.event.instance.is_none());
        first.event.workload == next.event.workload
            && first.event.instance == next.event.instance
            && (public || first.token == next.token)
    }

    pub(crate) fn read(
        &mut self,
        name: &str,
        actor: &str,
        instance: Option<InstanceId>,
    ) -> Result<Turn> {
        self.read_scoped(name, actor, instance)
            .map(|(_, turn)| turn)
    }

    pub(crate) fn read_scoped(
        &mut self,
        name: &str,
        actor: &str,
        instance: Option<InstanceId>,
    ) -> Result<(Change, Turn)> {
        let tx = self.db.transaction()?;
        self.writer.check_epoch(&tx)?;
        let scope = instance_scope(&tx, &self.programs, name, actor, instance)?;
        let result = read_view(
            &tx,
            &self.programs,
            name,
            actor,
            scope.as_deref(),
            Some(&mut self.shared_views),
        )?;
        if let Err(error) = tx.commit() {
            self.shared_views.remove(name);
            return Err(error.into());
        }
        Ok(result)
    }

    /// Process one space's arrivals in order. A store failure rolls back
    /// earlier events in the transaction before any response is released.
    pub(crate) fn submit(&mut self, batch: &[Admission]) -> Result<Vec<Result<Turn>>> {
        self.writer.prepare(&mut self.db, batch.len())?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        self.writer.check_epoch(&tx)?;
        let mut outcomes = Vec::with_capacity(batch.len());
        let mut log = BatchLog::default();
        for admission in batch {
            let event = &admission.event;
            let outcome = (|| {
                let actor = principal(&tx, admission.token.as_deref())?
                    .ok_or_else(|| Failure::new(401, "Open a local session first"))?;
                let scope =
                    instance_scope(&tx, &self.programs, &event.workload, &actor, event.instance)?;
                let program = self
                    .programs
                    .get(&event.workload)
                    .ok_or_else(|| Failure::new(404, "Unknown workload"))?;
                let scope =
                    scope
                        .as_deref()
                        .unwrap_or(if program.private_space { &actor } else { "" });
                apply_event(
                    &tx,
                    program,
                    scope,
                    &actor,
                    event,
                    &mut log,
                    &mut self.writer,
                )
            })();
            match outcome {
                Err(error) if error.status.is_server_error() => return Err(error),
                other => outcomes.push(other),
            }
        }
        log.commit(tx)?;
        if let Some(change) = outcomes
            .iter()
            .find_map(|outcome| outcome.as_ref().ok()?.change.as_ref())
            && change.scope.is_empty()
        {
            self.shared_views.remove(&change.workload);
        }
        Ok(outcomes)
    }
}

fn principal(db: &Connection, cookie: Option<&str>) -> Result<Option<String>> {
    let Some(cookie) = cookie.filter(|s| s.len() == 64) else {
        return Ok(None);
    };
    Ok(db
        .query_row(
            "SELECT actor FROM sessions WHERE token_hash=?1",
            [hash(cookie.as_bytes())],
            |row| row.get(0),
        )
        .optional()?)
}

fn instance_scope(
    tx: &Transaction<'_>,
    programs: &BTreeMap<String, Program>,
    name: &str,
    actor: &str,
    instance: Option<InstanceId>,
) -> Result<Option<String>> {
    let Some(id) = instance else { return Ok(None) };
    if name != "fabrichat" {
        return Err(Failure::new(404, "Unknown instance"));
    }
    let (_, directory) = read_view(tx, programs, "home", actor, None, None)?;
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

fn read_view(
    tx: &Transaction<'_>,
    programs: &BTreeMap<String, Program>,
    name: &str,
    actor: &str,
    instance: Option<&str>,
    cache: Option<&mut SharedViews>,
) -> Result<(Change, Turn)> {
    let program = programs
        .get(name)
        .ok_or_else(|| Failure::new(404, "Unknown workload"))?;
    let scope = instance.unwrap_or(if program.private_space { actor } else { "" });
    let revision = open_space(tx, name, scope, program)?;
    let context = json!({"id":actor,"role":"writer"});
    let shared = cache.filter(|_| scope.is_empty() && program.compiled.all_rows_visible());
    let view_inputs = || match &program.windows {
        Some(windows) => windows::load(tx, scope, windows),
        None => snapshot(tx, name, scope),
    };
    let mut output = if let Some(cache) = shared {
        if let Some((saved, prepared)) = cache.get(name)
            && *saved == revision
        {
            prepared.read(actor, "writer", program.predict)
        } else {
            // A revision identifies immutable inputs while this connection holds the transaction.
            let prepared = program
                .compiled
                .prepare_view(view_inputs()?, "writer")
                .map_err(Failure::internal)?;
            let output = prepared.read(actor, "writer", program.predict);
            cache.insert(name.into(), (revision, prepared));
            output
        }
    } else {
        program
            .compiled
            .evaluate(json!({"op":"read","snapshot":view_inputs()?,"actor":context}))
    };
    require_success(&output)?;
    let mut reply =
        json!({"ok":true,"revision":revision,"view":output["view"].take(),"actor":context});
    if program.predict {
        reply["prediction"] = json!({"actor":context,"snapshot":output["snapshot"].take()});
    }
    Ok((
        Change {
            workload: name.into(),
            scope: scope.into(),
        },
        Turn {
            reply,
            status: 200,
            change: None,
        },
    ))
}

fn apply_event(
    tx: &Transaction<'_>,
    program: &Program,
    scope: &str,
    actor: &str,
    event: &crate::Event,
    log: &mut BatchLog,
    writer: &mut Writer,
) -> Result<Turn> {
    let name = event.workload.as_str();
    let mut revision = open_space(tx, name, scope, program)?;
    let request = json!([event.action, event.args]).to_string();
    let receipt_sql = "SELECT request,status,response FROM receipts
                        WHERE workload=? AND scope=? AND actor=? AND action=? AND event_id=?";
    let prior: Option<(String, u16, String)> = tx
        .query_row(
            receipt_sql,
            params![name, scope, actor, event.action, event.id.to_string()],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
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
    let ingress = writer.take();
    #[cfg(test)]
    crash_tests::point("assigned");
    let allocation = allocation_id(tx, name, scope, &event.action, ingress)?;
    let args = event
        .args
        .as_object()
        .ok_or_else(|| Failure::new(400, "Event arguments must be an object"))?;
    let output = program.compiled.event_on(
        &event_source::EventSource {
            tx,
            workload: name,
            scope,
        },
        actor,
        "writer",
        &event.action,
        args,
        &allocation,
    );
    let (reply, status, changed) = if output["ok"] == true {
        let changed = apply(tx, name, scope, &output["patches"], Some(log))?;
        #[cfg(test)]
        crash_tests::point("patched");
        if changed {
            revision += 1;
            tx.execute(
                "UPDATE spaces SET revision=? WHERE workload=? AND scope=?",
                params![revision, name, scope],
            )?;
        }
        (json!({"ok":true,"revision":revision}), 200, changed)
    } else {
        if matches!(
            output["error"]["code"].as_str(),
            Some("invalid_snapshot" | "invalid_plan" | "store_read_failed")
        ) {
            require_success(&output)?;
        }
        (
            json!({"ok":false,"error":output["error"],"revision":revision}),
            422,
            false,
        )
    };
    tx.execute(
        "INSERT INTO receipts(workload,scope,actor,action,event_id,request,status,response,ingress) VALUES (?,?,?,?,?,?,?,?,?)",
        params![
            name,
            scope,
            actor,
            event.action,
            event.id.to_string(),
            request,
            status,
            reply.to_string(),ingress.to_be_bytes()
        ],
    )?;
    #[cfg(test)]
    crash_tests::point("receipt");
    log.admit(name, scope, ingress)?;
    Ok(Turn {
        reply,
        status,
        change: changed.then(|| Change {
            workload: name.to_owned(),
            scope: scope.to_owned(),
        }),
    })
}

// Fixture IR has one event allocation site per verb. Compiled multi-site
// handlers supply their lock's site ID and their own per-site ordinal.
fn allocation_id(
    tx: &Transaction<'_>,
    name: &str,
    scope: &str,
    action: &str,
    ingress: u64,
) -> Result<String> {
    let stored: Option<[u8; 32]> = tx
        .query_row(
            "SELECT secret FROM space_mints WHERE workload=? AND scope=?",
            params![name, scope],
            |r| r.get(0),
        )
        .optional()?;
    let secret = if let Some(secret) = stored {
        secret
    } else {
        let mut secret = [0; 32];
        getrandom::fill(&mut secret).map_err(Failure::internal)?;
        tx.execute(
            "INSERT INTO space_mints VALUES (?,?,?)",
            params![name, scope, secret],
        )?;
        secret
    };
    let site = SiteId(
        Sha256::digest(serde_json::to_vec(&(
            "cf-fixture-event-site/v1",
            name,
            action,
        ))?)
        .into(),
    );
    Ok(SpaceIdentity::new(&secret)
        .mint(&Cause::Created {
            ingress,
            site,
            ordinal: 0,
        })
        .to_string())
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
    apply(tx, name, scope, &result["patches"], None)?;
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

fn apply(
    tx: &Transaction<'_>,
    name: &str,
    scope: &str,
    patches: &Value,
    mut log: Option<&mut BatchLog>,
) -> Result<bool> {
    let malformed = || Failure::new(500, "Invalid patch from the engine");
    let items = patches.as_array().ok_or_else(malformed)?;
    for patch in items {
        let relation = patch["table"].as_str().ok_or_else(malformed)?;
        let key = patch["key"].as_str().ok_or_else(malformed)?;
        if let Some(log) = log.as_deref_mut() {
            log.remember(tx, name, scope, relation, key)?;
        }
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

#[test]
fn compiled_fabrichat_keeps_existing_store_digest() {
    let plan = serde_json::from_str(crate::FABRICHAT_PLAN).unwrap();
    let program = Program::load(plan, false, false).unwrap();
    assert_eq!(
        program.digest,
        "163d94bf4ae9d61ab21ec49c7e66fb6df06bc341b13f0017aa7f501eebf1010b",
    );
}
