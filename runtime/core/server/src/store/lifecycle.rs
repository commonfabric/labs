//! Offline checkpoints and three-way comparison of public local workloads.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, DirBuilder, OpenOptions},
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

use rusqlite::{Connection, OpenFlags, Transaction, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{Store, row_storage, snapshot, upgrade::Artifact};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Rows = BTreeMap<String, BTreeMap<String, Value>>;

pub(super) const PLAN: &str = "a22b1b0b4df3095d53468cfcbf66cb26bde21f3c43346c5ff8ed6d26310a33fd";
const SOURCE_DIGEST: &str = "5eb4a0d4f61bffb147deafc18c47e9412b6671d0e6b5b2b87055fcef5ebbef3a";
const BRANCH_DATABASE: &str = "branch.sqlite";
const FORMAT: u32 = 2;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Checkpoint {
    format: u32,
    #[serde(default)]
    workload: String,
    origin: String,
    generation: i64,
    revision: i64,
    sequence: i64,
    artifact: Artifact,
    rows: Value,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Branch {
    format: u32,
    checkpoint: String,
    store: String,
    generation: i64,
}

struct Position {
    store: String,
    generation: i64,
    revision: i64,
    sequence: i64,
    rows: Rows,
    touched: BTreeSet<(String, String)>,
    artifact: Artifact,
}

fn verified(artifact: &Artifact) -> Result<super::Program> {
    let program = artifact
        .verified_program(false, false)
        .map_err(|error| error.message)?;
    let inputs = program.compiled.view_inputs();
    if !program.compiled.all_rows_visible()
        || program.compiled.has_scheduled_effects()
        || !program.layouts.is_empty()
        || !program.child_bindings.is_empty()
        || !program.dialogs.is_empty()
        || program.observation.is_some()
        || program.embedding.is_some()
        || program.civil_calendar
        || inputs.time_bucket
        || program.compiled.direct_nearest().is_some()
        || program.compiled.kept_flat_map().is_some()
        || artifact.source.as_ref().is_none_or(String::is_empty)
        || program.plan["tables"].as_object().is_none_or(|tables| {
            tables.is_empty()
                || tables.values().any(|table| {
                    table["write"] != "writer"
                        || table["fields"].as_object().is_none_or(|fields| {
                            fields.values().any(|field| {
                                !matches!(field.as_str(), Some("string" | "integer" | "boolean"))
                            })
                        })
                })
        })
    {
        return Err(
            "Checkpoint requires a public local workload with primitive writer-owned rows".into(),
        );
    }
    Ok(program)
}

fn validate_rows(program: &super::Program, rows: &Rows) -> Result<()> {
    let result = program.compiled.evaluate(json!({
        "op":"read","snapshot":rows,"actor":{"id":"checkpoint-inspection","role":"reader"}
    }));
    if result["ok"] != true {
        return Err("Checkpoint rows failed verification against the workload plan".into());
    }
    Ok(())
}

fn read_database(path: &Path) -> Result<Connection> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(std::time::Duration::from_secs(5))?;
    commonfabric_core_store::search::register(&db)?;
    Ok(db)
}

fn position(tx: &Transaction<'_>, workload: &str, since: Option<i64>) -> Result<Position> {
    if super::has_cfc_metadata(tx)? {
        return Err("Checkpoint requires an unlabeled public fixture store".into());
    }
    let conflicts: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM spaces WHERE workload=?1 AND scope<>'')",
        [workload],
        |row| row.get(0),
    )?;
    if conflicts {
        return Err("Checkpoint requires a single public workload scope".into());
    }
    let (store, generation, revision, digest, encoded): (String, i64, i64, String, String) = tx
        .query_row(
            "SELECT w.store_id,w.generation,s.revision,s.plan_hash,
                    coalesce((
                        SELECT v.artifact FROM crr_plan_cutovers c
                        JOIN crr_plan_versions v USING(workload,revision)
                        WHERE c.workload=s.workload ORDER BY c.revision DESC LIMIT 1
                    ),p.artifact)
             FROM writer_meta w CROSS JOIN spaces s
             JOIN crr_installed_patterns p ON p.name=s.workload
             WHERE w.singleton=1 AND s.workload=?1 AND s.scope=''",
            [workload],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .map_err(|_| "No matching operator-installed public workload")?;
    let artifact: Artifact = serde_json::from_str(&encoded)?;
    let program = verified(&artifact)?;
    if program.digest != digest {
        return Err("Checkpoint artifact does not match the installed executable digest".into());
    }
    let sequence: i64 = tx.query_row(
        "SELECT coalesce(max(sequence),0) FROM event_batches WHERE workload=?1 AND scope=''",
        [workload],
        |row| row.get(0),
    )?;
    let rows = serde_json::from_value(snapshot(tx, workload, "").map_err(|error| error.message)?)?;
    validate_rows(&program, &rows)?;
    let mut touched = BTreeSet::new();
    if let Some(since) = since {
        if since > sequence {
            return Err("The store is behind the comparison position".into());
        }
        let mut stmt = tx.prepare(
            "SELECT prior_rows FROM event_batches WHERE workload=?1 AND scope='' AND sequence>?2 ORDER BY sequence",
        )?;
        for encoded in stmt.query_map(params![workload, since], |row| row.get::<_, String>(0))? {
            let all: BTreeMap<String, BTreeMap<String, Option<Value>>> =
                serde_json::from_str(&encoded?)?;
            for (relation, prior) in all {
                if program.plan["tables"].get(&relation).is_none() {
                    return Err("Unexpected relation in the public workload batch log".into());
                }
                touched.extend(prior.into_keys().map(|key| (relation.clone(), key)));
            }
        }
    }
    Ok(Position {
        store,
        generation,
        revision,
        sequence,
        rows,
        touched,
        artifact,
    })
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn private(path: &Path) -> Result<()> {
    let meta = path.symlink_metadata()?;
    if !meta.is_dir() || meta.permissions().mode() & 0o077 != 0 {
        return Err("Use a private directory with mode 0700".into());
    }
    Ok(())
}

fn save_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o400)
        .open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

