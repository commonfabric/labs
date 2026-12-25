//! The events that wait for a time (VIEW-71), and the instances whose calls
//! were not evaluated since they were made or upgraded (VIEW-90).

use super::{Error, PlanHash, Result, Store, Writer, connection::Database, decode_retained_plan};
use crate::events::EventTarget;
use commonfabric_core_ir::plan::{ExecutablePlan, Operation, RulePrincipal, RuleTrigger};
use rusqlite::{Connection, OpenFlags, Row, params};
use std::path::Path;

/// An event that waits for a time.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DueEvent {
    /// Its owning row is the marker that the event has once it is sent.
    pub target: EventTarget,
    /// The row that the call belongs to, where it is inside a `map`.
    pub owner: Option<[u8; 32]>,
    /// The person of a call in the user scope.
    pub user: Option<[u8; 32]>,
    pub rule: u32,
    /// In milliseconds since the start of 1970.
    pub at: i64,
    /// The milliseconds to the next time, for an event that is sent again.
    pub period: Option<i64>,
    /// The label class of the event, its key, and each time it has had.
    pub class: u32,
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
            user: row.get("user")?,
            rule: row.get("rule")?,
            at: row.get("at")?,
            period: row.get("period")?,
            class: row.get("class")?,
        })
    }
}

impl Store {
    /// Removes the due times of `gone` and then stores those in `set`, in as
    /// many transactions as the write-ahead log needs. Sending an event removes
    /// its due time as well (`event_sent`).
    pub fn set_due_events(&mut self, set: &[DueEvent], gone: &[EventTarget]) -> Result<()> {
        let gone = gone.iter().map(|target| (*target, None));
        let set = set.iter().map(|due| (due.target, Some(due)));
        let changes = Vec::from_iter(gone.chain(set));
        let mut limit = 256;
        let mut done = 0;
        while done < changes.len() {
            let some = &changes[done..changes.len().min(done + limit)];
            match self.transact(|db, _| write(db, some)) {
                Err(Error::WalBudgetExceeded) if limit > 1 => limit /= 4,
                result => {
                    result?;
                    done += some.len();
                }
            }
        }
        Ok(())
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
             WHERE at<=? ORDER BY at,target",
            params![now],
            DueEvent::read,
        )
    }

    /// Returns the earliest time after `now` at which an event is due.
    pub fn next_due_event(&self, now: i64) -> Result<Option<i64>> {
        Ok(self
            .db
            .query(
                "SELECT at FROM due_events WHERE at>? ORDER BY at LIMIT 1",
                [now],
                |r| r.get(0),
            )?
            .pop())
    }

    /// Whether the calls of an instance still have to be evaluated.
    pub fn has_unevaluated(&self) -> Result<bool> {
        let sql = "SELECT EXISTS(SELECT 1 FROM unevaluated_instances)";
        Ok(self.db.query(sql, [], |r| r.get::<_, bool>(0))? == [true])
    }

    /// Returns the instances whose calls still have to be evaluated, each with
    /// the count of the changes that ask for it.
    pub fn unevaluated_instances(&self) -> Result<Vec<([u8; 32], i64)>> {
        let sql = "SELECT id,changes FROM unevaluated_instances ORDER BY id";
        self.db.query(sql, [], |r| Ok((r.get(0)?, r.get(1)?)))
    }

    /// Records that the calls of these instances were evaluated, each after the
    /// count of changes beside it. A change since then keeps the note.
    pub fn evaluated_instances(&mut self, instances: &[([u8; 32], i64)]) -> Result<()> {
        self.transact(|db, _| {
            for (instance, changes) in instances {
                db.execute(
                    "DELETE FROM unevaluated_instances WHERE id=? AND changes=?",
                    params![instance, changes],
                )?;
            }
            Ok(())
        })
    }
}

/// Reads when the closed store in `file` needs a wake next, which is at once
/// where an instance was not evaluated.
pub fn next_due_at(file: &Path) -> Result<Option<i64>> {
    let db = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let sql = "SELECT count(*) FROM sqlite_schema
               WHERE name IN ('due_events','unevaluated_instances')";
    if db.query_row(sql, [], |r| r.get::<_, i32>(0))? != 2 {
        return Ok(None);
    }
    let sql = "SELECT min(at) FROM (SELECT min(at) AS at FROM due_events
               UNION ALL SELECT 0 FROM unevaluated_instances)";
    Ok(db.query_row(sql, [], |r| r.get(0))?)
}

