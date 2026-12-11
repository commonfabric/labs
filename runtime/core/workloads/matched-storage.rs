//! Offline comparison of indexed rows and identifier-only encoded documents.

use commonfabric_core_engine::{CompiledPlan, RowSource};
use rusqlite::{Connection, OptionalExtension, StatementStatus, TransactionBehavior, params};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    cell::Cell,
    collections::BTreeMap,
    env,
    error::Error,
    path::Path,
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Instant,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
type Row = Map<String, Value>;

#[derive(Clone, Copy)]
enum Format {
    Indexed,
    Document,
}

impl Format {
    fn name(self) -> &'static str {
        match self {
            Self::Indexed => "indexed",
            Self::Document => "document",
        }
    }
}

struct Store {
    db: Connection,
    format: Format,
    commits: Arc<AtomicUsize>,
}

struct Source<'a> {
    db: &'a Connection,
    format: Format,
    steps: Cell<i32>,
    scanned: Cell<i32>,
    decoded: Cell<usize>,
}

fn id(relation: &str, key: &str) -> String {
    json!([relation, key]).to_string()
}

impl Source<'_> {
    fn load(&self, relation: &str, max_window: Option<u32>) -> Result<BTreeMap<String, Row>> {
        let order_and_limit = match max_window {
            Some(_) => " ORDER BY number DESC, row_key ASC LIMIT ?2",
            None => " ORDER BY row_key",
        };
        let query = match self.format {
            Format::Indexed => {
                "SELECT row_key,body,json_extract(body,'$.number') AS number FROM rows WHERE relation=?1"
            }
            Format::Document => {
                "SELECT json_extract(doc,'$.key') AS row_key,json_extract(doc,'$.body'),json_extract(doc,'$.body.number') AS number FROM documents WHERE json_extract(doc,'$.relation')=?1"
            }
        };
        let mut statement = self
            .db
            .prepare_cached(&format!("{query}{order_and_limit}"))?;
        statement.reset_status(StatementStatus::FullscanStep);
        statement.reset_status(StatementStatus::VmStep);
        let parse = |row: &rusqlite::Row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?));
        let entries = if let Some(limit) = max_window {
            statement
                .query_map(params![relation, limit], parse)?
                .collect::<rusqlite::Result<Vec<_>>>()?
        } else {
            statement
                .query_map([relation], parse)?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        self.steps
            .set(self.steps.get() + statement.get_status(StatementStatus::VmStep));
        self.scanned
            .set(self.scanned.get() + statement.get_status(StatementStatus::FullscanStep));
        self.decoded.set(self.decoded.get() + entries.len());
        entries
            .into_iter()
            .map(|(key, body)| Ok((key, serde_json::from_str(&body)?)))
            .collect()
    }

    fn counts(&self) -> Value {
        json!({"sqliteVmSteps":self.steps.get(),"sqliteFullscanSteps":self.scanned.get(),"hostRowsDecoded":self.decoded.get()})
    }
}

