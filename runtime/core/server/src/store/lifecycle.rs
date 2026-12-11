//! Operator rehearsal for the exact, universally readable Checklist fixture.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, DirBuilder, OpenOptions},
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

use rusqlite::{Connection, OpenFlags, Transaction};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{Store, row_storage, snapshot, upgrade::Artifact};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Rows = BTreeMap<String, Item>;

pub(super) const PLAN: &str = "a22b1b0b4df3095d53468cfcbf66cb26bde21f3c43346c5ff8ed6d26310a33fd";
const SOURCE_DIGEST: &str = "5eb4a0d4f61bffb147deafc18c47e9412b6671d0e6b5b2b87055fcef5ebbef3a";
const BRANCH_DATABASE: &str = "branch.sqlite";
const FORMAT: u32 = 1;

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Item {
    title: String,
    done: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Checkpoint {
    format: u32,
    origin: String,
    generation: i64,
    revision: i64,
    sequence: i64,
    artifact: Artifact,
    rows: Rows,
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
    touched: BTreeSet<String>,
}

fn verified(artifact: &Artifact) -> Result<()> {
    let program = artifact
        .verified_program(false, false)
        .map_err(|error| error.message)?;
    if program.digest != PLAN
        || !program.compiled.all_rows_visible()
        || program.compiled.has_scheduled_effects()
        || !program.layouts.is_empty()
    {
        return Err("Only the exact public Checklist fixture can be rehearsed".into());
    }
    Ok(())
}

fn read_database(path: &Path) -> Result<Connection> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(std::time::Duration::from_secs(5))?;
    commonfabric_core_store::search::register(&db)?;
    Ok(db)
}

pub(super) fn unlabeled_checklist(tx: &Transaction<'_>) -> rusqlite::Result<bool> {
    let protected: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM crr_declared_policy)
             OR EXISTS(SELECT 1 FROM crr_view_grant)
             OR EXISTS(SELECT 1 FROM crr_confidentiality)
             OR EXISTS(SELECT 1 FROM crr_integrity)
             OR EXISTS(SELECT 1 FROM crr_label_position)
             OR EXISTS(SELECT 1 FROM spaces WHERE workload='checklist' AND scope<>'')",
        [],
        |row| row.get(0),
    )?;
    Ok(!protected)
}