fn sync_dir(path: &Path) -> Result<()> {
    Ok(fs::File::open(path)?.sync_all()?)
}

pub(crate) fn checkpoint(database: &Path, workload: &str, output: &Path) -> Result<PathBuf> {
    private(output)?;
    if !crate::directory::valid_name(workload) {
        return Err("Pass an installed workload ID".into());
    }
    let mut db = read_database(database)?;
    let tx = db.transaction()?;
    let state = position(&tx, workload, None)?;
    let bytes = serde_json::to_vec(&Checkpoint {
        format: FORMAT,
        workload: workload.into(),
        origin: state.store,
        generation: state.generation,
        revision: state.revision,
        sequence: state.sequence,
        artifact: state.artifact,
        rows: serde_json::to_value(state.rows)?,
    })?;
    let destination = output.join(format!("{}.json", digest(&bytes)));
    // Publish the complete file by linking from an exclusive staging path.
    let staging = output.join(format!(".checkpoint-{}", uuid::Uuid::new_v4()));
    let outcome = (|| {
        save_new(&staging, &bytes)?;
        fs::hard_link(&staging, &destination)?;
        fs::remove_file(&staging)?;
        sync_dir(output)?;
        Ok(destination)
    })();
    let _ = fs::remove_file(&staging);
    outcome
}

fn load_checkpoint(path: &Path) -> Result<(String, Checkpoint)> {
    let metadata = path.symlink_metadata()?;
    if !metadata.is_file() || metadata.permissions().mode() & 0o377 != 0 {
        return Err("Expected a private read-only checkpoint file".into());
    }
    let bytes = fs::read(path)?;
    let id = digest(&bytes);
    if path.file_name().and_then(|name| name.to_str()) != Some(format!("{id}.json").as_str()) {
        return Err("Checkpoint filename does not match its content hash".into());
    }
    let mut point: Checkpoint = serde_json::from_slice(&bytes)?;
    let program = verified(&point.artifact)?;
    match point.format {
        1 if point.workload.is_empty()
            && program.digest == PLAN
            && point
                .artifact
                .source
                .as_ref()
                .is_some_and(|source| digest(source.as_bytes()) == SOURCE_DIGEST)
            && point.artifact.display == Some(json!({"title":"Checklist rehearsal"})) =>
        {
            point.workload = "checklist".into();
            point.rows = json!({"items":point.rows});
        }
        FORMAT if crate::directory::valid_name(&point.workload) => {}
        _ => return Err("Unsupported checkpoint format or workload".into()),
    }
    validate_rows(&program, &serde_json::from_value(point.rows.clone())?)?;
    Ok((id, point))
}

pub(crate) fn fork(path: &Path, destination: &Path) -> Result<PathBuf> {
    let (id, point) = load_checkpoint(path)?;
    DirBuilder::new().mode(0o700).create(destination)?;
    let outcome = materialize(id, point, destination);
    if outcome.is_err() {
        let _ = fs::remove_dir_all(destination);
    }
    outcome
}