impl RowSource for Source<'_> {
    fn max_integer(&self, relation: &str, field: &str) -> std::result::Result<Option<i64>, String> {
        if (relation, field) != ("messages", "sequence") {
            return Ok(None);
        }
        (|| -> Result<_> {
            let sql = match self.format {
                Format::Indexed => "SELECT COALESCE(MAX(json_extract(body,'$.sequence')),0) FROM rows WHERE relation='messages'",
                Format::Document => "SELECT COALESCE(MAX(json_extract(doc,'$.body.sequence')),0) FROM documents WHERE json_extract(doc,'$.relation')='messages'",
            };
            let mut statement = self.db.prepare_cached(sql)?;
            statement.reset_status(StatementStatus::FullscanStep);
            statement.reset_status(StatementStatus::VmStep);
            let value = statement.query_row([], |row| row.get(0))?;
            self.steps.set(self.steps.get() + statement.get_status(StatementStatus::VmStep));
            self.scanned.set(self.scanned.get() + statement.get_status(StatementStatus::FullscanStep));
            Ok(Some(value))
        })().map_err(|error| error.to_string())
    }

    fn seek(&self, relation: &str, key: &str) -> std::result::Result<Option<Row>, String> {
        (|| -> Result<_> {
            let (sql, args) = match self.format {
                Format::Indexed => (
                    "SELECT body FROM rows WHERE relation=? AND row_key=?",
                    vec![relation.to_owned(), key.to_owned()],
                ),
                Format::Document => (
                    "SELECT json_extract(doc,'$.body') FROM documents WHERE id=?",
                    vec![id(relation, key)],
                ),
            };
            let mut statement = self.db.prepare_cached(sql)?;
            statement.reset_status(StatementStatus::FullscanStep);
            statement.reset_status(StatementStatus::VmStep);
            let body: Option<String> = statement
                .query_row(rusqlite::params_from_iter(args), |r| r.get(0))
                .optional()?;
            self.decoded
                .set(self.decoded.get() + usize::from(body.is_some()));
            self.steps
                .set(self.steps.get() + statement.get_status(StatementStatus::VmStep));
            self.scanned
                .set(self.scanned.get() + statement.get_status(StatementStatus::FullscanStep));
            body.map(|body| serde_json::from_str(&body).map_err(Into::into))
                .transpose()
        })()
        .map_err(|error| error.to_string())
    }

    fn scan(&self, relation: &str) -> std::result::Result<BTreeMap<String, Row>, String> {
        self.load(relation, None).map_err(|error| error.to_string())
    }
}

impl Store {
    fn new(path: &Path, format: Format, workload: &str) -> Result<Self> {
        let db = Connection::open(path)?;
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA fullfsync=ON; PRAGMA wal_autocheckpoint=0;")?;
        assert_eq!(
            db.query_row("PRAGMA journal_mode", [], |r| r.get::<_, String>(0))?,
            "wal"
        );
        for (pragma, expected) in [
            ("synchronous", 2),
            ("fullfsync", 1),
            ("wal_autocheckpoint", 0),
        ] {
            assert_eq!(
                db.pragma_query_value(None, pragma, |r| r.get::<_, i64>(0))?,
                expected
            );
        }
        db.execute_batch(match format {
            Format::Indexed => "CREATE TABLE rows(relation TEXT NOT NULL,row_key TEXT NOT NULL,body TEXT NOT NULL,PRIMARY KEY(relation,row_key)) WITHOUT ROWID;",
            Format::Document => "CREATE TABLE documents(id TEXT PRIMARY KEY,doc TEXT NOT NULL) WITHOUT ROWID;",
        })?;
        if matches!(format, Format::Indexed) {
            let index = match workload {
                "topics" => {
                    "CREATE INDEX board_window ON rows(relation,json_extract(body,'$.number') DESC,row_key ASC);"
                }
                "fabrichat" => {
                    "CREATE INDEX room_sequence ON rows(relation,json_extract(body,'$.sequence') DESC,row_key ASC);"
                }
                _ => "",
            };
            db.execute_batch(index)?;
        }
        let commits = Arc::new(AtomicUsize::new(0));
        let count = commits.clone();
        db.commit_hook(Some(move || {
            count.fetch_add(1, Ordering::Relaxed);
            false
        }));
        Ok(Self {
            db,
            format,
            commits,
        })
    }

