//! Stores source separately from executable plans. A plan owns one bundle
//! reference. A manifest owns its files once across all its plans (STORE-82).

use std::collections::{BTreeMap, BTreeSet};

use commonfabric_core_ir::bundle::{BundleError, SourceManifest, content_hash, valid_path};
use commonfabric_core_ir::plan::{ExecutablePlan, LineageId, PlanHash, SuccessionStatement};
use rusqlite::params;

use super::{
    Database, Error, Result, Snapshot, Store, decode_retained_plan, fetch_blob, release_blob,
    retain_blob,
};

type Hash = [u8; 32];

/// Decodes a stored succession statement. One in the earlier version is
/// refused, with a warning that says why.
fn stored_succession(bytes: &[u8]) -> Result<SuccessionStatement> {
    if SuccessionStatement::is_earlier_version(bytes) {
        commonfabric_core_identity::warn_old_style("a stored succession statement");
    }
    Ok(SuccessionStatement::decode(bytes)?)
}

/// Canonical bytes supplied by a compiler, or a manifest from `SourceFiles::record`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceBundleRecord {
    pub bundle_hash: Hash,
    pub entry: String,
    pub compiler_version: String,
    pub bytes: Vec<u8>,
}

/// Source texts and the returned lock, kept byte for byte.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceFiles {
    pub entry: String,
    pub modules: BTreeMap<String, Vec<u8>>,
    pub lock: Vec<u8>,
}

/// One executable and its declaration within a compile's bundle.
pub struct SourcePlan<'a> {
    pub plan: &'a ExecutablePlan,
    pub entry: &'a str,
    pub export: &'a str,
    pub debug: Option<&'a [u8]>,
}

/// The source of one plan. For a manifest, `entry` names the declaring
/// module and `files.entry` names the compile's root module.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoredSourceBundle {
    pub bundle_hash: Hash,
    pub entry: String,
    pub compiler_version: String,
    pub bytes: Vec<u8>,
    pub export: String,
    pub debug: Option<Vec<u8>>,
    pub files: Option<SourceFiles>,
}

impl From<BundleError> for Error {
    fn from(error: BundleError) -> Self {
        Error::Format(match error {
            BundleError::InvalidPath | BundleError::MissingEntry => {
                "Invalid source module or entry path"
            }
            BundleError::InvalidText => "Source module is not UTF-8",
            BundleError::LimitExceeded => "Source bundle exceeds limits",
            _ => "Invalid source manifest",
        })
    }
}

impl SourceFiles {
    fn manifest(&self) -> Result<SourceManifest> {
        Ok(SourceManifest::from_files(
            &self.entry,
            &self.modules,
            Some(&self.lock),
        )?)
    }

    /// Computes a canonical manifest for `install_plans_with_source`.
    pub fn record(&self, compiler_version: impl Into<String>) -> Result<SourceBundleRecord> {
        let (bytes, hash) = self.manifest()?.encode_hashed()?;
        Ok(SourceBundleRecord {
            bundle_hash: hash.0,
            entry: self.entry.clone(),
            compiler_version: compiler_version.into(),
            bytes,
        })
    }
}

/// File digests checked once for the entire save, before the SQL transaction.
pub(super) struct CheckedBundle<'a> {
    pub(super) record: &'a SourceBundleRecord,
    files: BTreeMap<Hash, &'a [u8]>,
}

impl SourceBundleRecord {
    pub(super) fn validate<'a>(
        &'a self,
        plans: &[SourcePlan<'_>],
        files: Option<&'a SourceFiles>,
    ) -> Result<CheckedBundle<'a>> {
        if plans.is_empty()
            || self.compiler_version.is_empty()
            || !valid_path(&self.entry)
            || plans
                .iter()
                .any(|p| !valid_path(p.entry) || p.export.is_empty())
        {
            return Err(Error::Format("Invalid source record"));
        }
        if content_hash(&self.bytes) != self.bundle_hash {
            return Err(Error::Format("Source bundle hash mismatch"));
        }
        let mut checked = CheckedBundle {
            record: self,
            files: BTreeMap::new(),
        };
        if let Some(files) = files {
            let manifest = files.manifest()?;
            if self.entry != files.entry
                || plans.iter().any(|p| !files.modules.contains_key(p.entry))
                || manifest.encode()? != self.bytes
            {
                return Err(Error::Format(
                    "Source files differ from the bundle manifest",
                ));
            }
            for (name, hash) in manifest.modules {
                checked.files.insert(hash, &files.modules[&name]);
            }
            if let Some(hash) = manifest.lock_hash {
                checked.files.insert(hash, &files.lock);
            }
        } else if SourceManifest::decode(&self.bytes).is_ok() {
            // Accepting the manifest alone would let a re-save release all
            // of its files while leaving the same bundle hash installed.
            return Err(Error::Format(
                "Source manifest requires its modules and lock",
            ));
        }
        Ok(checked)
    }
}