fn write(db: &Database, changes: &[(EventTarget, Option<&DueEvent>)]) -> Result<()> {
    for (target, due) in changes {
        let Some(due) = due else {
            db.execute("DELETE FROM due_events WHERE target=?", [target.encode()])?;
            continue;
        };
        db.execute(
            "INSERT OR REPLACE INTO due_events VALUES(?,?,?,?,?,?,?,?,?,?)",
            params![
                target.encode(),
                target.instance,
                target.handler,
                target.owning_row,
                due.owner,
                due.user,
                due.rule,
                due.at,
                due.period,
                due.class
            ],
        )?;
    }
    Ok(())
}

/// Notes a plan with calls of `once`, `agent` or `every`, so that its instances
/// are evaluated once they are made. A store without a server has no such notes
/// until `install_origins` writes them.
pub(crate) fn note_calls(db: &Database, hash: PlanHash, plan: &ExecutablePlan) -> Result<()> {
    let mut rules = plan.rules.values();
    if rules.any(|rule| matches!(rule.principal, RulePrincipal::Writer { .. })) && installed(db)? {
        db.execute("INSERT OR IGNORE INTO issue_plans VALUES(?)", [hash.0])?;
    }
    Ok(())
}

/// Removes the time of an event in the transaction that writes its marker, so a
/// restart neither loses nor repeats it. An event with a period keeps its row,
/// and the server moves its time after sending it.
pub(crate) fn event_sent(db: &Database, target: &[u8]) -> Result<()> {
    if target.len() == 68 && installed(db)? {
        let sql = "DELETE FROM due_events WHERE target=? AND period IS NULL";
        db.execute(sql, [target])?;
    }
    Ok(())
}

impl Writer<'_> {
    /// Notes every instance with calls, where an undo, a rewind or a merge
    /// writes rows that no event of the instance wrote.
    pub(crate) fn note_restored(&self) -> Result<()> {
        self.write_op(|db| match installed(db)? {
            true => {
                db.execute(
                    "INSERT INTO unevaluated_instances SELECT id,1 FROM instances
                     WHERE plan IN (SELECT hash FROM issue_plans)
                     ON CONFLICT(id) DO UPDATE SET changes=changes+1",
                    [],
                )?;
                Ok(())
            }
            false => Ok(()),
        })
    }
}

/// Whether a call of `plan` waits for a time.
fn waits(plan: &ExecutablePlan) -> bool {
    let timed =
        |op: &Operation| matches!(op, Operation::Issue { options, .. } if options.at.is_some());
    let mut rules = plan.rules.values();
    rules.any(|rule| matches!(rule.trigger, RuleTrigger::Schedule { .. }))
        || plan.functions.iter().any(|f| f.body.contains_op(timed))
}

fn installed(db: &Database) -> Result<bool> {
    let sql = "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='issue_plans')";
    Ok(db.query(sql, [], |r| r.get::<_, bool>(0))? == [true])
}

/// Installs the tables. A store that had plans before them notes those with
/// calls, and has the instances evaluated that can wait for a time. A plan that
/// this server cannot read has no instance that it can run.
pub(super) fn install(db: &Database) -> Result<()> {
    let first = !installed(db)?;
    db.batch(DUE_EVENTS)?;
    if !first {
        return Ok(());
    }
    let hashes: Vec<[u8; 32]> = db.query("SELECT hash FROM plans", [], |r| r.get(0))?;
    for hash in hashes {
        let sql = "SELECT executable FROM plans WHERE hash=?";
        let plans: Vec<Vec<u8>> = db.query(sql, [hash], |r| r.get(0))?;
        for bytes in plans {
            let Ok(plan) = decode_retained_plan(PlanHash(hash), &bytes) else {
                continue;
            };
            note_calls(db, PlanHash(hash), &plan)?;
            if waits(&plan) {
                db.execute(
                    "INSERT INTO unevaluated_instances SELECT id,1 FROM instances WHERE plan=?",
                    [hash],
                )?;
            }
        }
    }
    Ok(())
}