    fn source(db: &Connection, format: Format) -> Source<'_> {
        Source {
            db,
            format,
            steps: Cell::new(0),
            scanned: Cell::new(0),
            decoded: Cell::new(0),
        }
    }

    fn apply(db: &Connection, format: Format, patches: &Value) -> Result<()> {
        for patch in patches.as_array().ok_or("Missing event patches")? {
            let relation = patch["table"].as_str().ok_or("Missing table")?;
            let key = patch["key"].as_str().ok_or("Missing row key")?;
            let body = &patch["row"];
            match (format, body.is_null()) {
                (Format::Indexed, true) => db.prepare_cached("DELETE FROM rows WHERE relation=? AND row_key=?")?.execute(params![relation,key])?,
                (Format::Indexed, false) => db.prepare_cached("INSERT INTO rows VALUES(?,?,?) ON CONFLICT(relation,row_key) DO UPDATE SET body=excluded.body")?.execute(params![relation,key,body.to_string()])?,
                (Format::Document, true) => db.prepare_cached("DELETE FROM documents WHERE id=?")?.execute([id(relation,key)])?,
                (Format::Document, false) => db.prepare_cached("INSERT INTO documents VALUES(?,?) ON CONFLICT(id) DO UPDATE SET doc=excluded.doc")?.execute(params![id(relation,key),json!({"relation":relation,"key":key,"body":body}).to_string()])?,
            };
        }
        Ok(())
    }

    fn write(&mut self, plan: &CompiledPlan, verb: &Verb) -> Result<(Value, Value)> {
        let before_commits = self.commits.load(Ordering::Relaxed);
        let start = Instant::now();
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let source = Self::source(&tx, self.format);
        let reply = verb.evaluate(plan, &source);
        let mut counts = source.counts();
        if reply["ok"] == true {
            Self::apply(&tx, self.format, &reply["patches"])?;
            tx.commit()?;
        } else {
            tx.rollback()?;
        }
        let commits = self.commits.load(Ordering::Relaxed) - before_commits;
        assert_eq!(commits, usize::from(reply["ok"] == true));
        counts["commitHooks"] = json!(commits);
        counts["ms"] = json!(start.elapsed().as_secs_f64() * 1000.0);
        Ok((reply, counts))
    }

    fn snapshot(&self, relations: &[String], board_limit: Option<u32>) -> Result<(Value, Value)> {
        let tx = self.db.unchecked_transaction()?;
        let source = Self::source(&tx, self.format);
        let mut result = Row::new();
        for relation in relations {
            let cap = if relation == "topics" {
                board_limit
            } else {
                None
            };
            result.insert(
                relation.clone(),
                serde_json::to_value(source.load(relation, cap)?)?,
            );
        }
        let counts = source.counts();
        tx.commit()?;
        Ok((Value::Object(result), counts))
    }

    fn read(
        &self,
        plan: &CompiledPlan,
        relations: &[String],
        cap: Option<u32>,
        actor: &str,
        role: &str,
    ) -> Result<(Value, Value)> {
        let start = Instant::now();
        let (snapshot, mut stats) = self.snapshot(relations, cap)?;
        let reply = read(plan, snapshot, actor, role);
        stats["ms"] = json!(start.elapsed().as_secs_f64() * 1000.0);
        Ok((reply, stats))
    }
}

struct Verb {
    actor: String,
    role: &'static str,
    name: &'static str,
    id: String,
    args: Value,
}

impl Verb {
    fn new(actor: &str, name: &'static str, n: usize, args: Value) -> Self {
        Self {
            actor: actor.into(),
            role: "writer",
            name,
            id: format!("event-{n}"),
            args,
        }
    }

    fn evaluate(&self, plan: &CompiledPlan, source: &Source) -> Value {
        plan.event_on(
            source,
            &self.actor,
            self.role,
            self.name,
            self.args.as_object().unwrap(),
            commonfabric_core_engine::EventStamp {
                allocation: &self.id,
                random_seed: None,
                time: None,
            },
        )
    }
}

fn success(reply: &Value) {
    assert_eq!(reply["ok"], true, "{reply}");
}

fn read(plan: &CompiledPlan, snapshot: Value, actor: &str, role: &str) -> Value {
    let reply =
        plan.evaluate(json!({"op":"read","snapshot":snapshot,"actor":{"id":actor,"role":role}}));
    success(&reply);
    reply["view"].clone()
}

fn memory_apply(memory: &mut Value, patches: &Value) {
    for patch in patches.as_array().unwrap() {
        let relation = patch["table"].as_str().unwrap();
        let row = patch["key"].as_str().unwrap();
        let rows = memory[relation].as_object_mut().unwrap();
        if patch["row"].is_null() {
            rows.remove(row);
        } else {
            rows.insert(row.to_owned(), patch["row"].clone());
        }
    }
}

