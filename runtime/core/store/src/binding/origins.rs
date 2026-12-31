//! Durable rule provenance and the handoff to the directory's rule queue.

use super::{Result, Store};
use crate::events::{EventTarget, PrincipalId};

/// How many batches of a chain the search for its presses reads.
const CHAIN_BATCHES: u32 = 1_000;

impl super::Writer<'_> {
    /// Stores the limits of an internal scan in the transaction that queues it.
    /// The completion trigger removes them with the pending event.
    pub fn keep_scan(&self, ingress: u64, scan: &[u8]) -> Result<()> {
        self.write_op(|db| {
            db.execute(
                "INSERT OR REPLACE INTO deferred_issue_scans VALUES(?,?)",
                rusqlite::params![ingress, scan],
            )?;
            Ok(())
        })
    }
}

impl Store {
    /// A rule firing changes the pending event's batch when it settles. Preserve
    /// its source before that update, then bind the retries to the outbox request
    /// in the same transaction as the effect. Ordinary batches never open the log.
    pub fn install_origins(&mut self) -> Result<()> {
        // The outbox may be installed after the space itself. In that case its
        // trigger must be installed before the dispatcher can accept effects.
        let installed = self.db.query(
            "SELECT
            (SELECT count(*) FROM sqlite_schema WHERE name IN (
                'engine_intent','rule_sources','rule_origins',
                'retain_rule_origins','outbox_origins','remember_rule_source',
                'deferred_issue_scans','finish_deferred_scan','issue_writers',
                'queued_issues','issue_cause','consume_queued_issue',
                'issue_sources','issue_source','consume_issue_source',
                'request_causes','scan_limits','finish_limited_scan',
                'cause_limits','cause_person'))=20
        AND NOT EXISTS(SELECT 1 FROM sqlite_schema WHERE name IN
            ('remember_issue_scan','remember_deferred_issue_source','remember_issue_source',
             'issue_scans','consume_issue_writer'))
        AND (NOT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='outbox')
          OR EXISTS(SELECT 1 FROM sqlite_schema WHERE name='remember_effect_origins'))",
            [],
            |r| r.get::<_, bool>(0),
        )?;
        if installed == [true] {
            return Ok(());
        }
        // Only the obsolete scan cache can be discarded before the schema
        // transition. A restart sees the same table with fewer rows. The
        // primary key can scatter deletes across many secure-delete pages.
        if self.db.query(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='issue_scans')",
            [],
            |r| r.get::<_, bool>(0),
        )? == [true]
        {
            let mut limit = 256;
            loop {
                match self.transact(|db, _| {
                    db.execute(
                        "DELETE FROM issue_scans WHERE rowid IN
                     (SELECT rowid FROM issue_scans ORDER BY rowid LIMIT ?)",
                        [limit],
                    )
                }) {
                    Err(super::Error::WalBudgetExceeded) if limit > 1 => limit /= 4,
                    Ok(n) if n == limit => continue,
                    result => {
                        result?;
                        break;
                    }
                }
            }
        }
        self.transact(|db, _| {
            db.batch(ORIGINS)?;
            if !db
                .query(
                    "SELECT 1 FROM sqlite_schema WHERE type='table' AND name='outbox'",
                    [],
                    |_| Ok(()),
                )?
                .is_empty()
            {
                db.batch(EFFECT_ORIGINS)?;
            }
            Ok(())
        })
    }

    /// Reads a staged cross-space publication at the writer's current cut.
    pub fn engine_intent(&self) -> Result<Option<EngineIntent>> {
        Ok(self
            .db
            .query(
                "SELECT generation,position,writer,targets FROM engine_intent WHERE slot=1",
                [],
                |r| {
                    Ok(EngineIntent {
                        generation: r.get(0)?,
                        position: r.get(1)?,
                        writer: r.get(2)?,
                        targets: r.get(3)?,
                    })
                },
            )?
            .pop())
    }

    /// Reads the first scan retained for a deferred rule firing.
    pub fn deferred_scan(&self, ingress: u64) -> Result<Option<Vec<u8>>> {
        Ok(self
            .db
            .query(
                "SELECT scan FROM deferred_issue_scans WHERE ingress=?",
                [ingress],
                |r| r.get(0),
            )?
            .pop())
    }

    /// The limits, and their name, of the event which asked for this scan.
    pub fn scan_limits(&self, ingress: u64) -> Result<Option<([u8; 32], Vec<u8>)>> {
        let limits = "SELECT name,limits FROM scan_limits WHERE ingress=?";
        let row = |r: &rusqlite::Row<'_>| Ok((r.get(0)?, r.get(1)?));
        Ok(self.db.query(limits, [ingress], row)?.pop())
    }

    /// The limits that [`Self::request_causes`] calls `name`.
    pub fn cause_limits(&self, name: &[u8; 32]) -> Result<Option<Vec<u8>>> {
        let limits = "SELECT limits FROM cause_limits WHERE name=?";
        Ok(self.db.query(limits, [name], |r| r.get(0))?.pop())
    }

    /// The requests that [`Self::request_causes`] knows.
    pub fn awaited_requests(&self) -> Result<std::collections::BTreeSet<[u8; 32]>> {
        let requests = "SELECT DISTINCT request FROM request_causes";
        let requests = self.db.query(requests, [], |r| r.get(0))?;
        Ok(requests.into_iter().collect())
    }

    /// The people whose chains wait for the answer to a request, in the order in
    /// which they came to it. A person whose session had limits is named by these
    /// limits. `request` is the identifier of the stored response,
    /// or the random seed of the event of a call that made the request.
    pub fn request_causes(&self, request: &[u8; 32]) -> Result<Vec<PrincipalId>> {
        self.db.query(
            "SELECT person FROM request_causes WHERE request=? ORDER BY rowid",
            [request],
            |r| r.get(0).map(PrincipalId),
        )
    }

    /// The presses that began the chain of `batch`, whose change the rules of
    /// this space follow. The answer to a request begins a chain of its own, so
    /// the search does not go past it. The retention removes the event of a
    /// press no later than that of the answers which followed it.
    pub fn chain_presses(&self, batch: u64) -> Result<Vec<u64>> {
        // The first press and the first request create their tables.
        // Look up each name instead of reading the schema on every rule scan.
        let has = |name: &str| -> Result<bool> {
            let table = "SELECT 1 FROM temp.pragma_table_list(?1)
                         WHERE schema='main' AND type='table' AND name=?1";
            Ok(!self.db.query(table, [name], |_| Ok(()))?.is_empty())
        };
        if !has("reviewed_origins")? {
            return Ok(vec![]);
        }
        let answered = if has("outbox_responses")? {
            "EXISTS(SELECT 1 FROM events e JOIN outbox_responses r USING(ingress)
               WHERE e.batch=c.batch AND e.outcome IS NOT NULL)"
        } else {
            "0"
        };
        // A reviewed event commits alone or with its paired edit. Limit the
        // join before sorting so the store never collects more than two
        // reviewed ingress numbers per batch of the search budget.
        let mut presses: Vec<u64> = self.db.query(
            &format!(
                "WITH RECURSIVE chain(batch) AS (
                   VALUES(?) UNION
                   SELECT s.source FROM chain c JOIN rule_sources s USING(batch)
                   WHERE NOT {answered} LIMIT {CHAIN_BATCHES})
                 SELECT ingress FROM chain JOIN events e USING(batch)
                 JOIN reviewed_origins USING(ingress)
                 WHERE e.outcome IS NOT NULL LIMIT {CHAIN_BATCHES} * 2"
            ),
            [batch as i64],
            |r| r.get(0),
        )?;
        presses.sort_unstable();
        Ok(presses)
    }

    /// Whether an event that `batch` caused has not been sent.
    pub fn holds_issues(&self, batch: u64) -> Result<bool> {
        let held: Vec<bool> = self.db.query(
            "SELECT EXISTS(SELECT 1 FROM issue_sources WHERE source=?)",
            [batch as i64],
            |r| r.get(0),
        )?;
        Ok(held == [true])
    }

    /// Returns markers in deterministic order for the cause being settled.
    pub fn queued_issues(&self, cause: i64) -> Result<Vec<EventTarget>> {
        self.db.query(
            "SELECT instance,handler,marker FROM queued_issues WHERE cause=? ORDER BY target",
            [cause],
            |row| {
                Ok(EventTarget {
                    instance: row.get(0)?,
                    handler: row.get(1)?,
                    owning_row: row.get(2)?,
                })
            },
        )
    }
}