impl<'a> SourcePlan<'a> {
    pub(super) fn plain(plan: &'a ExecutablePlan) -> Self {
        Self {
            plan,
            entry: "",
            export: "default",
            debug: None,
        }
    }
}

/// Retrieves the content-addressed lock without loading source modules
/// or debug data into an ordinary view or event.
fn source_lock(db: &Database, hash: PlanHash) -> Result<Option<Vec<u8>>> {
    let Some(manifest) = db
        .query(
            "SELECT bundle_hash FROM plans
             WHERE hash=? AND has_files=1 AND bundle_hash IS NOT NULL",
            [hash.0],
            |row| row.get::<_, Hash>(0),
        )?
        .pop()
    else {
        return Ok(None);
    };
    let lock = SourceManifest::decode(&blob(db, &manifest)?)?
        .lock_hash
        .ok_or(Error::Format("Stored source has no lock"))?;
    blob(db, &lock).map(Some)
}

impl Store {
    /// Installs one executable with an optional self-contained bundle.
    /// A plan-only install preserves any source already held for that hash.
    pub fn install_plan_with_source(
        &mut self,
        plan: &ExecutablePlan,
        source: Option<&SourceBundleRecord>,
    ) -> Result<()> {
        let mut item = SourcePlan::plain(plan);
        if let Some(record) = source {
            item.entry = &record.entry;
        }
        self.install(&[item], source.map(|record| (record, None)), None)
    }