fn seed_verb(workload: &str, n: usize) -> Verb {
    match workload {
        "lunch_poll" => Verb::new(
            if n == 0 {
                "ada".into()
            } else {
                format!("voter-{n}")
            }
            .as_str(),
            "join",
            n,
            json!({"name":format!("Voter {n}")}),
        ),
        "fabrichat" => Verb::new(
            "ada",
            "send",
            n,
            json!({"text":format!("Seed message {n}")}),
        ),
        "home" => Verb::new(
            &format!("resident-{n}"),
            "editProfile",
            n,
            json!({"name":format!("Resident {n}"),"bio":"Fixture profile"}),
        ),
        "topics" => Verb::new(
            "ada",
            "file",
            n,
            json!({"title":format!("Topic {n}"),"body":format!("Fixture discussion {n}")}),
        ),
        _ => unreachable!(),
    }
}

fn sample_verb(workload: &str, n: usize) -> Verb {
    let args = match workload {
        "lunch_poll" => (
            "cast",
            json!({"optionId":"noodles","color":if n.is_multiple_of(2) {"green"} else {"red"}}),
        ),
        "fabrichat" => ("send", json!({"text":format!("New message {n}")})),
        "home" => (
            "editProfile",
            json!({"name":"Ada","bio":format!("Revised profile {n}")}),
        ),
        "topics" => (
            "file",
            json!({"title":format!("New topic {n}"),"body":"A new fixture discussion"}),
        ),
        _ => unreachable!(),
    };
    Verb::new("ada", args.0, n + 100_000, args.1)
}