/// The pre-commit position and opaque directory routing data.
pub struct EngineIntent {
    pub generation: u64,
    pub position: u64,
    pub writer: Vec<u8>,
    pub targets: Vec<u8>,
}

#[test]
fn write_io_budget_waking_an_installed_space_needs_no_origin_transaction() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("space.sqlite");
    let mut store = Store::open(&file)?;
    store.install_origins()?;
    store.prepare_instances()?;
    store.park()?;
    let mut store = Store::open(file)?;
    store.take_work();
    let before = super::thread_io();
    store.install_origins()?;
    store.prepare_instances()?;
    let after = super::thread_io();
    let work = store.take_work();
    assert_eq!(
        (work.transactions, work.bytes_written, work.syncs),
        (0, 0, 0)
    );
    assert_eq!((after.opens, after.syncs), (before.opens, before.syncs));
    Ok(())
}

#[test]
fn write_io_budget_first_epoch_binds_effects_before_the_next_wake() -> Result<()> {
    let mut store = Store::open_in_memory()?;
    store.install_origins()?;
    crate::sequencer::Sequencer::open(&mut store, Default::default())?;
    store.take_work();
    store.install_origins()?;
    assert_eq!(store.take_work().transactions, 0);
    assert_eq!(store.db.query(
        "SELECT name FROM sqlite_schema WHERE type='trigger' AND tbl_name='outbox' AND name='remember_effect_origins'",
        [], |r| r.get::<_, String>(0)
    )?, ["remember_effect_origins"]);
    Ok(())
}

