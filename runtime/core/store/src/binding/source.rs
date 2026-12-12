//! Stores source separately from executable plans. A plan owns one bundle
//! reference. A manifest owns its files once across all its plans (STORE-82).

use std::collections::{BTreeMap, BTreeSet};

use commonfabric_core_ir::plan::{ExecutablePlan, PlanHash};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_bytes::ByteArray;
use sha2::{Digest, Sha256};

use super::{
    Database, Error, Result, Snapshot, Store, fetch_blob, from_bytes, release_blob, retain_blob,
    to_bytes,
};

type Hash = [u8; 32];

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

// The store's MessagePack tuple follows PLAN-92 field order. Binary digests
// keep the encoding independent of integer widths.
#[derive(Serialize, Deserialize)]
struct Manifest {
    modules: BTreeMap<String, ByteArray<32>>,
    entry: String,
    lock: ByteArray<32>,
}

fn digest(bytes: &[u8]) -> Hash {
    Sha256::digest(bytes).into()
}

fn valid_path(path: &str) -> bool {
    !path.contains(['\0', '\\', ':']) && path.split('/').all(|p| !matches!(p, "" | "." | ".."))
}

impl SourceFiles {
    fn manifest(&self) -> Result<Manifest> {
        if !self.modules.contains_key(&self.entry) || !self.modules.keys().all(|p| valid_path(p)) {
            return Err(Error::Format("Invalid source module or entry path"));
        }
        Ok(Manifest {
            modules: self
                .modules
                .iter()
                .map(|(name, bytes)| (name.clone(), ByteArray::new(digest(bytes))))
                .collect(),
            entry: self.entry.clone(),
            lock: ByteArray::new(digest(&self.lock)),
        })
    }

    /// Computes a canonical manifest for `install_plans_with_source`.
    pub fn record(&self, compiler_version: impl Into<String>) -> Result<SourceBundleRecord> {
        let bytes = to_bytes(&self.manifest()?)?;
        Ok(SourceBundleRecord {
            bundle_hash: digest(&bytes),
            entry: self.entry.clone(),
            compiler_version: compiler_version.into(),
            bytes,
        })
    }
}

/// File digests checked once for the entire save, before the SQL transaction.
pub(super) struct CheckedBundle<'a> {
    record: &'a SourceBundleRecord,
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
        if digest(&self.bytes) != self.bundle_hash {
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
                || to_bytes(&manifest)? != self.bytes
            {
                return Err(Error::Format(
                    "Source files differ from the bundle manifest",
                ));
            }
            for (name, hash) in manifest.modules {
                checked.files.insert(*hash, &files.modules[&name]);
            }
            checked.files.insert(*manifest.lock, &files.lock);
        } else if let Ok(manifest) = from_bytes::<Manifest>(&self.bytes)
            && to_bytes(&manifest)? == self.bytes
        {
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
        self.install(
            &[item],
            source.map(|record| (record, None)),
            existing_visibility,
        )
    }

    /// Installs the root and sub-plans of one authorized save atomically.
    /// Supply the files for a manifest, or `None` for self-contained bytes.
    pub fn install_plans_with_source(
        &mut self,
        plans: &[SourcePlan<'_>],
        record: &SourceBundleRecord,
        files: Option<&SourceFiles>,
    ) -> Result<()> {
        self.install(plans, Some((record, files)), existing_visibility)
    }

    /// Reads source on demand. The caller checks plan delivery permission
    /// before looking up the hash (LABEL-96).
    pub fn source_bundle(&self, hash: PlanHash) -> Result<Option<StoredSourceBundle>> {
        read(&self.db, hash)
    }
}

fn existing_visibility(
    _: crate::schema::RelationKey,
    _: crate::schema::Index,
    _: &super::Row,
) -> Result<crate::LabelClassId> {
    Err(Error::Format(
        "A new index on existing rows needs visibility classes",
    ))
}

impl Snapshot<'_> {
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
        let manifest: Manifest = from_bytes(&bytes)?;
        let mut modules = BTreeMap::new();
        for (name, hash) in manifest.modules {
            modules.insert(name, blob(db, &hash)?);
        }
        Some(SourceFiles {
            entry: manifest.entry,
            modules,
            lock: blob(db, &manifest.lock)?,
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
    let debug = item.debug.map(digest);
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
            let manifest: Manifest = from_bytes(&blob(db, &old)?)?;
            let hashes: BTreeSet<_> = manifest
                .modules
                .into_values()
                .chain([manifest.lock])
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