fn position(tx: &Transaction<'_>, since: Option<i64>) -> Result<Position> {
    if !unlabeled_checklist(tx)? {
        return Err("The Checklist rehearsal requires an unlabeled public fixture store".into());
    }
    let (store, generation, revision): (String, i64, i64) = tx
        .query_row(
            "SELECT w.store_id,w.generation,s.revision FROM writer_meta w CROSS JOIN spaces s
         WHERE w.singleton=1 AND s.workload='checklist' AND s.scope='' AND s.plan_hash=?",
            [PLAN],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .map_err(|_| "No space with the exact public Checklist fixture plan")?;
    let sequence: i64 = tx.query_row(
        "SELECT coalesce(max(sequence),0) FROM event_batches WHERE workload='checklist' AND scope=''",
        [], |row| row.get(0),
    )?;
    let state = snapshot(tx, "checklist", "").map_err(|error| error.message)?;
    let mut state: BTreeMap<String, Rows> = serde_json::from_value(state)?;
    let rows = state.remove("items").unwrap_or_default();
    if !state.is_empty() {
        return Err("Unexpected relation in the Checklist fixture".into());
    }
    let mut touched = BTreeSet::new();
    if let Some(since) = since {
        if since > sequence {
            return Err("The store is behind the comparison position".into());
        }
        let mut stmt = tx.prepare(
            "SELECT prior_rows FROM event_batches WHERE workload='checklist' AND scope='' AND sequence>? ORDER BY sequence",
        )?;
        for encoded in stmt.query_map([since], |row| row.get::<_, String>(0))? {
            let all: BTreeMap<String, BTreeMap<String, Option<Item>>> =
                serde_json::from_str(&encoded?)?;
            for (relation, prior) in all {
                if relation != "items" {
                    return Err("Unexpected relation in the Checklist batch log".into());
                }
                touched.extend(prior.into_keys());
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

pub(crate) fn checkpoint(database: &Path, output: &Path, source: String) -> Result<PathBuf> {
    private(output)?;
    if digest(source.as_bytes()) != SOURCE_DIGEST {
        return Err("Unexpected Checklist rehearsal source".into());
    }
    let mut db = read_database(database)?;
    let tx = db.transaction()?;
    let state = position(&tx, None)?;
    let encoded: String = tx.query_row(
        "SELECT artifact FROM crr_installed_patterns WHERE name='checklist' AND digest=?",
        [PLAN],
        |row| row.get(0),
    )?;
    let mut artifact: Artifact = serde_json::from_str(&encoded)?;
    verified(&artifact)?;
    // Only the known fixture source and minimal display metadata move.
    artifact.source = Some(source);
    artifact.display = Some(json!({"title":"Checklist rehearsal"}));
    let bytes = serde_json::to_vec(&Checkpoint {
        format: FORMAT,
        origin: state.store,
        generation: state.generation,
        revision: state.revision,
        sequence: state.sequence,
        artifact,
        rows: state.rows,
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
    let point: Checkpoint = serde_json::from_slice(&bytes)?;
    if point.format != FORMAT {
        return Err("Unsupported checkpoint format".into());
    }
    verified(&point.artifact)?;
    if point
        .artifact
        .source
        .as_ref()
        .is_none_or(|source| digest(source.as_bytes()) != SOURCE_DIGEST)
        || point.artifact.display != Some(json!({"title":"Checklist rehearsal"}))
    {
        return Err("Unexpected source or display in the Checklist checkpoint".into());
    }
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
        .install_pattern("checklist", point.artifact)
        .map_err(|error| error.message)?;
    let tx = store.db.transaction()?;
    // This is the initial read baseline in a new store. Later changes use normal events.
    for (key, row) in point.rows {
        let body = serde_json::to_value(row)?;
        row_storage::write(&tx, "checklist", "", "items", &key, body.as_object())
            .map_err(|error| error.message)?;
    }
    let state = position(&tx, None)?;
    if state.store == point.origin || state.revision != 0 || state.sequence != 0 {
        return Err("The branch did not start with a fresh identity and log".into());
    }
    tx.commit()?;
    drop(store);
    save_new(&destination.join("catalog.json"), b"[]\n")?;
    save_new(
        &destination.join("branch.json"),
        &serde_json::to_vec(&Branch {
            format: FORMAT,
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
    if record.format != FORMAT || record.checkpoint != checkpoint || record.store == point.origin {
        return Err("The branch does not descend from this checkpoint".into());
    }
    let mut main_db = read_database(main)?;
    let before = position(&main_db.transaction()?, Some(point.sequence))?;
    let mut fork_db = read_database(&branch.join(BRANCH_DATABASE))?;
    let after = position(&fork_db.transaction()?, Some(0))?;
    if before.store != point.origin
        || before.generation != point.generation
        || before.revision < point.revision
        || after.store != record.store
        || after.generation != record.generation
    {
        return Err("The comparison stores do not match checkpoint lineage".into());
    }
    let ids = point
        .rows
        .keys()
        .chain(before.rows.keys())
        .chain(after.rows.keys())
        .collect::<BTreeSet<_>>();
    let mut changes = Vec::new();
    for key in ids {
        let base = point.rows.get(key);
        let main = before.rows.get(key);
        let branch = after.rows.get(key);
        if main == base && branch == base {
            continue;
        }
        let main_changed = main != base || before.touched.contains(key);
        let branch_changed = branch != base || after.touched.contains(key);
        let kind = match (main_changed, branch_changed) {
            (true, true) if main == branch => "agreement",
            (true, true) => "conflict",
            (true, false) => "main-only",
            (false, true) => "branch-only",
            (false, false) => unreachable!("at least one row differs"),
        };
        changes.push(json!({"key":key,"kind":kind,"base":base,"main":main,"branch":branch}));
    }
    Ok(json!({
        "checkpoint":checkpoint, "revision":point.revision,
        "mainRevision":before.revision, "branchRevision":after.revision,
        "changes":changes
    }))
}