#[test]
fn interrupted_secure_scan_cleanup_resumes_before_schema_transition() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("space.sqlite");
    let mut store = Store::open(&file)?;
    store.db.batch(
        "CREATE TABLE issue_scans(principal BLOB, instance BLOB, source INTEGER,
           PRIMARY KEY(principal, instance, source));
         WITH RECURSIVE ids(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM ids WHERE i<30000)
         INSERT INTO issue_scans SELECT zeroblob(32),zeroblob(32),i FROM ids;
         CREATE TRIGGER interrupt_cleanup BEFORE DELETE ON issue_scans WHEN OLD.source=1000
         BEGIN SELECT RAISE(ABORT, 'interrupt'); END;",
    )?;
    assert!(store.install_origins().is_err());
    let left = store
        .db
        .query("SELECT count(*) FROM issue_scans", [], |r| {
            r.get::<_, usize>(0)
        })?[0];
    assert!((29001..30000).contains(&left));
    store.db.batch("DROP TRIGGER interrupt_cleanup")?;
    store.park()?;
    let mut store = Store::open(file)?;
    assert_eq!(super::WAL_BATCH_FRAMES, 512);
    assert_eq!(
        store
            .db
            .query("PRAGMA secure_delete", [], |r| r.get::<_, i32>(0))?,
        [1]
    );
    store.install_origins()?;
    assert_eq!(store.wal_budget_rollbacks(), 0);
    assert_eq!(
        store.db.query(
            "SELECT count(*) FROM sqlite_schema WHERE name='issue_scans'",
            [],
            |r| r.get::<_, i32>(0)
        )?,
        [0]
    );
    store.take_work();
    store.install_origins()?;
    assert_eq!(store.take_work().transactions, 0);
    Ok(())
}