/// A commit leaves a scan for its own instance only. The triggers note, in the
/// transaction of the change, each instance that something else can give an
/// event: the act that made it, an upgrade, or another input. Where the members
/// change, a creator can have the access again that a call needs.
/// `Writer::note_restored` does this for the operations on the history. The count
/// tells a change that is made during an evaluation from those before it.
///
/// `timed_causes` names the rows of `request_causes` whose chain a time began. It
/// is a table of its own, because a server without it writes all columns of
/// `request_causes`.
const DUE_EVENTS: &str = "
      CREATE TABLE IF NOT EXISTS due_events(
        target BLOB PRIMARY KEY,instance BLOB NOT NULL,handler INTEGER NOT NULL,
        marker BLOB NOT NULL,owner BLOB,user BLOB,rule INTEGER NOT NULL,
        at INTEGER NOT NULL,period INTEGER,class INTEGER NOT NULL);
      CREATE INDEX IF NOT EXISTS due_event_rules ON due_events(instance,rule);
      CREATE INDEX IF NOT EXISTS due_event_times ON due_events(at);
      CREATE TABLE IF NOT EXISTS issue_plans(hash BLOB PRIMARY KEY) WITHOUT ROWID;
      CREATE TABLE IF NOT EXISTS timed_causes(
        request BLOB, person BLOB, PRIMARY KEY(request, person)) WITHOUT ROWID;
      CREATE TRIGGER IF NOT EXISTS forget_timed_cause AFTER DELETE ON request_causes
      BEGIN DELETE FROM timed_causes WHERE request=OLD.request AND person=OLD.person; END;
      CREATE TABLE IF NOT EXISTS unevaluated_instances(
        id BLOB PRIMARY KEY, changes INTEGER NOT NULL) WITHOUT ROWID;
      CREATE TRIGGER IF NOT EXISTS evaluate_made_instance AFTER INSERT ON instances
      WHEN NEW.plan IN (SELECT hash FROM issue_plans)
      BEGIN INSERT INTO unevaluated_instances VALUES(NEW.id,1)
        ON CONFLICT(id) DO UPDATE SET changes=changes+1; END;
      CREATE TRIGGER IF NOT EXISTS evaluate_upgraded_instance AFTER UPDATE OF plan ON instances
      WHEN NEW.plan<>OLD.plan AND NEW.plan IN (SELECT hash FROM issue_plans)
      BEGIN INSERT INTO unevaluated_instances VALUES(NEW.id,1)
        ON CONFLICT(id) DO UPDATE SET changes=changes+1; END;
      CREATE TRIGGER IF NOT EXISTS evaluate_bound_instance AFTER INSERT ON bindings
      BEGIN INSERT INTO unevaluated_instances SELECT id,1 FROM instances
        WHERE id=NEW.instance AND plan IN (SELECT hash FROM issue_plans)
        ON CONFLICT(id) DO UPDATE SET changes=changes+1; END;
      CREATE TRIGGER IF NOT EXISTS evaluate_rebound_instance AFTER UPDATE OF payload ON bindings
      WHEN NEW.payload<>OLD.payload
      BEGIN INSERT INTO unevaluated_instances SELECT id,1 FROM instances
        WHERE id=NEW.instance AND plan IN (SELECT hash FROM issue_plans)
        ON CONFLICT(id) DO UPDATE SET changes=changes+1; END;
      CREATE TRIGGER IF NOT EXISTS evaluate_after_member_change AFTER INSERT ON authority_log
      WHEN NEW.detail IS NOT NULL
      BEGIN INSERT INTO unevaluated_instances SELECT id,1 FROM instances
        WHERE plan IN (SELECT hash FROM issue_plans)
        ON CONFLICT(id) DO UPDATE SET changes=changes+1; END;";