fn measured(
    workload: &str,
    size: usize,
    count: usize,
    server: &Path,
    scratch: &Path,
    batched_seed: bool,
) -> Result<()> {
    let source = Command::new(server)
        .args(["--print-compiled-plan", workload])
        .output()?;
    assert!(source.status.success());
    let digest = format!("{:x}", Sha256::digest(&source.stdout));
    let source: Value = serde_json::from_slice(&source.stdout)?;
    let relations = source["tables"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect::<Vec<_>>();
    let plan = CompiledPlan::compile(source)?;
    let cap = if workload == "topics" {
        Some(
            plan.public_windows()
                .ok_or("Expected public board windows")?
                .into_iter()
                .find(|window| {
                    window.table == "topics" && window.order == [("number".to_owned(), true)]
                })
                .and_then(|window| window.limit)
                .ok_or("Expected bounded topic projection")?,
        )
    } else {
        None
    };
    let mut stores = [Format::Indexed, Format::Document].map(|format| {
        Store::new(
            &scratch.join(format!("{workload}-{size}-{}.sqlite", format.name())),
            format,
            workload,
        )
        .unwrap()
    });
    let mut memory = Value::Object(
        relations
            .iter()
            .map(|name| (name.clone(), json!({})))
            .collect(),
    );
    let init = plan.evaluate(
        json!({"op":"initialize","actor":{"id":"fixture-owner","role":"owner"},"snapshot":memory}),
    );
    success(&init);
    memory_apply(&mut memory, &init["patches"]);
    for store in &mut stores {
        let tx = store.db.transaction()?;
        Store::apply(&tx, store.format, &init["patches"])?;
        tx.commit()?;
    }
    if batched_seed {
        let [indexed, document] = &mut stores;
        let left = indexed.db.transaction()?;
        let right = document.db.transaction()?;
        for n in 0..size {
            let verb = seed_verb(workload, n);
            let indexed = verb.evaluate(&plan, &Store::source(&left, Format::Indexed));
            let document = verb.evaluate(&plan, &Store::source(&right, Format::Document));
            success(&indexed);
            assert_eq!(indexed, document);
            Store::apply(&left, Format::Indexed, &indexed["patches"])?;
            Store::apply(&right, Format::Document, &document["patches"])?;
            memory_apply(&mut memory, &indexed["patches"]);
        }
        left.commit()?;
        right.commit()?;
    } else {
        for n in 0..size {
            let verb = seed_verb(workload, n);
            let left = stores[0].write(&plan, &verb)?.0;
            let right = stores[1].write(&plan, &verb)?.0;
            success(&left);
            assert_eq!(left, right);
            memory_apply(&mut memory, &left["patches"]);
        }
    }
    let rows: BTreeMap<&str, usize> = relations
        .iter()
        .map(|r| (r.as_str(), memory[r].as_object().unwrap().len()))
        .collect();
    let seeded = match workload {
        "lunch_poll" => "roster",
        "fabrichat" => "messages",
        "home" => "profiles",
        "topics" => "topics",
        _ => unreachable!(),
    };
    assert_eq!(rows[seeded], size);
    for store in &stores {
        assert_eq!(store.snapshot(&relations, None)?.0, memory);
    }
    let mut denied = sample_verb(workload, 0);
    denied.role = "reader";
    let refusal = [
        stores[0].write(&plan, &denied)?.0,
        stores[1].write(&plan, &denied)?.0,
    ];
    assert_eq!(refusal[0], refusal[1]);
    assert_eq!(refusal[0]["error"]["code"], "refused");
    let expected = read(&plan, memory.clone(), "ada", "writer");
    for store in &stores {
        let (view, stats) = store.read(&plan, &relations, cap, "ada", "writer")?;
        assert_eq!(view, expected);
        println!(
            "{}",
            json!({"workload":workload,"size":size,"format":store.format.name(),"phase":"firstReadAfterSeedVerification","sample":0,"stats":stats,"seedRows":rows,"planBytesSha256":digest})
        );
    }
    for n in 0..count + 5 {
        let verb = sample_verb(workload, n);
        let expected=plan.evaluate(json!({"op":"event","event":verb.name,"id":verb.id,"args":verb.args,"snapshot":memory,"actor":{"id":verb.actor,"role":verb.role}}));
        success(&expected);
        let order = if n.is_multiple_of(2) { [0, 1] } else { [1, 0] };
        let mut writes = Vec::new();
        for arm in order {
            let store = &mut stores[arm];
            let (reply, stats) = store.write(&plan, &verb)?;
            success(&reply);
            assert_eq!(reply["patches"], expected["patches"]);
            writes.push((arm, stats));
        }
        memory_apply(&mut memory, &expected["patches"]);
        let observer = format!("observer-{n}");
        let author = read(&plan, memory.clone(), "ada", "writer");
        let reader = read(&plan, memory.clone(), &observer, "reader");
        if workload == "home" {
            assert!(reader["profile"].is_null());
            assert_ne!(reader["profile"], author["profile"]);
        }
        for (arm, write_stats) in writes {
            let store = &stores[arm];
            let (view, author_stats) = store.read(&plan, &relations, cap, "ada", "writer")?;
            assert_eq!(view, author);
            let (view, reader_stats) = store.read(&plan, &relations, cap, &observer, "reader")?;
            assert_eq!(view, reader);
            let (view, repeated_stats) = store.read(&plan, &relations, cap, &observer, "reader")?;
            assert_eq!(view, reader);
            if n >= 5 {
                for (phase, stats) in [
                    ("eventCommit", write_stats),
                    ("authorAfterWrite", author_stats),
                    ("firstReader", reader_stats),
                    ("repeatedReader", repeated_stats),
                ] {
                    println!(
                        "{}",
                        json!({"workload":workload,"size":size,"format":store.format.name(),"phase":phase,"sample":n-5,"stats":stats})
                    );
                }
            }
        }
    }
    for store in &stores {
        assert_eq!(store.snapshot(&relations, None)?.0, memory);
    }
    Ok(())
}

fn main() -> Result<()> {
    let args = env::args_os().skip(1).collect::<Vec<_>>();
    assert!(
        (3..=4).contains(&args.len()),
        "Pass SERVER NEW_SCRATCH_DIRECTORY SAMPLE_COUNT [TOPICS_PRESSURE_SIZE]"
    );
    let server = Path::new(&args[0]);
    let scratch = Path::new(&args[1]);
    let count = args[2].to_str().ok_or("Missing count")?.parse::<usize>()?;
    assert!(count > 0);
    std::fs::create_dir(scratch)?;
    if let Some(size) = args.get(3) {
        return measured(
            "topics",
            size.to_str().ok_or("Missing size")?.parse()?,
            count,
            server,
            scratch,
            true,
        );
    }
    for (workload, size) in [
        ("lunch_poll", 10),
        ("fabrichat", 30),
        ("fabrichat", 120),
        ("home", 100),
        ("topics", 100),
        ("topics", 1000),
        ("topics", 10000),
    ] {
        measured(workload, size, count, server, scratch, false)?;
    }
    Ok(())
}