const ORIGINS: &str = "
      CREATE TABLE IF NOT EXISTS engine_intent(
        slot INTEGER PRIMARY KEY CHECK(slot=1),generation INTEGER,position INTEGER,
        writer BLOB NOT NULL, targets BLOB NOT NULL);
      CREATE TABLE IF NOT EXISTS rule_sources(batch INTEGER,source INTEGER,PRIMARY KEY(batch,source));
      CREATE TABLE IF NOT EXISTS rule_origins(
        source INTEGER,ingress INTEGER,principal BLOB,target BLOB,retry_key BLOB,
        batch INTEGER,outcome BLOB,PRIMARY KEY(source,ingress));
      CREATE TRIGGER IF NOT EXISTS retain_rule_origins AFTER INSERT ON events
      WHEN NEW.retry_key IS NULL AND NEW.outcome IS NULL
      BEGIN
        INSERT OR IGNORE INTO rule_origins
        SELECT NEW.batch,ingress,principal,target,retry_key,batch,outcome
        FROM events WHERE batch=NEW.batch AND retry_key IS NOT NULL AND outcome IS NOT NULL;
        INSERT OR IGNORE INTO rule_origins
        SELECT NEW.batch,ingress,principal,target,retry_key,o.batch,outcome
        FROM rule_sources s JOIN rule_origins o USING(source) WHERE s.batch=NEW.batch;
      END;
      CREATE TABLE IF NOT EXISTS outbox_origins(request BLOB,ingress INTEGER,principal BLOB,target BLOB,retry_key BLOB,batch INTEGER,outcome BLOB,PRIMARY KEY(request,ingress));
      CREATE TRIGGER IF NOT EXISTS remember_rule_source BEFORE UPDATE OF outcome ON events
      WHEN OLD.retry_key IS NULL AND OLD.outcome IS NULL AND NEW.batch>OLD.batch
      BEGIN
        INSERT OR IGNORE INTO rule_sources VALUES(NEW.batch,OLD.batch);
      END;
      DROP TRIGGER IF EXISTS remember_issue_scan;
      DROP TRIGGER IF EXISTS remember_deferred_issue_source;
      DROP TRIGGER IF EXISTS remember_issue_source;
      DROP TABLE IF EXISTS issue_scans;
      CREATE TABLE IF NOT EXISTS deferred_issue_scans(ingress INTEGER PRIMARY KEY, scan BLOB NOT NULL);
      CREATE TRIGGER IF NOT EXISTS finish_deferred_scan AFTER UPDATE OF outcome ON events
      WHEN OLD.outcome IS NULL AND NEW.outcome IS NOT NULL AND OLD.retry_key IS NULL
      BEGIN DELETE FROM deferred_issue_scans WHERE ingress=NEW.ingress; END;
      CREATE TABLE IF NOT EXISTS issue_writers(target BLOB PRIMARY KEY,writer BLOB NOT NULL);
      DROP TRIGGER IF EXISTS consume_issue_writer;
      CREATE TABLE IF NOT EXISTS queued_issues(
        target BLOB PRIMARY KEY, cause INTEGER NOT NULL, instance BLOB, handler INTEGER, marker BLOB);
      CREATE INDEX IF NOT EXISTS issue_cause ON queued_issues(cause);
      CREATE TRIGGER IF NOT EXISTS consume_queued_issue AFTER INSERT ON events
      WHEN length(NEW.target)=68 AND substr(NEW.target,37)=NEW.retry_key
      BEGIN DELETE FROM queued_issues WHERE target=NEW.target; END;
      CREATE TABLE IF NOT EXISTS issue_sources(target BLOB PRIMARY KEY,source INTEGER NOT NULL);
      CREATE INDEX IF NOT EXISTS issue_source ON issue_sources(source);
      CREATE TABLE IF NOT EXISTS request_causes(request BLOB, person BLOB, PRIMARY KEY(request, person));
      CREATE INDEX IF NOT EXISTS cause_person ON request_causes(person);
      CREATE TABLE IF NOT EXISTS scan_limits(
        ingress INTEGER PRIMARY KEY, name BLOB NOT NULL, limits BLOB NOT NULL);
      CREATE TABLE IF NOT EXISTS cause_limits(name BLOB PRIMARY KEY, limits BLOB NOT NULL) WITHOUT ROWID;
      CREATE TRIGGER IF NOT EXISTS finish_limited_scan AFTER UPDATE OF outcome ON events
      WHEN OLD.outcome IS NULL AND NEW.outcome IS NOT NULL AND OLD.retry_key IS NULL
      BEGIN DELETE FROM scan_limits WHERE ingress=NEW.ingress; END;
      CREATE TRIGGER IF NOT EXISTS consume_issue_source AFTER INSERT ON events
      WHEN length(NEW.target)=68 AND substr(NEW.target,37)=NEW.retry_key
      BEGIN
        INSERT OR IGNORE INTO rule_sources SELECT NEW.batch,source FROM issue_sources
        WHERE target=NEW.target;
        DELETE FROM issue_sources WHERE target=NEW.target;
      END;";