fn materialize(id: String, point: Checkpoint, destination: &Path) -> Result<PathBuf> {
    let path = destination.join(BRANCH_DATABASE);
    let mut store = Store::open(&path, BTreeMap::new()).map_err(|error| error.message)?;
    store
        .install_pattern(&point.workload, point.artifact)
        .map_err(|error| error.message)?;
    let tx = store.db.transaction()?;
    let rows: Rows = serde_json::from_value(point.rows)?;
    let seeded: Rows =
        serde_json::from_value(snapshot(&tx, &point.workload, "").map_err(|error| error.message)?)?;
    // Install exact checkpoint rows, including seed rows removed in the origin.
    for (relation, members) in seeded {
        for key in members.keys() {
            if rows
                .get(&relation)
                .is_none_or(|members| !members.contains_key(key))
            {
                row_storage::write(&tx, &point.workload, "", &relation, key, None)
                    .map_err(|error| error.message)?;
            }
        }
    }
    for (relation, members) in rows {
        for (key, body) in members {
            row_storage::write(&tx, &point.workload, "", &relation, &key, body.as_object())
                .map_err(|error| error.message)?;
        }
    }
    super::public_search::rebuild(&tx, &point.workload, &store.programs[&point.workload])
        .map_err(|error| error.message)?;
    super::public_item_window::rebuild(&tx, &point.workload, &store.programs[&point.workload])
        .map_err(|error| error.message)?;
    super::public_edited_window::rebuild(&tx, &point.workload, &store.programs[&point.workload])
        .map_err(|error| error.message)?;
    super::public_prose_references::rebuild(&tx, &point.workload, &store.programs[&point.workload])
        .map_err(|error| error.message)?;
    super::activity_rank::rebuild(&tx, &point.workload, &store.programs[&point.workload])
        .map_err(|error| error.message)?;
    let state = position(&tx, &point.workload, None)?;
    if state.store == point.origin || state.revision != 0 || state.sequence != 0 {
        return Err("The branch did not start with a fresh identity and log".into());
    }
    tx.commit()?;
    drop(store);
    save_new(&destination.join("catalog.json"), b"[]\n")?;
    save_new(
        &destination.join("branch.json"),
        &serde_json::to_vec(&Branch {
            format: point.format,
            checkpoint: id,
            store: state.store,
            generation: state.generation,
        })?,
    )?;
    sync_dir(destination)?;
    Ok(path)
}

pub(crate) fn compare(path: &Path, main: &Path, branch: &Path) -> Result<Value> {
    private(branch)?;
    let (checkpoint, point) = load_checkpoint(path)?;
    let record: Branch = serde_json::from_slice(&fs::read(branch.join("branch.json"))?)?;
    if record.format != point.format
        || record.checkpoint != checkpoint
        || record.store == point.origin
    {
        return Err("The branch does not descend from this checkpoint".into());
    }
    let mut main_db = read_database(main)?;
    let before = position(
        &main_db.transaction()?,
        &point.workload,
        Some(point.sequence),
    )?;
    let mut fork_db = read_database(&branch.join(BRANCH_DATABASE))?;
    let after = position(&fork_db.transaction()?, &point.workload, Some(0))?;
    if before.store != point.origin
        || before.generation != point.generation
        || before.revision < point.revision
        || after.store != record.store
        || after.generation != record.generation
    {
        return Err("The comparison stores do not match checkpoint lineage".into());
    }
    let artifact = serde_json::to_value(&point.artifact)?;
    if serde_json::to_value(&after.artifact)? != artifact
        || if point.format == FORMAT {
            serde_json::to_value(&before.artifact)? != artifact
        } else {
            before.artifact.plan != point.artifact.plan
        }
    {
        return Err("The comparison requires the checkpoint's installed artifact".into());
    }
    let baseline: Rows = serde_json::from_value(point.rows)?;
    let mut ids = BTreeSet::new();
    for rows in [&baseline, &before.rows, &after.rows] {
        for (relation, members) in rows {
            ids.extend(members.keys().map(|key| (relation.clone(), key.clone())));
        }
    }
    let mut changes = Vec::new();
    for id in ids {
        let (relation, key) = &id;
        let base = baseline.get(relation).and_then(|members| members.get(key));
        let main = before
            .rows
            .get(relation)
            .and_then(|members| members.get(key));
        let branch = after
            .rows
            .get(relation)
            .and_then(|members| members.get(key));
        if main == base && branch == base {
            continue;
        }
        let main_changed = main != base || before.touched.contains(&id);
        let branch_changed = branch != base || after.touched.contains(&id);
        let kind = match (main_changed, branch_changed) {
            (true, true) if main == branch => "agreement",
            (true, true) => "conflict",
            (true, false) => "main-only",
            (false, true) => "branch-only",
            (false, false) => unreachable!("at least one row differs"),
        };
        changes.push(json!({"relation":relation,"key":key,"kind":kind,"base":base,"main":main,"branch":branch}));
    }
    Ok(json!({
        "checkpoint":checkpoint, "workload":point.workload, "revision":point.revision,
        "mainRevision":before.revision, "branchRevision":after.revision,
        "changes":changes
    }))
}