    /// Installs the root and sub-plans of one authorized save atomically.
    /// Supply the files for a manifest, or `None` for self-contained bytes.
    pub fn install_plans_with_source(
        &mut self,
        plans: &[SourcePlan<'_>],
        record: &SourceBundleRecord,
        files: Option<&SourceFiles>,
    ) -> Result<()> {
        self.install(plans, Some((record, files)), None)
    }

    /// Attaches one principal's canonical statement to an installed LIFE-62 hop.
    /// The caller authenticates the signature. Replaying identical bytes is safe.
    pub fn record_succession(&mut self, statement: &SuccessionStatement) -> Result<()> {
        let claim = &statement.claim;
        let bytes = statement.encode()?;
        self.transact(|db, _| {
            let changed = db.execute(
                "UPDATE plan_history AS successor SET statement = ?1
                 WHERE lineage = ?2 AND plan = ?3 AND (statement IS NULL OR statement = ?1)
                   AND EXISTS (SELECT 1 FROM plan_history AS prior
                       WHERE prior.lineage = ?2 AND prior.position = successor.position - 1
                         AND prior.plan = ?4
                         AND (?5 IS NULL OR (prior.bundle = ?5 AND successor.bundle = ?5)))",
                params![
                    bytes,
                    claim.lineage.0,
                    claim.successor_plan_hash.0,
                    claim.predecessor_plan_hash.0,
                    claim.bundle_hash
                ],
            )?;
            if changed != 1 {
                return Err(Error::Format("Expected one matching succession hop"));
            }
            // Park must leave only the metadata frame for WAL validation.
            db.execute(
                "INSERT OR IGNORE INTO meta VALUES ('plans_pending_checkpoint', x'01')",
                [],
            )?;
            Ok(())
        })
    }

    /// Reads signed statements in installation order, independently of signing order.
    pub fn successions(&self, lineage: LineageId) -> Result<Vec<SuccessionStatement>> {
        let mut statements = Vec::new();
        let mut previous = None;
        self.visit_history(lineage, |plan, bundle, signed| {
            if let Some(bytes) = signed {
                let statement = stored_succession(bytes)?;
                let claim = &statement.claim;
                let Some((prior, prior_bundle)) = previous else {
                    return Err(Error::Format("Succession has no predecessor"));
                };
                if claim.lineage != lineage
                    || claim.predecessor_plan_hash != prior
                    || claim.successor_plan_hash != plan
                    || claim
                        .bundle_hash
                        .is_some_and(|hash| hash != prior_bundle || hash != bundle)
                {
                    return Err(Error::Format("Succession differs from the installed hop"));
                }
                statements.push(statement);
            }
            // An unsigned install still determines the next hop's predecessor.
            previous = Some((plan, bundle));
            Ok(())
        })?;
        Ok(statements)
    }

    /// Returns the ordered plan and bundle identities written by source installs.
    pub fn succession_history(&self, lineage: LineageId) -> Result<Vec<(PlanHash, Hash)>> {
        let mut versions = Vec::new();
        self.visit_history(lineage, |plan, bundle, _| {
            versions.push((plan, bundle));
            Ok(())
        })?;
        Ok(versions)
    }

    /// Reads the lineage of a retained declaration, including an import
    /// whose root owns the installation history.
    pub fn source_history(&self, hash: PlanHash) -> Result<Vec<(PlanHash, Hash)>> {
        let bytes = self
            .db
            .query(
                "SELECT executable FROM plans WHERE hash = ?",
                [hash.0],
                |row| row.get::<_, Vec<u8>>(0),
            )?
            .pop()
            .ok_or(Error::Format("Missing source executable"))?;
        self.succession_history(decode_retained_plan(hash, &bytes)?.header.lineage)
    }

    fn visit_history(
        &self,
        lineage: LineageId,
        mut visit: impl FnMut(PlanHash, Hash, Option<&[u8]>) -> Result<()>,
    ) -> Result<()> {
        if !has_history(&self.db)? {
            return Ok(());
        }
        let mut expected = 0;
        self.db.scan(
            "SELECT position, plan, bundle, statement FROM plan_history WHERE lineage = ? ORDER BY position",
            [lineage.0],
            |row| {
                if row.get::<_, i64>(0)? != expected {
                    return Err(Error::Format("Nonconsecutive plan history"));
                }
                expected += 1;
                let signed = row.get_ref(3)?.as_blob_or_null()
                    .map_err(|_| Error::Format("Invalid succession bytes"))?;
                visit(PlanHash(row.get(1)?), row.get(2)?, signed)?;
                Ok(true)
            },
        )
    }

    /// Reads the plan's source identity without fetching the bundle or modules (STORE-82).
    pub fn source_bundle_hash(&self, hash: PlanHash) -> Result<Option<Hash>> {
        Ok(self
            .db
            .query(
                "SELECT bundle_hash FROM plans WHERE hash = ? AND bundle_hash IS NOT NULL",
                [hash.0],
                |row| row.get(0),
            )?
            .pop())
    }

    /// The lock that was saved with a plan, or `None` for one without source.
    pub fn source_lock(&self, hash: PlanHash) -> Result<Option<Vec<u8>>> {
        source_lock(&self.db, hash)
    }

    /// The path that a plan's declaration has in the lock of its bundle, such
    /// as `entry#Note`. It is absent for a plan stored without its source.
    pub fn declaration_path(&self, hash: PlanHash) -> Result<Option<String>> {
        let Some((manifest, module, export)) = self
            .db
            .query(
                "SELECT bundle_hash,entry_path,export_name FROM plans
                 WHERE hash=? AND has_files=1 AND bundle_hash IS NOT NULL
                 AND entry_path IS NOT NULL AND export_name IS NOT NULL",
                [hash.0],
                |row| {
                    Ok((
                        row.get::<_, Hash>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                },
            )?
            .pop()
        else {
            return Ok(None);
        };
        let entry = SourceManifest::decode(&blob(&self.db, &manifest)?)?.entry;
        let module = if module == entry { "entry" } else { &module };
        Ok(Some(format!("{module}#{export}")))
    }

    /// Reads source on demand. The caller checks plan delivery permission
    /// before looking up the hash (LABEL-96).
    pub fn source_bundle(&self, hash: PlanHash) -> Result<Option<StoredSourceBundle>> {
        read(&self.db, hash)
    }
}

impl Snapshot<'_> {
    /// The lock that was saved with a plan, or `None` for one without source.
    pub fn source_lock(&self, hash: PlanHash) -> Result<Option<Vec<u8>>> {
        source_lock(self.db, hash)
    }

    /// Reads the authorized plan's source in this request's snapshot.
    pub fn source_bundle(&self, hash: PlanHash) -> Result<Option<StoredSourceBundle>> {
        read(self.db(), hash)
    }
}

pub(super) fn migrate(db: &Database) -> Result<()> {
    if db
        .query(
            "SELECT 1 FROM pragma_table_info('plans') WHERE name='bundle_hash'",
            [],
            |_| Ok(()),
        )?
        .is_empty()
    {
        db.batch(
            "ALTER TABLE plans ADD COLUMN bundle_hash BLOB;
             ALTER TABLE plans ADD COLUMN entry_path TEXT;
             ALTER TABLE plans ADD COLUMN compiler_version TEXT;
             ALTER TABLE plans ADD COLUMN export_name TEXT;
             ALTER TABLE plans ADD COLUMN debug_hash BLOB;
             ALTER TABLE plans ADD COLUMN has_files INTEGER;",
        )?;
    }
    Ok(())
}

fn blob(db: &Database, hash: &Hash) -> Result<Vec<u8>> {
    fetch_blob(db, hash)?.ok_or(Error::Format("Missing or corrupt source blob"))
}

fn read(db: &Database, hash: PlanHash) -> Result<Option<StoredSourceBundle>> {
    let Some((bundle_hash, entry, compiler_version, export, debug_hash, has_files)) = db
        .query(
            "SELECT bundle_hash, entry_path, compiler_version, export_name, debug_hash, has_files
             FROM plans WHERE hash = ? AND bundle_hash IS NOT NULL",
            [hash.0],
            |row| {
                Ok((
                    row.get::<_, Hash>(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get::<_, Option<Hash>>(4)?,
                    row.get::<_, bool>(5)?,
                ))
            },
        )?
        .pop()
    else {
        return Ok(None);
    };
    let bytes = blob(db, &bundle_hash)?;
    let files = if has_files {
        let manifest = SourceManifest::decode(&bytes)?;
        let lock_hash = manifest
            .lock_hash
            .ok_or(Error::Format("Stored source has no lock"))?;
        let mut modules = BTreeMap::new();
        for (name, hash) in manifest.modules {
            let source = blob(db, &hash)?;
            if name == manifest.entry || name.ends_with(".ts") || name.ends_with(".tsx") {
                str::from_utf8(&source).map_err(|_| BundleError::InvalidText)?;
            }
            modules.insert(name, source);
        }
        Some(SourceFiles {
            entry: manifest.entry,
            modules,
            lock: blob(db, &lock_hash)?,
        })
    } else {
        None
    };
    Ok(Some(StoredSourceBundle {
        bundle_hash,
        entry,
        compiler_version,
        bytes,
        export,
        files,
        debug: debug_hash.map(|hash| blob(db, &hash)).transpose()?,
    }))
}

// A blob can also be held by a row or a log entry. Only plan links decide
// whether a manifest still owns references to its children.
fn held(db: &Database, hash: &Hash) -> Result<bool> {
    Ok(!db
        .query(
            "SELECT 1 FROM plans WHERE bundle_hash = ? AND has_files = 1 LIMIT 1",
            [hash],
            |_| Ok(()),
        )?
        .is_empty())
}

fn has_history(db: &Database) -> Result<bool> {
    Ok(!db
        .query(
            "SELECT 1 FROM sqlite_schema WHERE type='table' AND name='plan_history'",
            [],
            |_| Ok(()),
        )?
        .is_empty())
}

/// Migrates on the first source write so opening a space never reads history.
/// Only a unique retained version identifies a legacy predecessor unambiguously.
/// A plan that this build cannot decode can belong to any lineage, and then no
/// version is known to be unique. The predecessors stay unknown after that.
pub(super) fn prepare_history(db: &Database) -> Result<()> {
    if has_history(db)? {
        return Ok(());
    }
    db.batch(
        "CREATE TABLE plan_history (
        lineage BLOB NOT NULL, position INTEGER NOT NULL, plan BLOB NOT NULL,
        bundle BLOB NOT NULL, statement BLOB, PRIMARY KEY(lineage, position)
    ) WITHOUT ROWID",
    )?;
    let mut prior = BTreeMap::new();
    let mut complete = true;
    db.scan(
        "SELECT hash, executable, bundle_hash FROM plans WHERE bundle_hash IS NOT NULL",
        [],
        |row| {
            let (key, plan) = super::retained_plan_row(row)?;
            let bundle: Hash = row.get(2)?;
            let Ok(plan) = plan else {
                complete = false;
                return Ok(true);
            };
            prior
                .entry(plan.header.lineage)
                .and_modify(|version| *version = None)
                .or_insert(Some((key.0, bundle)));
            Ok(true)
        },
    )?;
    if !complete {
        return Ok(());
    }
    for (lineage, version) in prior {
        if let Some((hash, bundle)) = version {
            db.execute(
                "INSERT INTO plan_history VALUES (?, 0, ?, ?, NULL)",
                params![lineage.0, hash, bundle],
            )?;
        }
    }
    Ok(())
}

/// Records the writer's order independently of any signer or trust decision.
pub(super) fn record_install(
    db: &Database,
    lineage: LineageId,
    hash: PlanHash,
    bundle: Hash,
) -> Result<()> {
    let last = db
        .query(
            "SELECT position, plan, bundle, statement FROM plan_history
             WHERE lineage = ? ORDER BY position DESC LIMIT 1",
            [lineage.0],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Hash>(1)?,
                    row.get::<_, Hash>(2)?,
                    row.get::<_, Option<Vec<u8>>>(3)?,
                ))
            },
        )?
        .pop();
    if let Some((position, plan, old, signed)) = &last
        && *plan == hash.0
    {
        if *old != bundle {
            if let Some(bytes) = signed
                && stored_succession(bytes)?.claim.bundle_hash.is_some()
            {
                return Err(Error::Format("Cannot replace a signed succession bundle"));
            }
            db.execute(
                "UPDATE plan_history SET bundle = ? WHERE lineage = ? AND position = ?",
                params![bundle, lineage.0, position],
            )?;
        }
        return Ok(());
    }
    db.execute(
        "INSERT INTO plan_history VALUES (?, ?, ?, ?, NULL)",
        params![
            lineage.0,
            last.map_or(Some(0), |(position, ..)| position.checked_add(1))
                .ok_or(Error::Format("Plan history position overflow"))?,
            hash.0,
            bundle
        ],
    )?;
    Ok(())
}