pub(crate) const EFFECT_ORIGINS: &str = "
      CREATE TRIGGER IF NOT EXISTS remember_effect_origins AFTER INSERT ON outbox
      BEGIN
        INSERT OR IGNORE INTO outbox_origins
        SELECT NEW.idempotency_key,ingress,principal,target,retry_key,batch,outcome
        FROM events WHERE batch=NEW.batch AND retry_key IS NOT NULL AND outcome IS NOT NULL;
        INSERT OR IGNORE INTO outbox_origins
        SELECT NEW.idempotency_key,ingress,principal,target,retry_key,o.batch,outcome
        FROM rule_sources s JOIN rule_origins o USING(source) WHERE s.batch=NEW.batch;
      END;";

#[cfg(test)]
mod tests {
    use rusqlite::params;

    use super::*;

    #[test]
    fn people_wait_in_the_order_in_which_they_came() {
        let root = tempfile::tempdir().unwrap();
        let mut store = Store::open(root.path().join("space")).unwrap();
        store.install_origins().unwrap();
        let people = [3, 1, 2].map(|n| PrincipalId([n; 32]));
        store
            .transact(|db, _| {
                for person in people {
                    let row = params![[7u8; 32], person.0];
                    db.execute("INSERT INTO request_causes VALUES(?,?)", row)?;
                }
                Ok(())
            })
            .unwrap();
        assert_eq!(store.request_causes(&[7; 32]).unwrap(), people);
        assert_eq!(store.request_causes(&[8; 32]).unwrap(), []);
    }

    #[test]
    fn a_scan_before_the_first_press_skips_the_schema_and_ignores_a_view() -> Result<()> {
        let mut store = Store::open_in_memory()?;
        store.install_origins()?;
        store.take_work();
        assert!(store.chain_presses(10)?.is_empty());
        let work = store.take_work();
        assert!(work.read_steps <= 64, "{work:?}");

        store.write(|writer| {
            writer
                .db()
                .batch("CREATE VIEW reviewed_origins AS SELECT 1")?;
            Ok(())
        })?;
        assert!(store.chain_presses(10)?.is_empty());
        Ok(())
    }

