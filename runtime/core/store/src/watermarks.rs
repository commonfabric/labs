//! STORE-87 metadata belongs to the same transaction as its interface rows.
//! Occurrences retain their birth generation when a backup forks (XSPACE-64).

use crate::{
    binding::{Database, Error, Result, Snapshot, Writer},
    log::meta,
};
use rusqlite::params;
use serde::{Deserialize, Serialize};

// Keep the SQLite schema of spaces without foreign bindings small.
// Loading the schema is on every cold read path.
const TABLES: &str = r"
CREATE TABLE IF NOT EXISTS upstream_watermarks (
 source_space BLOB, export_key BLOB, source_gen INTEGER NOT NULL,
 source_batch INTEGER NOT NULL, source_space_pos INTEGER NOT NULL,
 export_rev INTEGER NOT NULL, next_clock_ms INTEGER, authority_deps BLOB NOT NULL,
 PRIMARY KEY(source_space,export_key)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS export_changes (
 export_key BLOB, revision INTEGER, changes BLOB, batch INTEGER NOT NULL, PRIMARY KEY(export_key,revision)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS rule_occurrences (
 source_space BLOB, watch BLOB, origin_gen INTEGER, source_pos INTEGER, ordinal INTEGER,
 batch INTEGER NOT NULL, before_label BLOB, after_label BLOB,
 PRIMARY KEY(source_space,watch,origin_gen,source_pos,ordinal)) WITHOUT ROWID;
";
fn prepare_exports(db: &Database) -> Result<()> {
    db.batch(TABLES)?;
    if db
        .query(
            "SELECT 1 FROM pragma_table_info('export_changes') WHERE name='batch'",
            [],
            |_| Ok(()),
        )?
        .is_empty()
    {
        db.batch("ALTER TABLE export_changes ADD COLUMN batch INTEGER NOT NULL DEFAULT 0")?;
    }
    db.batch("CREATE INDEX IF NOT EXISTS export_batch ON export_changes(batch)")
}

fn installed(db: &Database) -> Result<bool> {
    Ok(!db
        .query(
            "SELECT 1 FROM sqlite_schema WHERE name='upstream_watermarks'",
            [],
            |_| Ok(()),
        )?
        .is_empty())
}

pub use crate::two_commit::SpaceId;
pub type Authority = (SpaceId, u64, u64, u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
pub struct ExportKey {
    pub instance: [u8; 32],
    pub export: u64,
    pub params_digest: [u8; 32],
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Watermark {
    pub source_space: SpaceId,
    pub source_gen: u64,
    pub source_batch: u64,
    pub source_space_pos: u64,
    pub export_rev: u64,
    pub next_clock_ms: Option<u64>,
    pub authority_deps: Vec<Authority>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
pub struct RetryKey {
    pub source_space: SpaceId,
    pub origin_gen: u64,
    pub source_pos: u64,
    pub ordinal: u32,
}

impl RetryKey {
    pub fn admission_key(self) -> Vec<u8> {
        crate::two_commit::Ticket {
            source: self.source_space,
            generation: self.origin_gen,
            batch: self.source_pos,
            ordinal: self.ordinal,
        }
        .retry_key()
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Occurrence {
    pub key: RetryKey,
    pub batch: u64,
    pub before_label: Option<Vec<u8>>,
    pub after_label: Option<Vec<u8>>,
}

/// Join both sides of each transition before a coalesced latest-state firing.
pub fn trigger_label(events: &[Occurrence]) -> Result<commonfabric_core_kernel::FactoredLabel> {
    let mut labels = events
        .iter()
        .flat_map(|e| e.before_label.iter().chain(&e.after_label))
        .map(|bytes| crate::two_commit::decode_label(bytes));
    let first = labels
        .next()
        .ok_or(Error::Format("Missing trigger labels"))??;
    labels.try_fold(first, |a, b| Ok(a.join(&b?)))
}

fn encode(value: &impl Serialize) -> Result<Vec<u8>> {
    rmp_serde::to_vec(value).map_err(|_| Error::Format("Invalid export metadata"))
}

fn revision(db: &Database, key: ExportKey) -> Result<u64> {
    Ok(db
        .query(
            "SELECT v FROM meta WHERE k='export_rev/' || hex(?)",
            [encode(&key)?],
            |r| r.get::<_, [u8; 8]>(0),
        )?
        .pop()
        .map_or(0, u64::from_le_bytes))
}

fn lineage(db: &Database) -> Result<Vec<(u64, u64)>> {
    let generation = meta(db, "generation")?;
    let chain: Vec<(u64, u64)> = match db
        .query("SELECT v FROM meta WHERE k='generation_lineage'", [], |r| {
            r.get::<_, Vec<u8>>(0)
        })?
        .pop()
    {
        Some(bytes) => rmp_serde::from_slice(&bytes).map_err(|_| Error::Format("restore-gap"))?,
        None if generation == 0 => vec![(0, 0)],
        None => return Err(Error::Format("restore-gap")),
    };
    let pos = meta(db, "space_position")?;
    if chain.first() != Some(&(0, 0))
        || chain
            .windows(2)
            .any(|w| w[0].0 >= w[1].0 || w[0].1 > w[1].1)
        || chain
            .last()
            .is_none_or(|&(g, p)| g != generation || p > pos)
    {
        return Err(Error::Format("restore-gap"));
    }
    // Generation numbers may skip sibling restores. The fork markers
    // in this file identify exactly the ancestors of this branch.
    let mut forks = db
        .query("SELECT k FROM meta WHERE k GLOB 'fork_batch/*'", [], |r| {
            r.get::<_, String>(0)
        })?
        .into_iter()
        .map(|key| {
            key["fork_batch/".len()..]
                .parse::<u64>()
                .map_err(|_| Error::Format("restore-gap"))
        })
        .collect::<Result<Vec<_>>>()?;
    forks.sort_unstable();
    if forks.into_iter().ne(chain.iter().skip(1).map(|&(g, _)| g)) {
        return Err(Error::Format("restore-gap"));
    }
    Ok(chain)
}

impl Writer<'_> {
    /// Call once per changed export in the final batch, including label and
    /// availability changes.
    pub fn advance_export(&self, key: ExportKey) -> Result<u64> {
        self.write_op(|db| {
            let next = revision(db, key)?
                .checked_add(1)
                .ok_or(Error::Format("Export revision exhausted"))?;
            db.execute(
                "INSERT OR REPLACE INTO meta VALUES('export_rev/' || hex(?),?)",
                params![encode(&key)?, next.to_le_bytes()],
            )?;
            Ok(next)
        })
    }

    /// Maintenance updates an interface without advancing its space partition.
    /// Index the changed identities by revision for other sleeping consumers.
    /// A NULL entry means that the entire bound projection was replaced.
    pub fn advance_derived_export(
        &self,
        key: ExportKey,
        changes: Option<&[([u8; 32], bool)]>,
    ) -> Result<u64> {
        let revision = self.advance_export(key)?;
        self.write_op(|db| {
            prepare_exports(db)?;
            let encoded = encode(&key)?;
            if changes.is_none() {
                db.execute("DELETE FROM export_changes WHERE export_key=?", [&encoded])?;
            }
            db.execute(
                "INSERT INTO export_changes VALUES(?,?,?,?)",
                params![
                    encoded,
                    revision,
                    changes.map(|v| encode(&v)).transpose()?,
                    meta(db, "batch")?
                ],
            )?;
            Ok(revision)
        })
    }

    /// Discard one page of history per maintenance transaction.
    pub fn trim_export_changes(&self) -> Result<usize> {
        self.write_op(|db| {
            if !installed(db)? {
                return Ok(0);
            }
            prepare_exports(db)?;
            db.execute(
                "DELETE FROM export_changes WHERE (export_key,revision) IN
                 (SELECT export_key,revision FROM export_changes
                  WHERE batch < ? ORDER BY batch LIMIT 256)",
                [meta(db, "history_floor")?],
            )
        })
    }

    /// Pass the minimum committed cursor of all registrations for this watch and generation.
    pub fn trim_occurrences(&self, watch: [u8; 32], through: RetryKey) -> Result<usize> {
        self.write_op(|db| {
            if !installed(db)? {
                return Ok(0);
            }
            db.execute(
                "DELETE FROM rule_occurrences
                 WHERE (source_space,watch,origin_gen,source_pos,ordinal) IN
                 (SELECT source_space,watch,origin_gen,source_pos,ordinal FROM rule_occurrences
                  WHERE source_space=? AND watch=? AND origin_gen=? AND (source_pos,ordinal)<=(?,?)
                  ORDER BY source_pos,ordinal LIMIT 256)",
                params![
                    through.source_space,
                    watch,
                    through.origin_gen,
                    through.source_pos,
                    through.ordinal
                ],
            )
        })
    }

    pub fn absorb(&self, key: ExportKey, w: &Watermark) -> Result<()> {
        self.write_op(|db| {
            db.batch(TABLES)?;
            db.execute(
                "INSERT OR REPLACE INTO upstream_watermarks VALUES(?,?,?,?,?,?,?,?)",
                params![
                    w.source_space,
                    encode(&key)?,
                    w.source_gen,
                    w.source_batch,
                    w.source_space_pos,
                    w.export_rev,
                    w.next_clock_ms,
                    encode(&w.authority_deps)?
                ],
            )?;
            Ok(())
        })
    }

    pub fn retain_occurrence(&self, watch: [u8; 32], event: &Occurrence) -> Result<()> {
        self.write_op(|db| {
            db.batch(TABLES)?;
            trigger_label(std::slice::from_ref(event))?;
            let k = event.key;
            if k.origin_gen != meta(db, "generation")?
                || (event.before_label.is_none() && event.after_label.is_none())
            {
                return Err(Error::Format("Invalid occurrence generation or labels"));
            }
            db.execute(
                "INSERT INTO rule_occurrences VALUES(?,?,?,?,?,?,?,?)",
                params![
                    k.source_space,
                    watch,
                    k.origin_gen,
                    k.source_pos,
                    k.ordinal,
                    event.batch,
                    event.before_label,
                    event.after_label
                ],
            )?;
            Ok(())
        })
    }

    /// Called on the restored file before it is published to readers.
    pub fn fork_generation(&self, new_gen: u64) -> Result<()> {
        self.write_op(|db| {
            if new_gen <= meta(db, "generation")? {
                return Err(Error::Format("Restore generation must advance"));
            }
            let mut chain = lineage(db)?;
            chain.push((new_gen, meta(db, "space_position")?));
            db.execute(
                "INSERT OR REPLACE INTO meta VALUES('generation_lineage',?)",
                [encode(&chain)?],
            )?;
            db.execute(
                "INSERT INTO meta VALUES(?,?)",
                params![
                    format!("fork_batch/{new_gen}"),
                    meta(db, "batch")?.to_le_bytes()
                ],
            )?;
            db.execute(
                "INSERT OR REPLACE INTO meta VALUES('generation',?)",
                [new_gen.to_le_bytes()],
            )?;
            Ok(())
        })
    }
}

impl Snapshot<'_> {
    pub fn export_rev(&self, key: ExportKey) -> Result<u64> {
        revision(self.db(), key)
    }
    pub fn fork_batch(&self, generation: u64) -> Result<u64> {
        if generation == 0 {
            return Ok(0);
        }
        self.db()
            .query(
                "SELECT v FROM meta WHERE k=?",
                [format!("fork_batch/{generation}")],
                |r| r.get::<_, [u8; 8]>(0),
            )?
            .pop()
            .map(u64::from_le_bytes)
            .ok_or(Error::Format("restore-gap"))
    }
    pub fn generation_lineage(&self) -> Result<Vec<(u64, u64)>> {
        lineage(self.db())
    }
    pub fn derived_changes(
        &self,
        key: ExportKey,
        after: u64,
    ) -> Result<Option<std::collections::BTreeMap<[u8; 32], bool>>> {
        let mut ids = std::collections::BTreeMap::new();
        let mut cursor = after;
        if installed(self.db())? {
            let entries = self.db().query(
                "SELECT revision,changes FROM export_changes
                 WHERE export_key=? AND revision>? ORDER BY revision",
                params![encode(&key)?, after],
                |r| Ok((r.get::<_, u64>(0)?, r.get::<_, Option<Vec<u8>>>(1)?)),
            )?;
            for (revision, bytes) in entries {
                let Some(bytes) = bytes else { return Ok(None) };
                if revision != cursor + 1 {
                    return Ok(None);
                }
                cursor = revision;
                let part: Vec<([u8; 32], bool)> = rmp_serde::from_slice(&bytes)
                    .map_err(|_| Error::Format("Invalid derived change index"))?;
                ids.extend(part);
            }
        }
        if cursor != self.export_rev(key)? {
            return Ok(None);
        }
        Ok(Some(ids))
    }

    pub fn watermark(&self, source: SpaceId, key: ExportKey) -> Result<Option<Watermark>> {
        if !installed(self.db())? {
            return Ok(None);
        }
        let value=self.db().query("SELECT source_gen,source_batch,source_space_pos,export_rev,next_clock_ms,authority_deps FROM upstream_watermarks WHERE source_space=? AND export_key=?",params![source,encode(&key)?],|r|{
            Ok((Watermark{source_space:source,source_gen:r.get(0)?,source_batch:r.get(1)?,source_space_pos:r.get(2)?,export_rev:r.get(3)?,next_clock_ms:r.get(4)?,authority_deps:vec![]},r.get::<_,Vec<u8>>(5)?))
        })?.pop();
        value
            .map(|(mut w, bytes)| {
                w.authority_deps = rmp_serde::from_slice(&bytes)
                    .map_err(|_| Error::Format("Invalid authority positions"))?;
                Ok(w)
            })
            .transpose()
    }

    pub fn occurrences(
        &self,
        source_space: SpaceId,
        watch: [u8; 32],
        origin_gen: u64,
        after: Option<(u64, u32)>,
        through: u64,
    ) -> Result<Vec<Occurrence>> {
        if !installed(self.db())? {
            return Ok(vec![]);
        }
        let (p, o) = after.unwrap_or_default();
        self.db().query("SELECT source_pos,ordinal,batch,before_label,after_label FROM rule_occurrences
          WHERE source_space=? AND watch=? AND origin_gen=? AND (source_pos,ordinal)>(?,?) AND source_pos<=?
          ORDER BY source_pos,ordinal",params![source_space,watch,origin_gen,if after.is_some(){crate::log::sql_position(p)?}else{-1},o,through],|r|{
            Ok(Occurrence{key:RetryKey{source_space,origin_gen,source_pos:r.get(0)?,ordinal:r.get(1)?},batch:r.get(2)?,before_label:r.get(3)?,after_label:r.get(4)?})
        })
    }
}

impl Snapshot<'_> {
    /// Last change to either grant that can supply this point fact.
    pub fn role_revision(&self, principal: [u8; 32]) -> Result<u64> {
        self.db()
            .query(
                "SELECT coalesce(max(changed_at),0) FROM members WHERE subject IN (?,x'')",
                [principal],
                |r| r.get(0),
            )?
            .pop()
            .ok_or(Error::Format("Missing role revision"))
    }

    /// Both delegation changes and membership changes invalidate a role fact.
    pub fn authority_positions(&self) -> Result<(u64, u64)> {
        self.db().query("SELECT coalesce((SELECT max(id) FROM policies),0),
          coalesce((SELECT max(id) FROM grants),0)+coalesce((SELECT max(position) FROM authority_log),0)",[],|r|Ok((r.get(0)?,r.get(1)?)))?.pop().ok_or(Error::Format("Missing authority positions"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binding::{ParkedRead, Store, is_unused};
    use crate::park::lock::sidecar;
    use std::fs;

    #[test]
    fn retention_keeps_unacknowledged_ordinals_and_invalidates_old_exports() {
        let mut store = Store::open_in_memory().unwrap();
        let key = ExportKey {
            instance: [1; 32],
            export: 1,
            params_digest: [0; 32],
        };
        let label = crate::two_commit::encode_label(
            &commonfabric_core_kernel::FactoredLabel::try_from(
                commonfabric_core_kernel::Label::default(),
            )
            .unwrap(),
        )
        .unwrap();
        store
            .write(|w| {
                for n in 1u64..=64 {
                    w.write_op(|db| {
                        db.execute(
                            "INSERT OR REPLACE INTO meta VALUES('batch',?)",
                            [n.to_le_bytes()],
                        )
                        .map(|_| ())
                    })?;
                    w.advance_derived_export(key, Some(&[([n as u8; 32], true)]))?;
                    for ordinal in 0..2 {
                        w.retain_occurrence(
                            [2; 32],
                            &Occurrence {
                                key: RetryKey {
                                    source_space: [1; 32],
                                    origin_gen: 0,
                                    source_pos: n,
                                    ordinal,
                                },
                                batch: n,
                                before_label: None,
                                after_label: Some(label.clone()),
                            },
                        )?;
                    }
                }
                w.write_op(|db| {
                    db.execute(
                        "INSERT OR REPLACE INTO meta VALUES('history_floor',?)",
                        [64u64.to_le_bytes()],
                    )
                    .map(|_| ())
                })?;
                assert_eq!(w.trim_export_changes()?, 63);
                assert_eq!(
                    w.trim_occurrences(
                        [2; 32],
                        RetryKey {
                            source_space: [1; 32],
                            origin_gen: 0,
                            source_pos: 63,
                            ordinal: 0
                        }
                    )?,
                    125
                );
                Ok(())
            })
            .unwrap();
        store
            .read(|s| {
                assert!(s.derived_changes(key, 62)?.is_none());
                assert_eq!(s.derived_changes(key, 63)?.unwrap().len(), 1);
                let left = s.occurrences([1; 32], [2; 32], 0, None, 64)?;
                assert_eq!(left.len(), 3);
                assert_eq!(left[0].key.ordinal, 1);
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn parked_snapshot_survives_writer_open_and_commit() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("space");
        let key = ExportKey {
            instance: [1; 32],
            export: 1,
            params_digest: [0; 32],
        };
        Store::open(&path).unwrap().park().unwrap();
        let reader = ParkedRead::open(&path).unwrap();
        let mut writer = Store::open(&path).unwrap();
        writer.write(|w| w.advance_export(key)).unwrap();
        assert_eq!(reader.snapshot().export_rev(key).unwrap(), 0);
        assert_eq!(
            ParkedRead::open(&path)
                .unwrap()
                .snapshot()
                .export_rev(key)
                .unwrap(),
            1
        );
        let work = reader.take_work();
        assert_eq!((work.syncs, work.bytes_written), (0, 0));
    }

    #[test]
    fn missing_restore_ancestry_is_a_gap() {
        let mut store = Store::open_in_memory().unwrap();
        store
            .write(|w| {
                w.fork_generation(1)?;
                w.fork_generation(2)?;
                w.write_op(|db| {
                    db.execute(
                        "UPDATE meta SET v=? WHERE k='generation_lineage'",
                        [encode(&[(0u64, 0u64), (2, 0)])?],
                    )
                    .map(|_| ())
                })
            })
            .unwrap();
        assert!(matches!(
            store.read(|s| s.generation_lineage()),
            Err(Error::Format("restore-gap"))
        ));
        store
            .write(|w| w.write_op(|db| db.batch("DELETE FROM meta WHERE k='generation_lineage'")))
            .unwrap();
        assert!(matches!(
            store.read(|s| s.generation_lineage()),
            Err(Error::Format("restore-gap"))
        ));
    }

    #[test]
    fn t_store_31_shared_probes_preserve_epochs_and_rollback_is_atomic() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("source");
        let key = ExportKey {
            instance: [1; 32],
            export: 2,
            params_digest: [3; 32],
        };
        let mark = Watermark {
            source_space: [4; 32],
            source_gen: 5,
            source_space_pos: 6,
            source_batch: 7,
            export_rev: 8,
            next_clock_ms: Some(9),
            authority_deps: vec![([10; 32], 11, 12, 13)],
        };
        let mut store = Store::open(&path).unwrap();
        store
            .write(|w| {
                assert_eq!(w.advance_export(key)?, 1);
                w.absorb(key, &mark)
            })
            .unwrap();
        assert!(
            store
                .write::<()>(|w| {
                    assert_eq!(w.advance_export(key)?, 2);
                    w.absorb(
                        key,
                        &Watermark {
                            export_rev: 99,
                            ..mark.clone()
                        },
                    )?;
                    Err(Error::Format("Abort batch"))
                })
                .is_err()
        );
        store.park().unwrap();
        let wal = sidecar(&path, "-wal");
        assert!(!wal.exists());
        let probe = ParkedRead::open(&path).unwrap();
        let other = ParkedRead::open(&path).unwrap();
        assert_eq!(
            probe.snapshot().watermark(mark.source_space, key).unwrap(),
            Some(mark)
        );
        assert_eq!(other.snapshot().export_rev(key).unwrap(), 1);
        assert_eq!(
            other
                .snapshot()
                .export_rev(ExportKey { export: 3, ..key })
                .unwrap(),
            0
        );
        let before = meta(probe.snapshot().db(), "writer_epoch").unwrap();

        // SQLite may create an empty WAL to coordinate concurrent readers.
        assert!(!wal.exists() || fs::metadata(&wal).unwrap().len() == 0);
        let w = probe.take_work();
        assert_eq!((w.syncs, w.transactions, w.bytes_written), (0, 0, 0));
        let (store, state) = probe.promote(Default::default()).unwrap();
        assert!(state.holds(&store).unwrap());
        assert_eq!(meta(other.snapshot().db(), "writer_epoch").unwrap(), before);
        let work = other.take_work();
        assert_eq!(
            (work.bytes_written, work.syncs, work.transactions),
            (0, 0, 0)
        );
        assert_eq!(
            store.read(|s| meta(s.db(), "writer_epoch")).unwrap(),
            before + 1
        );
    }

    #[test]
    fn a_parked_read_accepts_an_empty_wal_without_an_index() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("space");
        let key = ExportKey {
            instance: [1; 32],
            export: 1,
            params_digest: [0; 32],
        };
        let mut store = Store::open(&path).unwrap();
        store.write(|w| w.advance_export(key)).unwrap();
        store.park().unwrap();
        let index = sidecar(&path, "-shm");
        if index.exists() {
            fs::remove_file(index).unwrap();
        }
        fs::write(sidecar(&path, "-wal"), []).unwrap();
        let reader = ParkedRead::open(&path).unwrap();
        assert_eq!(reader.snapshot().export_rev(key).unwrap(), 1);
    }

    /// A server reads the head of a parked store before it opens the store to
    /// write for the first time.
    #[test]
    fn a_parked_read_accepts_a_store_without_the_index_of_waiting_events() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("space");
        let mut store = Store::open(&path).unwrap();
        store
            .write(|w| w.write_op(|db| db.batch("DROP INDEX waiting_batch")))
            .unwrap();
        store.park().unwrap();
        let reader = ParkedRead::open(&path).unwrap();
        let (store, _) = reader.promote(Default::default()).unwrap();
        let index = "SELECT name FROM sqlite_schema WHERE name='waiting_batch'";
        let found = store
            .read(|s| s.db().query(index, [], |r| r.get::<_, String>(0)))
            .unwrap();
        assert_eq!(found, ["waiting_batch"]);
    }

    #[test]
    fn a_store_is_unused_until_a_batch_moves_its_positions() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("space");
        fs::write(&path, b"").unwrap();
        assert!(is_unused(&path).unwrap());
        assert_eq!(fs::read(&path).unwrap(), b"");
        let mut store = Store::open(&path).unwrap();
        assert!(is_unused(&path).unwrap());
        for key in ["generation", "batch", "space_position"] {
            let mut set = |value: u64| {
                let sql = "INSERT OR REPLACE INTO meta (k, v) VALUES (?, ?)";
                let value = rusqlite::params![key, value.to_le_bytes()];
                let set = store.write(|w| w.write_op(|db| db.execute(sql, value)));
                set.unwrap();
            };
            set(1);
            // The change is only in the WAL, and stays there.
            let files = [path.clone(), sidecar(&path, "-wal")];
            let before = files.each_ref().map(|file| fs::read(file).unwrap());
            assert!(!is_unused(&path).unwrap(), "{key}");
            assert_eq!(files.each_ref().map(|file| fs::read(file).unwrap()), before);
            set(0);
        }
        let sql = "INSERT INTO partitions (part, principal, position) VALUES (1, zeroblob(32), 0)";
        store.write(|w| w.write_op(|db| db.batch(sql))).unwrap();
        assert!(!is_unused(&path).unwrap());

        // SQLite alone would read the commits before the one that is cut.
        let copy = root.path().join("copy");
        for file in ["", "-wal", "-synced"] {
            // Not every platform has a record of what was synced.
            if sidecar(&path, file).exists() {
                fs::copy(sidecar(&path, file), sidecar(&copy, file)).unwrap();
            }
        }
        assert!(!is_unused(&copy).unwrap());
        let wal = fs::read(sidecar(&copy, "-wal")).unwrap();
        fs::write(sidecar(&copy, "-wal"), &wal[..wal.len() - 1]).unwrap();
        assert!(matches!(
            is_unused(&copy),
            Err(crate::binding::Error::WalCorrupt { .. })
        ));
        drop(store);
        let other = root.path().join("other");
        fs::write(&other, b"This is not a database").unwrap();
        assert!(is_unused(&other).is_err());
    }

    #[test]
    fn t_store_31_read_only_inspection_leaves_torn_wal_tail_for_writer() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("space");
        Store::open(&path).unwrap().park().unwrap();
        let wal = sidecar(&path, "-wal");
        fs::write(&wal, [1, 2, 3]).unwrap();
        assert!(ParkedRead::open(&path).is_err());
        assert_eq!(fs::read(&wal).unwrap(), [1, 2, 3]);
    }
}