pub(super) fn link(
    db: &Database,
    hash: PlanHash,
    item: &SourcePlan<'_>,
    checked: &CheckedBundle<'_>,
) -> Result<()> {
    let record = checked.record;

    let has_files = !checked.files.is_empty();
    let (previous, previous_debug, had_files) = db
        .query(
            "SELECT bundle_hash, debug_hash, has_files FROM plans WHERE hash = ?",
            [hash.0],
            |row| {
                Ok((
                    row.get::<_, Option<Hash>>(0)?,
                    row.get::<_, Option<Hash>>(1)?,
                    row.get::<_, Option<bool>>(2)?,
                ))
            },
        )?
        .pop()
        .ok_or(Error::Format("Source has no installed plan"))?;
    let debug = item.debug.map(content_hash);
    if previous != Some(record.bundle_hash) {
        retain_blob(db, &record.bundle_hash, &record.bytes)?;
    }
    if has_files && !held(db, &record.bundle_hash)? {
        for (hash, bytes) in &checked.files {
            retain_blob(db, hash, bytes)?;
        }
    }
    if let (Some(debug), Some(bytes)) = (debug, item.debug)
        && previous_debug != Some(debug)
    {
        retain_blob(db, &debug, bytes)?;
    }
    db.execute(
        "UPDATE plans SET bundle_hash=?, entry_path=?, compiler_version=?, export_name=?,
            debug_hash=?, has_files=? WHERE hash=?",
        params![
            record.bundle_hash,
            item.entry,
            record.compiler_version,
            item.export,
            debug,
            has_files,
            hash.0
        ],
    )?;
    if let Some(old) = previous
        && old != record.bundle_hash
    {
        if had_files == Some(true) && !held(db, &old)? {
            let manifest = SourceManifest::decode(&blob(db, &old)?)?;
            let hashes: BTreeSet<_> = manifest
                .modules
                .into_values()
                .chain(manifest.lock_hash)
                .collect();
            for hash in hashes {
                release_blob(db, &hash)?;
            }
        }
        release_blob(db, &old)?;
    }
    if let Some(old) = previous_debug
        && debug != Some(old)
    {
        release_blob(db, &old)?;
    }
    Ok(())
}