    #[test]
    fn a_scan_keeps_its_limits_until_its_outcome_is_recorded() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("space");
        let mut store = Store::open(&file).unwrap();
        store.install_origins().unwrap();
        store
            .transact(|db, _| {
                for ingress in [1u8, 2] {
                    let row = params![ingress, [1u8; 32], [ingress; 68]];
                    db.execute("INSERT INTO events VALUES(?,?,?,NULL,10,NULL)", row)?;
                }
                Ok(())
            })
            .unwrap();
        let name = [7; 32];
        let limits = vec![1, 2, 3];
        store
            .write(|writer| {
                writer.record_scan_limits(1, &name, &limits)?;
                writer.record_scan_limits(2, &name, &limits)
            })
            .unwrap();
        store.park().unwrap();
        let mut store = Store::open(file).unwrap();
        assert_eq!(store.scan_limits(1).unwrap(), Some((name, limits.clone())));
        store
            .transact(|db, _| db.execute("UPDATE events SET outcome=x'00' WHERE ingress=1", []))
            .unwrap();
        assert_eq!(store.scan_limits(1).unwrap(), None);
        assert_eq!(store.scan_limits(2).unwrap(), Some((name, limits)));
    }

    #[test]
    fn a_request_with_two_waiters_counts_once_and_keeps_their_limits_distinct() {
        let mut store = Store::open_in_memory().unwrap();
        store.install_origins().unwrap();
        let request = [8u8; 32];
        assert!(store.awaited_requests().unwrap().is_empty());
        store
            .transact(|db, _| {
                for id in [1u8, 2] {
                    let name = [id; 32];
                    db.execute("INSERT INTO cause_limits VALUES(?,?)", params![name, [id]])?;
                    db.execute(
                        "INSERT INTO request_causes VALUES(?,?)",
                        params![request, name],
                    )?;
                }
                Ok(())
            })
            .unwrap();
        assert_eq!(store.awaited_requests().unwrap(), [request].into());
        let names = store.request_causes(&request).unwrap();
        assert_eq!(names.len(), 2);
        for (name, id) in names.iter().zip([1, 2]) {
            assert_eq!(store.cause_limits(&name.0).unwrap(), Some(vec![id]));
        }
        assert_eq!(store.cause_limits(&[3; 32]).unwrap(), None);
    }

    /// Batch 10 has a press and another event. Its rules commit batch 11, whose
    /// rules follow the same press. Batch 12 comes from a later event.
    #[test]
    fn a_chain_keeps_its_press_after_a_restart() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("space");
        let mut store = Store::open(&file).unwrap();
        store.install_origins().unwrap();
        assert_eq!(store.chain_presses(10).unwrap(), [0u64; 0]);
        let sent = |db: &crate::binding::Database, ingress: u8, batch: u64| {
            let row = params![ingress, [1u8; 32], [ingress; 68], [ingress; 32], batch];
            db.execute("INSERT INTO events VALUES(?,?,?,?,?,x'00')", row)
        };
        let scan = |db: &crate::binding::Database, ingress: u8, batch: u64| {
            let row = params![ingress, [1u8; 32], [ingress; 68], batch];
            db.execute("INSERT INTO events VALUES(?,?,?,NULL,?,NULL)", row)
        };
        store
            .transact(|db, _| {
                sent(db, 1, 10)?;
                sent(db, 2, 10)?;
                scan(db, 3, 10)?;
                db.execute("INSERT INTO deferred_issue_scans VALUES(3,x'07')", [])
            })
            .unwrap();
        store.write(|w| w.record_reviewed_origin(1)).unwrap();
        assert_eq!(store.deferred_scan(3).unwrap(), Some(vec![7]));
        store
            .transact(|db, _| {
                db.execute(
                    "UPDATE events SET batch=11,outcome=x'00' WHERE ingress=3",
                    [],
                )?;
                scan(db, 4, 11)?;
                sent(db, 5, 12)?;
                scan(db, 6, 12)
            })
            .unwrap();
        store.park().unwrap();
        let store = Store::open(file).unwrap();
        assert_eq!(store.deferred_scan(3).unwrap(), None);
        let presses = [10, 11, 12].map(|batch| store.chain_presses(batch).unwrap());
        assert_eq!(presses, [vec![1], vec![1], vec![]]);
    }

    /// Both events of a paired press survive the search. Encountering the
    /// later batch first does not change ingress order.
    #[test]
    fn a_chain_keeps_both_halves_of_a_paired_press() {
        let mut store = Store::open_in_memory().unwrap();
        store.install_origins().unwrap();
        store
            .transact(|db, _| {
                for (ingress, batch) in [(1u8, 10), (2, 10), (3, 11)] {
                    let row = params![ingress, [1u8; 32], [ingress; 68], [ingress; 32], batch];
                    db.execute("INSERT INTO events VALUES(?,?,?,?,?,x'00')", row)?;
                }
                db.batch("INSERT INTO rule_sources(batch,source) VALUES(11,10)")
            })
            .unwrap();
        store
            .write(|w| {
                for ingress in 1..=3 {
                    w.record_reviewed_origin(ingress)?;
                }
                Ok(())
            })
            .unwrap();
        assert_eq!(store.chain_presses(11).unwrap(), [1, 2, 3]);
    }

    /// A full chain can have a paired edit and a press in every batch.
    /// Even a store with extra reviewed events stays within that budget.
    #[test]
    fn the_press_search_bounds_the_ingress_numbers_it_collects() {
        let mut store = Store::open_in_memory().unwrap();
        store.install_origins().unwrap();
        store.write(|w| w.record_reviewed_origin(1)).unwrap();
        store
            .transact(|db, _| {
                db.batch(
                    "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL
                    SELECT i+1 FROM n WHERE i<2000)
                 INSERT INTO events SELECT i,zeroblob(32),zeroblob(68),NULL,(i+1)/2,x'00' FROM n;
                 INSERT INTO reviewed_origins SELECT ingress FROM events WHERE ingress>1;
                 INSERT INTO rule_sources SELECT DISTINCT batch,batch-1 FROM events WHERE batch>1;",
                )
            })
            .unwrap();
        let presses = store.chain_presses(1000).unwrap();
        assert_eq!(presses, (1..=2000).collect::<Vec<_>>());
        store
            .transact(|db, _| {
                db.batch(
                    "INSERT INTO events VALUES(2001,zeroblob(32),zeroblob(68),NULL,1000,x'00');
                 INSERT INTO reviewed_origins VALUES(2001);",
                )
            })
            .unwrap();
        let presses = store.chain_presses(1000).unwrap();
        assert_eq!(presses.len(), 2000);
        assert!(presses.is_sorted());
    }

    /// The event of batch 20 is a press that makes a request. Batch 21 has the
    /// event of its answer, whose rules commit batch 22. Batch 23 is a scan of
    /// batch 20, as a control.
    #[test]
    fn the_answer_to_a_request_ends_the_chain_of_a_press() {
        use crate::{events::EventAdmission, outbox::Outbox};
        let mut store = Store::open_in_memory().unwrap();
        store.install_origins().unwrap();
        let admission = EventAdmission::open(store, Default::default(), 0, |_| Ok(())).unwrap();
        let mut store = Outbox::open(admission).unwrap().into_store();
        store
            .transact(|db, _| {
                let press = params![[1u8; 32], [1u8; 68], [1u8; 32]];
                db.execute("INSERT INTO events VALUES(1,?,?,?,20,x'00')", press)?;
                for ingress in [2, 3] {
                    let waiting = params![ingress, [1u8; 32], [2u8; 68]];
                    db.execute("INSERT INTO events VALUES(?,?,?,NULL,20,NULL)", waiting)?;
                }
                let answer = params![[7u8; 32]];
                db.execute("INSERT INTO outbox_responses VALUES(?,2,x'00',0)", answer)?;
                let settle = "UPDATE events SET batch=?,outcome=x'00' WHERE ingress=?";
                db.execute(settle, [21, 2])?;
                let scan = params![[1u8; 32], [3u8; 68]];
                db.execute("INSERT INTO events VALUES(4,?,?,NULL,21,NULL)", scan)?;
                db.execute(settle, [22, 4])?;
                db.execute(settle, [23, 3])
            })
            .unwrap();
        store.write(|w| w.record_reviewed_origin(1)).unwrap();
        let presses = [20, 21, 22, 23].map(|batch| store.chain_presses(batch).unwrap());
        assert_eq!(presses, [vec![1], vec![], vec![], vec![1]]);
    }

    /// Batch 1 has a press, and each later batch follows from the one before.
    #[test]
    fn a_press_ends_after_the_limit_of_a_chain() {
        let mut store = Store::open_in_memory().unwrap();
        store.install_origins().unwrap();
        store
            .transact(|db, _| {
                let press = params![[1u8; 32], [1u8; 68], [1u8; 32]];
                db.execute("INSERT INTO events VALUES(1,?,?,?,1,x'00')", press)?;
                db.batch(
                    "WITH RECURSIVE n(batch) AS (VALUES(2) UNION ALL
                       SELECT batch+1 FROM n WHERE batch<1001)
                     INSERT INTO rule_sources(batch,source) SELECT batch,batch-1 FROM n",
                )
            })
            .unwrap();
        store.write(|w| w.record_reviewed_origin(1)).unwrap();
        let presses = [1000, 1001].map(|batch| store.chain_presses(batch).unwrap());
        assert_eq!(presses, [vec![1], vec![]]);
    }

    #[test]
    fn a_batch_holds_an_event_until_it_is_sent() {
        let root = tempfile::tempdir().unwrap();
        let mut store = Store::open(root.path().join("space")).unwrap();
        store.install_origins().unwrap();
        // The target of such an event ends with its retry key.
        let retry_key = [5u8; 32];
        let issue = EventTarget {
            instance: [3; 32],
            handler: 4,
            owning_row: Some(retry_key),
        };
        let target = issue.encode();
        store
            .transact(|db, _| {
                db.execute("INSERT INTO issue_sources VALUES(?,41)", [&target])?;
                db.execute(
                    "INSERT INTO queued_issues VALUES(?,8,?,?,?)",
                    params![target, issue.instance, issue.handler, retry_key],
                )
            })
            .unwrap();
        assert_eq!(store.queued_issues(8).unwrap(), [issue]);
        assert!(store.queued_issues(9).unwrap().is_empty());
        assert!(store.holds_issues(41).unwrap());
        assert!(!store.holds_issues(42).unwrap());
        store
            .transact(|db, _| {
                db.execute(
                    "INSERT INTO events(ingress,principal,target,retry_key,batch,outcome)
                     VALUES(1,?,?,?,42,x'00')",
                    params![[1u8; 32], target, retry_key],
                )
            })
            .unwrap();
        assert!(!store.holds_issues(41).unwrap());
        assert!(store.queued_issues(8).unwrap().is_empty());
    }
}
