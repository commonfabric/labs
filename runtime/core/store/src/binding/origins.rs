//! Durable rule provenance and the handoff to the directory's rule queue.

use super::{Result, Store};
use crate::events::{EventTarget, PrincipalId};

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
                'request_causes','request_sessions','forget_request_sessions'))=18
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

    /// Who waits for the answer to a request, in the order in which they came to
    /// it, each with their session as the caller has stored it. `request` is the
    /// identifier of the stored response, or the random seed of the event that
    /// made the request. A release without `request_sessions` stores the person
    /// alone. Such a person has no session here and comes first.
    pub fn request_causes(
        &self,
        request: &[u8; 32],
    ) -> Result<Vec<(PrincipalId, Option<Vec<u8>>)>> {
        self.db.query(
            "SELECT person, session FROM request_causes c
             LEFT JOIN request_sessions s USING(request, person)
             WHERE request=? ORDER BY s.rowid, c.rowid",
            [request],
            |r| Ok((PrincipalId(r.get(0)?), r.get(1)?)),
        )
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
      CREATE TABLE IF NOT EXISTS request_sessions(
        request BLOB, person BLOB, session BLOB, PRIMARY KEY(request, person, session));
      CREATE TRIGGER IF NOT EXISTS forget_request_sessions AFTER DELETE ON request_causes
      BEGIN DELETE FROM request_sessions WHERE request=OLD.request AND person=OLD.person; END;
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
        let request = [7u8; 32];
        // The first two wait in a release that does not store a session.
        let came = [
            (3, None),
            (1, None),
            (4, Some(5)),
            (2, Some(6)),
            (4, Some(1)),
        ]
        .map(|(person, session)| (PrincipalId([person; 32]), session.map(|n| vec![n; 32])));
        store
            .transact(|db, _| {
                for (person, session) in &came {
                    let row = params![request, person.0];
                    db.execute("INSERT OR IGNORE INTO request_causes VALUES(?,?)", row)?;
                    if let Some(session) = session {
                        let row = params![request, person.0, session];
                        db.execute("INSERT INTO request_sessions VALUES(?,?,?)", row)?;
                    }
                }
                Ok(())
            })
            .unwrap();
        assert_eq!(store.request_causes(&request).unwrap(), came);
        assert!(store.request_causes(&[8; 32]).unwrap().is_empty());
    }

    #[test]
    fn a_batch_holds_an_event_until_it_is_sent() {
        let root = tempfile::tempdir().unwrap();
        let mut store = Store::open(root.path().join("space")).unwrap();
        store.install_origins().unwrap();
        // The target of such an event ends with its retry key.
        let (target, retry_key) = ([5u8; 68], [5u8; 32]);
        store
            .transact(|db, _| db.execute("INSERT INTO issue_sources VALUES(?,41)", [target]))
            .unwrap();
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
    }
}
