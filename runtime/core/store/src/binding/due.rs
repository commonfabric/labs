//! The events that wait for a time (VIEW-71).

use super::{Result, Store};
use crate::events::EventTarget;
use rusqlite::{Row, params};

/// An event that waits for a time.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DueEvent {
    /// Its owning row is the marker that the event has once it is sent.
    pub target: EventTarget,
    /// The row that the call belongs to, where it is inside a `map`.
    pub owner: Option<[u8; 32]>,
    pub rule: u32,
    /// In milliseconds since the start of 1970.
    pub at: i64,
    /// Identifies the event and its time. It differs once either has changed.
    pub digest: [u8; 32],
    /// The label class of the event, its key, and each time it has had.
    pub class: u32,
    /// The host's record of who last changed the event or its time (VIEW-96).
    pub writer: Vec<u8>,
    /// Whether the event is sent at its time. Otherwise it waits for a person
    /// to change it or its time.
    pub armed: bool,
}

impl DueEvent {
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            target: EventTarget {
                instance: row.get("instance")?,
                handler: row.get("handler")?,
                owning_row: row.get("marker")?,
            },
            owner: row.get("owner")?,
            rule: row.get("rule")?,
            at: row.get("at")?,
            digest: row.get("digest")?,
            class: row.get("class")?,
            writer: row.get("writer")?,
            armed: row.get("armed")?,
        })
    }
}

impl Store {
    /// Replaces the due times in `set` and removes those of `gone`, all in one
    /// transaction. Sending an event removes its due time as well.
    pub fn set_due_events(&mut self, set: &[DueEvent], gone: &[EventTarget]) -> Result<()> {
        if set.is_empty() && gone.is_empty() {
            return Ok(());
        }
        self.transact(|db, _| {
            for target in gone {
                db.execute("DELETE FROM due_events WHERE target=?", [target.encode()])?;
            }
            for due in set {
                db.execute(
                    "INSERT OR REPLACE INTO due_events VALUES(?,?,?,?,?,?,?,?,?,?,?)",
                    params![
                        due.target.encode(),
                        due.target.instance,
                        due.target.handler,
                        due.target.owning_row,
                        due.owner,
                        due.rule,
                        due.at,
                        due.digest,
                        due.class,
                        due.writer,
                        due.armed
                    ],
                )?;
            }
            Ok(())
        })
    }

    /// Returns the due times of one rule of an instance, in marker order.
    pub fn due_events(&self, instance: [u8; 32], rule: u32) -> Result<Vec<DueEvent>> {
        self.db.query(
            "SELECT * FROM due_events
             WHERE instance=? AND rule=? ORDER BY target",
            params![instance, rule],
            DueEvent::read,
        )
    }

    /// Returns the events whose time is `now` or earlier. The one that has
    /// waited longest is first.
    pub fn events_due_by(&self, now: i64) -> Result<Vec<DueEvent>> {
        self.db.query(
            "SELECT * FROM due_events
             WHERE armed AND at<=? ORDER BY at,target",
            params![now],
            DueEvent::read,
        )
    }

    /// Returns the earliest time after `now` at which an event is due.
    pub fn next_due_event(&self, now: i64) -> Result<Option<i64>> {
        Ok(self
            .db
            .query(
                "SELECT at FROM due_events WHERE armed AND at>? ORDER BY at LIMIT 1",
                [now],
                |r| r.get(0),
            )?
            .pop())
    }
}

/// The trigger removes a due time in the transaction that sends its event, so
/// a restart neither loses nor repeats it.
pub(super) const DUE_EVENTS: &str = "
      CREATE TABLE IF NOT EXISTS due_events(
        target BLOB PRIMARY KEY,instance BLOB NOT NULL,handler INTEGER NOT NULL,
        marker BLOB NOT NULL,owner BLOB,rule INTEGER NOT NULL,at INTEGER NOT NULL,digest BLOB NOT NULL,
        class INTEGER NOT NULL,writer BLOB NOT NULL,armed INTEGER NOT NULL);
      CREATE INDEX IF NOT EXISTS due_event_rules ON due_events(instance,rule);
      CREATE INDEX IF NOT EXISTS due_event_times ON due_events(at) WHERE armed;
      CREATE TRIGGER IF NOT EXISTS consume_due_event AFTER INSERT ON events
      WHEN length(NEW.target)=68 AND substr(NEW.target,37)=NEW.retry_key
      BEGIN DELETE FROM due_events WHERE target=NEW.target; END;";

#[cfg(test)]
mod tests {
    use super::*;

    fn due(marker: u8, at: i64) -> DueEvent {
        DueEvent {
            target: EventTarget {
                instance: [1; 32],
                handler: 2,
                owning_row: Some([marker; 32]),
            },
            owner: None,
            rule: 3,
            at,
            digest: [marker; 32],
            class: 0,
            writer: vec![marker],
            armed: true,
        }
    }

    #[test]
    fn a_later_time_replaces_the_one_before_it_and_a_restart_keeps_it() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("space.sqlite");
        let mut store = Store::open(&file)?;
        store.install_origins()?;
        assert_eq!(store.next_due_event(0)?, None);
        store.set_due_events(&[due(1, 50), due(2, 20)], &[])?;
        store.set_due_events(&[due(2, 70)], &[])?;
        store.park()?;

        let mut store = Store::open(file)?;
        store.install_origins()?;
        assert_eq!(store.due_events([1; 32], 3)?, [due(1, 50), due(2, 70)]);
        assert_eq!(store.due_events([1; 32], 4)?, []);
        assert_eq!(store.next_due_event(0)?, Some(50));
        assert_eq!(store.next_due_event(50)?, Some(70));
        assert_eq!(store.events_due_by(49)?, []);
        assert_eq!(store.events_due_by(70)?, [due(1, 50), due(2, 70)]);
        store.set_due_events(&[], &[due(1, 50).target])?;
        assert_eq!(store.next_due_event(0)?, Some(70));
        Ok(())
    }

    #[test]
    fn a_refused_event_is_not_due_until_it_changes() -> Result<()> {
        let mut store = Store::open_in_memory()?;
        store.install_origins()?;
        let refused = DueEvent {
            armed: false,
            ..due(1, 50)
        };
        store.set_due_events(std::slice::from_ref(&refused), &[])?;
        assert_eq!(store.next_due_event(0)?, None);
        assert_eq!(store.events_due_by(100)?, []);
        assert_eq!(store.due_events([1; 32], 3)?, [refused]);
        store.set_due_events(&[due(1, 60)], &[])?;
        assert_eq!(store.next_due_event(0)?, Some(60));
        Ok(())
    }

    #[test]
    fn sending_an_event_removes_its_time_in_the_same_transaction() -> Result<()> {
        let mut store = Store::open_in_memory()?;
        store.install_origins()?;
        store.set_due_events(&[due(1, 50), due(2, 50)], &[])?;
        let target = due(1, 50).target;
        let insert = "INSERT INTO events(ingress,principal,target,retry_key,batch,outcome)
            VALUES(1,?,?,?,1,NULL)";
        let sent = params![[9u8; 32], target.encode(), [1u8; 32]];
        let stopped: Result<()> = store.transact(|db, _| {
            db.execute(insert, sent)?;
            Err(super::super::Error::WalBudgetExceeded)
        });
        assert!(stopped.is_err());
        assert_eq!(store.due_events([1; 32], 3)?.len(), 2);
        store.transact(|db, _| db.execute(insert, sent))?;
        assert_eq!(store.due_events([1; 32], 3)?, [due(2, 50)]);
        Ok(())
    }
}