/// The names of the tables, indexes and triggers above.
pub(super) const DUE_NAMES: [&str; 12] = [
    "due_events",
    "due_event_rules",
    "due_event_times",
    "issue_plans",
    "timed_causes",
    "forget_timed_cause",
    "unevaluated_instances",
    "evaluate_made_instance",
    "evaluate_upgraded_instance",
    "evaluate_bound_instance",
    "evaluate_rebound_instance",
    "evaluate_after_member_change",
];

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
            user: None,
            rule: 3,
            at,
            period: None,
            class: 0,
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
    fn sending_an_event_removes_its_time_in_the_same_transaction() -> Result<()> {
        let mut store = Store::open_in_memory()?;
        store.install_origins()?;
        store.set_due_events(&[due(1, 50), due(2, 50)], &[])?;
        let target = due(1, 50).target;
        let target = target.encode();
        let stopped: Result<()> = store.transact(|db, _| {
            event_sent(db, &target)?;
            Err(super::super::Error::WalBudgetExceeded)
        });
        assert!(stopped.is_err());
        assert_eq!(store.due_events([1; 32], 3)?.len(), 2);
        store.transact(|db, _| event_sent(db, &target))?;
        assert_eq!(store.due_events([1; 32], 3)?, [due(2, 50)]);
        Ok(())
    }

    /// A refused event gets its marker in a later transaction. A restart before
    /// that finds the time and refuses the event again.
    #[test]
    fn a_refused_event_keeps_its_time_until_the_refusal_is_recorded() -> Result<()> {
        use crate::{
            log::{EventOutcome, RefusalReason},
            sequencer::{BatchOptions, EventOverlay, OverlayView, QueuedEvent, Sequencer},
        };
        let refused = EventOutcome::Refused(RefusalReason::CommitPages);
        let mut store = Store::open_in_memory()?;
        store.install_origins()?;
        store.set_due_events(&[due(1, 50)], &[])?;
        // The event that records the refusal has no retry key.
        let recorded = EventOutcome::Accepted(vec![]);
        for (ingress, outcome, key) in [(1, refused, Some(vec![1; 32])), (2, recorded, None)] {
            let event = QueuedEvent {
                ingress,
                principal: [9; 32],
                target: due(1, 50).target.encode(),
                retry_key: key,
                plan_hash: [2; 32],
                arguments: vec![],
                evidence: None,
                admitted_at_ms: 0,
                random_seed: [4; 32],
            };
            Sequencer::open(&mut store, Default::default())?.submit(
                vec![event],
                &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                    Ok(EventOverlay::new(outcome.clone()))
                },
                BatchOptions::default(),
            )?;
            assert_eq!(store.due_events([1; 32], 3)?.len(), 2 - ingress as usize);
        }
        Ok(())
    }

    /// The times take more pages than one transaction may write.
    #[test]
    fn the_times_of_a_long_list_are_stored_in_portions() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut store = Store::open(dir.path().join("space.sqlite"))?;
        store.install_origins()?;
        let times = Vec::from_iter((0..20_000u32).map(|n| {
            let mut due = due(0, n.into());
            // The keys of rows are in no order.
            let mut key = [0; 32];
            key[..4].copy_from_slice(&n.wrapping_mul(2_654_435_761).to_be_bytes());
            due.target.owning_row = Some(key);
            due
        }));
        store.set_due_events(&times, &[])?;
        assert_eq!(store.due_events([1; 32], 3)?.len(), times.len());
        let gone = Vec::from_iter(times.iter().map(|due| due.target));
        store.set_due_events(&times[..1], &gone)?;
        assert_eq!(store.due_events([1; 32], 3)?, times[..1]);
        Ok(())
    }

    /// Makes an instance of a plan with calls and one of a plan without.
    fn two_instances() -> Result<(tempfile::TempDir, Store)> {
        let dir = tempfile::tempdir()?;
        let mut store = Store::open(dir.path().join("space.sqlite"))?;
        store.install_origins()?;
        store.transact(|db, _| {
            db.execute("INSERT INTO issue_plans VALUES(?)", [[8u8; 32]])?;
            for (id, plan) in [([1u8; 32], [8u8; 32]), ([2; 32], [9; 32])] {
                db.execute(
                    "INSERT INTO instances(id,plan,lineage) VALUES(?,?,zeroblob(32))",
                    [id, plan],
                )?;
            }
            Ok(())
        })?;
        Ok((dir, store))
    }

    fn evaluated(store: &mut Store) -> Result<()> {
        let noted = store.unevaluated_instances()?;
        store.evaluated_instances(&noted)
    }

    #[test]
    fn each_change_that_can_give_a_call_another_value_notes_the_instance() -> Result<()> {
        let (dir, mut store) = two_instances()?;
        assert_eq!(store.unevaluated_instances()?, [([1; 32], 1)]);
        let bind = "INSERT INTO bindings VALUES(?,0,x'01')";
        let changes = [
            (bind, true),
            ("UPDATE bindings SET payload=x'02' WHERE instance=?", true),
            ("UPDATE bindings SET payload=x'02' WHERE instance=?", false),
            ("UPDATE instances SET plan=zeroblob(32) WHERE id=?", false),
            (
                "UPDATE instances SET plan=(SELECT hash FROM issue_plans) WHERE id=?",
                true,
            ),
        ];
        for (sql, noted) in changes {
            evaluated(&mut store)?;
            assert!(!store.has_unevaluated()?);
            store.transact(|db, _| db.execute(sql, [[1u8; 32]]))?;
            assert_eq!(store.has_unevaluated()?, noted, "{sql}");
        }
        // An instance without calls is never noted.
        evaluated(&mut store)?;
        store.transact(|db, _| db.execute(bind, [[2u8; 32]]))?;
        assert!(!store.has_unevaluated()?);

        let file = dir.path().join("space.sqlite");
        assert_eq!(next_due_at(&file)?, None);
        store.write(|w| w.note_restored())?;
        store.write(|w| w.note_restored())?;
        assert_eq!(store.unevaluated_instances()?, [([1; 32], 2)]);
        // The first change was evaluated before the second was made.
        store.evaluated_instances(&[([1; 32], 1)])?;
        assert!(store.has_unevaluated()?);
        store.park()?;
        assert_eq!(next_due_at(&file)?, Some(0));
        Ok(())
    }

    #[test]
    fn a_change_of_the_members_notes_the_instances_with_calls() -> Result<()> {
        use crate::members::{Role, Subject};
        let (_dir, mut store) = two_instances()?;
        let person = |id| Subject::Principal(crate::events::PrincipalId([id; 32]));
        store.set_member(person(4), Some(Role::Owner))?;
        evaluated(&mut store)?;
        store.set_member(person(5), Some(Role::Writer))?;
        assert_eq!(store.unevaluated_instances()?, [([1; 32], 1)]);
        Ok(())
    }

    /// A store that a server opened before it had these tables. An instance whose
    /// calls cannot wait for a time is evaluated with its next event.
    #[test]
    fn the_tables_note_the_instances_that_were_there_before_them() -> Result<()> {
        let mut store = Store::open_in_memory()?;
        store.install_origins()?;
        for name in DUE_NAMES {
            let kinds = "SELECT type FROM sqlite_schema WHERE name=?";
            let kind: Vec<String> = store.db.query(kinds, [name], |r| r.get(0))?;
            // A table takes its index and its triggers with it.
            for kind in kind.iter().filter(|kind| *kind != "index") {
                store.db.batch(&format!("DROP {kind} {name}"))?;
            }
        }
        assert!(!installed(&store.db)?);
        let calls = [
            ([1u8; 32], Some(RuleTrigger::Schedule { minutes: 1 })),
            ([2; 32], None),
            ([3; 32], Some(RuleTrigger::Change)),
        ];
        for (id, call) in calls {
            let plan = plan(call);
            store.install_plan(&plan)?;
            let hash = commonfabric_core_ir::plan::executable_hash(&plan)
                .unwrap()
                .0;
            store.db.execute(
                "INSERT INTO instances(id,plan,lineage) VALUES(?,?,zeroblob(32))",
                [id, hash],
            )?;
        }
        store.install_origins()?;
        assert_eq!(store.unevaluated_instances()?, [([1; 32], 1)]);
        // A second opening notes nothing, and an installed plan is known.
        evaluated(&mut store)?;
        store.install_origins()?;
        store.install_plan(&plan(Some(RuleTrigger::Change)))?;
        assert!(!store.has_unevaluated()?);
        let noted = "SELECT count(*) FROM issue_plans";
        assert_eq!(store.db.query(noted, [], |r| r.get::<_, u32>(0))?, [2]);
        Ok(())
    }

    fn plan(call: Option<RuleTrigger>) -> ExecutablePlan {
        use commonfabric_core_ir::plan::{
            HandlerId, Header, LineageId, ProfileHash, QueryId, RuleBudget, RuleDef, RuleId,
            RuleMode, Scope, SiteId, TypeId,
        };
        let rule = call.map(|trigger| RuleDef {
            query: QueryId(0),
            trigger,
            handler: HandlerId(0),
            principal: RulePrincipal::Writer {
                site: SiteId([0; 32]),
                scope: Scope::PerSpace,
                output: TypeId(0),
                agent: false,
                ceiling: None,
            },
            mode: RuleMode::LatestState,
            budget: RuleBudget {
                fuel: 1,
                effects: 0,
                interval_seconds: 1,
            },
        });
        ExecutablePlan {
            header: Header {
                format_version: 1,
                language_version: 1,
                execution_profile: ProfileHash([0; 32]),
                lineage: LineageId([1; 32]),
            },
            types: vec![],
            relations: Default::default(),
            inputs: Default::default(),
            queries: Default::default(),
            views: Default::default(),
            constants: vec![],
            functions: vec![],
            handlers: Default::default(),
            rules: rule.map(|rule| (RuleId(0), rule)).into_iter().collect(),
            effects: Default::default(),
            templates: Default::default(),
            sub_plans: Default::default(),
            policies: Default::default(),
            labels: Default::default(),
            interface: Default::default(),
        }
    }
}
