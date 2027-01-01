//! What a person's harness did for the requests that it carries out.
//!
//! The server sends such a request to no address. A harness of the person who
//! asked claims it for a time, reports progress, and supplies the result. The
//! request itself stays in the outbox. A row here begins when the request can be
//! claimed. After the person removed the request it keeps only its label.

use rusqlite::params;
use serde::{Deserialize, Serialize};

use super::{PrincipalId, SpaceTransaction, replay::Mutation};
use crate::{
    LabelClassId,
    binding::{Error, ReadOnlyDb, Result, Snapshot, Writer},
    outbox::{self, RequestId, State},
};

const TABLE: &str = "
CREATE TABLE IF NOT EXISTS outbox_leases(
    request_id BLOB PRIMARY KEY CHECK(length(request_id)=32),
    principal BLOB NOT NULL CHECK(length(principal)=32),
    phase INTEGER NOT NULL, holder BLOB, claims INTEGER NOT NULL,
    claimed_at_ms INTEGER NOT NULL, until_ms INTEGER NOT NULL,
    reports INTEGER NOT NULL, reported_at_ms INTEGER NOT NULL,
    message TEXT, result BLOB, label INTEGER
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS lease_requester ON outbox_leases(principal);";

/// Names the columns, so that a later server can add one.
const INSERT: &str = "INSERT INTO outbox_leases(request_id,principal,phase,holder,claims,
    claimed_at_ms,until_ms,reports,reported_at_ms,message,result,label)";
/// What `INSERT` puts after the person: phase 0 is `Phase::Waiting`.
const WAITING: &str = "0,NULL,0,0,0,0,0,NULL,NULL,NULL";

/// How far a request has come. The codes are stored.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Phase {
    #[default]
    Waiting,
    /// A harness holds it, or held it until its lease ended.
    Claimed,
    Settled,
    Canceled,
    /// The person removed the request. It never comes back.
    Removed,
}

impl Phase {
    fn decode(code: u8) -> Result<Self> {
        [
            Self::Waiting,
            Self::Claimed,
            Self::Settled,
            Self::Canceled,
            Self::Removed,
        ]
        .get(code as usize)
        .copied()
        .ok_or(Error::Format("Invalid lease phase"))
    }
}

/// The latest milestone of the run that holds the request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Report {
    pub message: String,
    pub at_ms: i64,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Lease {
    pub phase: Phase,
    /// The session key of the harness that claimed the request last.
    pub holder: Option<PrincipalId>,
    /// How often the request was claimed. A lease that ended says nothing about
    /// the run, so this is no count of failures.
    pub claims: u32,
    pub claimed_at_ms: i64,
    pub until_ms: i64,
    /// How many milestones the current holder reported.
    pub reports: u32,
    pub report: Option<Report>,
    pub result: Option<Vec<u8>>,
    /// The label of all that runs have written so far. Whether a later step is
    /// admitted depends on it, so a new claim and a removal keep it.
    pub label: Option<LabelClassId>,
}

/// One step of a harness or of the person who asked. A step with a text brings
/// the new label of the lease, which the host has joined from the one before and
/// the label of the text.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Step {
    Claim {
        by: PrincipalId,
        for_ms: i64,
    },
    Renew {
        by: PrincipalId,
        for_ms: i64,
    },
    Report {
        by: PrincipalId,
        message: String,
        label: LabelClassId,
    },
    Settle {
        by: PrincipalId,
        #[serde(with = "serde_bytes")]
        result: Vec<u8>,
        label: LabelClassId,
    },
    Cancel,
    Remove,
}

impl Lease {
    fn held_by(&self, key: PrincipalId, now_ms: i64) -> bool {
        self.phase == Phase::Claimed && self.holder == Some(key) && now_ms < self.until_ms
    }

    /// The lease after `step`, or nothing if its state does not admit the step.
    pub fn after(mut self, step: &Step, now_ms: i64) -> Option<Self> {
        match step {
            Step::Claim { by, for_ms } => {
                let free = self.phase == Phase::Waiting
                    || self.phase == Phase::Claimed && now_ms >= self.until_ms;
                if !free || *for_ms <= 0 {
                    return None;
                }
                self = Self {
                    phase: Phase::Claimed,
                    holder: Some(*by),
                    claims: self.claims.saturating_add(1),
                    claimed_at_ms: now_ms,
                    until_ms: now_ms.checked_add(*for_ms)?,
                    label: self.label,
                    ..Self::default()
                };
            }
            Step::Renew { by, for_ms } => {
                if !self.held_by(*by, now_ms) || *for_ms <= 0 {
                    return None;
                }
                self.until_ms = now_ms.checked_add(*for_ms)?;
            }
            Step::Report { by, message, label } => {
                if !self.held_by(*by, now_ms) {
                    return None;
                }
                self.reports = self.reports.checked_add(1)?;
                self.report = Some(Report {
                    message: message.clone(),
                    at_ms: now_ms,
                });
                self.label = Some(*label);
            }
            Step::Settle { by, result, label } => {
                if !self.held_by(*by, now_ms) {
                    return None;
                }
                self.phase = Phase::Settled;
                self.result = Some(result.clone());
                self.label = Some(*label);
            }
            Step::Cancel => {
                if !matches!(self.phase, Phase::Waiting | Phase::Claimed) {
                    return None;
                }
                self.phase = Phase::Canceled;
            }
            Step::Remove => {
                if self.phase == Phase::Removed {
                    return None;
                }
                self = Self {
                    phase: Phase::Removed,
                    label: self.label,
                    ..Self::default()
                };
            }
        }
        Some(self)
    }
}

fn read(db: &ReadOnlyDb<'_>, id: RequestId) -> Result<Option<(PrincipalId, Lease)>> {
    db.query(
        "SELECT principal,phase,holder,claims,claimed_at_ms,until_ms,reports,
            reported_at_ms,message,result,label
         FROM outbox_leases WHERE request_id=?",
        [id],
        |r| {
            let report = r.get::<_, Option<String>>(8)?;
            Ok((
                PrincipalId(r.get(0)?),
                r.get::<_, u8>(1)?,
                Lease {
                    phase: Phase::default(),
                    holder: r.get::<_, Option<[u8; 32]>>(2)?.map(PrincipalId),
                    claims: r.get(3)?,
                    claimed_at_ms: r.get(4)?,
                    until_ms: r.get(5)?,
                    reports: r.get(6)?,
                    report: match report {
                        Some(message) => Some(Report {
                            message,
                            at_ms: r.get(7)?,
                        }),
                        None => None,
                    },
                    result: r.get(9)?,
                    label: r.get(10)?,
                },
            ))
        },
    )?
    .pop()
    .map(|(principal, phase, lease)| {
        let phase = Phase::decode(phase)?;
        Ok((principal, Lease { phase, ..lease }))
    })
    .transpose()
}

/// Whether the outbox still waits for the answer of the request.
fn open(db: &ReadOnlyDb<'_>, id: RequestId, now_ms: i64) -> Result<bool> {
    Ok(!db
        .query(
            "SELECT 1 FROM outbox WHERE idempotency_key=? AND binding IS NOT NULL
             AND canceled=0 AND state IN (?,?) AND expires_at_ms>?",
            params![id, State::Pending as u8, State::Reserved as u8, now_ms],
            |_| Ok(()),
        )?
        .is_empty())
}

/// Whether the answer of the request reached the pattern that asked.
fn answered(db: &ReadOnlyDb<'_>, id: RequestId) -> Result<bool> {
    let ended = db.query(
        "SELECT EXISTS(SELECT 1 FROM events e WHERE e.ingress=r.ingress AND e.outcome IS NULL)
         FROM outbox o JOIN outbox_responses r ON r.request_id=o.idempotency_key
         WHERE o.idempotency_key=? AND o.state NOT IN (?,?,?)",
        params![
            id,
            State::Pending as u8,
            State::Reserved as u8,
            State::Sent as u8
        ],
        |r| r.get::<_, bool>(0),
    )?;
    Ok(ended == [false])
}

impl Writer<'_> {
    /// Lets the harnesses of the person who asked claim a request that waits
    /// for its answer. Returns whether the request has a lease now, which one
    /// that was answered, canceled or removed before does not get.
    pub fn open_lease(&self, id: RequestId) -> Result<bool> {
        self.write_op(|db| {
            db.batch(TABLE)?;
            db.execute(
                &format!(
                    "{INSERT} SELECT idempotency_key,principal,{WAITING}
                     FROM outbox WHERE idempotency_key=? AND binding IS NOT NULL
                         AND canceled=0 AND state IN (?,?)
                     ON CONFLICT DO NOTHING"
                ),
                params![id, State::Pending as u8, State::Reserved as u8],
            )?;
            let lease = read(&db.read_only(), id)?;
            Ok(lease.is_some_and(|(_, lease)| lease.phase != Phase::Removed))
        })
    }

    /// Returns `false` and writes nothing if the request is not one of
    /// `person`, or if its state does not admit the step.
    pub(super) fn step_lease(
        &self,
        person: PrincipalId,
        id: RequestId,
        step: Step,
        now_ms: i64,
    ) -> Result<bool> {
        self.write_op(|db| {
            db.batch(TABLE)?;
            let current = db.read_only();
            let Some((owner, lease)) = read(&current, id)? else {
                return Ok(false);
            };
            let admitted = match step {
                Step::Remove => answered(&current, id)?,
                _ => open(&current, id, now_ms)?,
            };
            if owner != person || !admitted {
                return Ok(false);
            }
            let Some(next) = lease.after(&step, now_ms) else {
                return Ok(false);
            };
            write(db, id, &step, &next)?;
            self.record_space_change(|| Mutation::Lease(person, id, step, now_ms));
            Ok(true)
        })
    }

    /// Applies a step that the history of the space records. The history says
    /// neither that a lease was opened nor how far the outbox has come. So a
    /// step that finds no lease opens it, and only the lease can refuse it.
    pub(super) fn replay_lease(
        &self,
        person: PrincipalId,
        id: RequestId,
        step: &Step,
        now_ms: i64,
    ) -> Result<()> {
        self.write_op(|db| {
            db.batch(TABLE)?;
            crate::schema::install_outbox(db)?;
            db.execute(
                &format!("{INSERT} VALUES(?,?,{WAITING}) ON CONFLICT DO NOTHING"),
                params![id, person.0],
            )?;
            let others = db.query(
                "SELECT 1 FROM outbox WHERE idempotency_key=? AND principal<>?",
                params![id, person.0],
                |_| Ok(()),
            )?;
            let next = read(&db.read_only(), id)?
                .filter(|(owner, _)| *owner == person && others.is_empty())
                .and_then(|(_, lease)| lease.after(step, now_ms))
                .ok_or(Error::Format("Conflicting lease replay"))?;
            write(db, id, step, &next)
        })
    }
}

/// Stores the lease that `step` leads to. A removal also deletes what the
/// request says and what answered it. The outbox keeps its key, so that the
/// same request is never sent again.
fn write(db: &crate::binding::Database, id: RequestId, step: &Step, lease: &Lease) -> Result<()> {
    if *step == Step::Remove {
        outbox::empty(db, id)?;
    }
    let report = lease.report.as_ref();
    db.execute(
        "UPDATE outbox_leases SET phase=?,holder=?,claims=?,claimed_at_ms=?,until_ms=?,
            reports=?,reported_at_ms=?,message=?,result=?,label=?
         WHERE request_id=?",
        params![
            lease.phase as u8,
            lease.holder.map(|key| key.0),
            lease.claims,
            lease.claimed_at_ms,
            lease.until_ms,
            lease.reports,
            report.map_or(0, |r| r.at_ms),
            report.map(|r| r.message.as_str()),
            lease.result,
            lease.label,
            id
        ],
    )?;
    Ok(())
}

impl SpaceTransaction<'_, '_> {
    /// Applies a step to a request of the person who sent this event, at the
    /// time of its batch. Returns `false` where the request does not admit it.
    pub fn step_lease(&self, id: RequestId, step: Step) -> Result<bool> {
        self.writer
            .step_lease(self.actor(), id, step, self.batch_time_ms)
    }
}

impl Snapshot<'_> {
    /// The lease of a request that `person` made, also of one they removed.
    pub fn lease(&self, person: PrincipalId, id: RequestId) -> Result<Option<Lease>> {
        if !self.has_table("outbox_leases")? {
            return Ok(None);
        }
        let found = read(&self.db().read_only(), id)?;
        Ok(found.and_then(|(owner, lease)| (owner == person).then_some(lease)))
    }

    /// People who have a request here, including a removal that a worker
    /// may still need to reflect in Home.
    pub fn requesters(&self) -> Result<Vec<PrincipalId>> {
        if !self.has_table("outbox_leases")? {
            return Ok(vec![]);
        }
        self.db().read_only().query(
            "SELECT DISTINCT principal FROM outbox_leases ORDER BY principal",
            [],
            |r| Ok(PrincipalId(r.get(0)?)),
        )
    }

    /// The leases of the requests that `person` made and has not removed.
    pub fn leases(&self, person: PrincipalId) -> Result<Vec<(RequestId, Lease)>> {
        self.request_leases(person, false)
    }

    /// A worker also follows explicit removals, including those it missed
    /// while disconnected. A missing row alone cannot establish a removal.
    pub fn request_leases(
        &self,
        person: PrincipalId,
        include_removed: bool,
    ) -> Result<Vec<(RequestId, Lease)>> {
        if !self.has_table("outbox_leases")? {
            return Ok(vec![]);
        }
        let db = self.db().read_only();
        db.query(
            "SELECT request_id FROM outbox_leases WHERE principal=? AND (? OR phase<>4)
             ORDER BY request_id",
            params![person.0, include_removed],
            |r| r.get(0),
        )?
        .into_iter()
        .map(|id| {
            let (_, lease) = read(&db, id)?.ok_or(Error::Format("Missing lease"))?;
            Ok((id, lease))
        })
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        binding::Store,
        events::EventAdmission,
        outbox::{Attempt, Binding, Egress, Outbox, OutboxResponse, Reservation},
    };

    const PERSON: PrincipalId = PrincipalId([1; 32]);
    const FIRST: PrincipalId = PrincipalId([2; 32]);
    const SECOND: PrincipalId = PrincipalId([3; 32]);
    const ID: RequestId = [4; 32];

    /// A store with one request of `PERSON` that a harness can claim.
    fn waiting() -> Store {
        let admission = EventAdmission::open(
            Store::open_in_memory().unwrap(),
            Default::default(),
            0,
            |_| Ok(()),
        );
        let mut store = Outbox::open(admission.unwrap()).unwrap().into_store();
        store
            .write(|w| {
                w.write_op(|db| {
                    db.execute(
                        "INSERT INTO outbox(idempotency_key,batch,sink,payload,digest,label,
                            principal,expires_at_ms,state,binding)
                         VALUES(?,1,?,?,?,0,?,9000,1,x'00')",
                        params![ID, [5u8; 32], b"private words", [6u8; 32], PERSON.0],
                    )
                })?;
                assert!(w.open_lease(ID)?);
                Ok(())
            })
            .unwrap();
        store
    }

    fn step(store: &mut Store, now_ms: i64, step: Step) -> bool {
        store
            .write(|w| w.step_lease(PERSON, ID, step, now_ms))
            .unwrap()
    }

    fn lease(store: &Store) -> Lease {
        let mut all = store.read(|s| s.leases(PERSON)).unwrap();
        assert_eq!(all.len(), 1);
        all.pop().unwrap().1
    }

    fn claim(by: PrincipalId) -> Step {
        Step::Claim { by, for_ms: 100 }
    }

    fn report(by: PrincipalId, message: &str) -> Step {
        let message = message.into();
        Step::Report {
            by,
            message,
            label: 7,
        }
    }

    fn settle(by: PrincipalId) -> Step {
        let result = b"done".to_vec();
        Step::Settle {
            by,
            result,
            label: 8,
        }
    }

    /// A server that is one release older reads these records.
    #[test]
    fn the_steps_in_the_history_keep_their_bytes() {
        let steps = [
            claim(FIRST),
            Step::Renew {
                by: FIRST,
                for_ms: 5,
            },
            report(FIRST, "one"),
            settle(FIRST),
            Step::Cancel,
            Step::Remove,
        ];
        let key = |byte: &str| format!("dc0020{}", byte.repeat(32));
        let by = key("02");
        for (step, stored) in steps.into_iter().zip([
            format!("81a5436c61696d92{by}64"),
            format!("81a552656e657792{by}05"),
            format!("81a65265706f727493{by}a36f6e6507"),
            format!("81a6536574746c6593{by}c404646f6e6508"),
            "a643616e63656c".into(),
            "a652656d6f7665".into(),
        ]) {
            let change = Mutation::Lease(PERSON, ID, step, 1000);
            let bytes = rmp_serde::to_vec(&change).unwrap();
            let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
            let [person, id] = [key("01"), key("04")];
            assert_eq!(hex, format!("81a54c6561736594{person}{id}{stored}cd03e8"));
            let read: Mutation = rmp_serde::from_slice(&bytes).unwrap();
            assert_eq!(rmp_serde::to_vec(&read).unwrap(), bytes);
        }
    }

    #[test]
    fn one_harness_holds_a_request_until_its_lease_ends() {
        let mut store = waiting();
        assert_eq!(lease(&store), Lease::default());
        assert!(!step(&mut store, 1000, report(FIRST, "early")));
        assert!(step(&mut store, 1000, claim(FIRST)));
        assert!(!step(&mut store, 1099, claim(SECOND)));
        assert!(step(&mut store, 1050, report(FIRST, "one")));
        assert!(step(&mut store, 1060, report(FIRST, "two")));
        let held = lease(&store);
        let two = Report {
            message: "two".into(),
            at_ms: 1060,
        };
        assert_eq!((held.reports, held.report), (2, Some(two)));
        let renew = |by| Step::Renew { by, for_ms: 100 };
        assert!(!step(&mut store, 1090, renew(SECOND)));
        assert!(step(&mut store, 1090, renew(FIRST)));
        assert!(!step(&mut store, 1189, claim(SECOND)));
        assert!(!step(&mut store, 1190, settle(FIRST)));

        // The next harness starts without the milestones of the first. That it
        // could claim depends on the first one, whose label stays.
        assert!(step(&mut store, 1190, claim(SECOND)));
        let taken = lease(&store);
        assert_eq!((taken.claims, taken.reports, taken.report), (2, 0, None));
        assert_eq!(taken.label, Some(7));
        assert!(!step(&mut store, 1200, settle(FIRST)));
        assert!(step(&mut store, 1200, settle(SECOND)));
        let settled = lease(&store);
        assert_eq!(settled.result, Some(b"done".to_vec()));
        assert_eq!(settled.label, Some(8));
        assert!(!step(&mut store, 1201, Step::Cancel));
        assert!(!step(&mut store, 5000, claim(FIRST)));
    }

    #[test]
    fn the_first_of_a_cancellation_and_a_result_stands() {
        for claimed in [false, true] {
            let mut store = waiting();
            assert!(!claimed || step(&mut store, 1000, claim(FIRST)));
            assert!(step(&mut store, 1010, Step::Cancel));
            for late in [claim(SECOND), settle(FIRST), report(FIRST, "late")] {
                assert!(!step(&mut store, 1020, late));
            }
            assert!(!step(&mut store, 1020, Step::Cancel));
            assert_eq!(lease(&store).phase, Phase::Canceled);
        }
    }

    #[test]
    fn only_a_request_that_waits_for_its_answer_gets_a_lease() {
        for ended in ["state=3", "canceled=1", "binding=NULL"] {
            let mut store = waiting();
            let sql = format!("DELETE FROM outbox_leases; UPDATE outbox SET {ended}");
            let opened = store.write(|w| {
                w.write_op(|db| db.batch(&sql))?;
                w.open_lease(ID)
            });
            assert!(!opened.unwrap(), "{ended}");
            assert_eq!(store.read(|s| s.lease(PERSON, ID)).unwrap(), None);
        }
    }

    #[test]
    fn a_space_that_never_had_a_lease_shows_none() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(store.read(|s| s.leases(PERSON)).unwrap(), []);
        assert_eq!(store.read(|s| s.lease(PERSON, ID)).unwrap(), None);
    }

    #[test]
    fn only_a_request_of_the_person_that_has_not_expired_can_change() {
        let mut store = waiting();
        let other = store.write(|w| w.step_lease(SECOND, ID, claim(FIRST), 1000));
        assert!(!other.unwrap());
        assert_eq!(store.read(|s| s.leases(SECOND)).unwrap(), []);
        assert!(!step(&mut store, 9000, claim(FIRST)));
        assert!(step(&mut store, 8999, claim(FIRST)));
    }

    /// The harness and the person can remove a request only after the pattern
    /// has its answer, and then nothing that it said is left in the tables.
    #[test]
    fn a_removed_request_leaves_its_key() {
        let mut store = waiting();
        assert!(step(&mut store, 1000, claim(FIRST)));
        assert!(step(&mut store, 1000, settle(FIRST)));
        assert!(!step(&mut store, 1010, Step::Remove));
        let answer =
            |store: &mut Store, sql: &str| store.write(|w| w.write_op(|db| db.batch(sql))).unwrap();
        answer(
            &mut store,
            "UPDATE outbox SET state=3;
             INSERT INTO outbox_responses SELECT idempotency_key,41,'done',0 FROM outbox;
             INSERT INTO events(ingress,principal,target,batch)
                 SELECT 41,principal,zeroblob(68),1 FROM outbox;",
        );
        let answer_of = |response| Attempt {
            number: 1,
            reservation: Reservation {
                idempotency_key: ID,
                sink_id: [5; 32],
                digest: [6; 32],
                principal: PERSON.0,
                binding: Binding {
                    idempotent: true,
                    response_role: None,
                    plan: None,
                    response_label: Default::default(),
                    instance: [8; 32],
                    handler: 1,
                    owning_row: None,
                },
                reserved_at_ms: 1000,
            },
            egress: Some(Egress {
                response,
                recorded_at_ms: 1005,
                retry: false,
            }),
        };
        let first = answer_of(OutboxResponse::Ok(b"done".to_vec()));
        let bytes = |value: &Egress| rmp_serde::to_vec_named(value).unwrap();
        store
            .write(|w| {
                w.write_op(|db| {
                    db.execute(
                        "INSERT INTO outbox_attempts VALUES(?,1,?)",
                        params![ID, rmp_serde::to_vec_named(&first.reservation).unwrap()],
                    )?;
                    db.execute(
                        "INSERT INTO outbox_egress VALUES(?,1,?)",
                        params![ID, bytes(first.egress.as_ref().unwrap())],
                    )
                })
            })
            .unwrap();
        assert!(!step(&mut store, 1010, Step::Remove));
        answer(&mut store, "UPDATE events SET outcome=x'00'");
        assert!(step(&mut store, 1010, Step::Remove));
        assert_eq!(store.read(|s| s.leases(PERSON)).unwrap(), []);
        let left = store.db().query(
            "SELECT length(payload),instr(response,'done') FROM outbox
             JOIN outbox_responses r ON r.request_id=idempotency_key",
            [],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
        );
        assert_eq!(left.unwrap(), [(0, 0)]);
        // The label stays, and the request does not come back.
        let removed = Lease {
            phase: Phase::Removed,
            label: Some(8),
            ..Lease::default()
        };
        let kept = store.read(|s| s.lease(PERSON, ID)).unwrap();
        assert_eq!(kept, Some(removed.clone()));
        assert_eq!(store.read(|s| s.requesters()).unwrap(), [PERSON]);
        assert_eq!(
            store.read(|s| s.request_leases(PERSON, true)).unwrap(),
            [(ID, removed)]
        );
        assert!(
            store
                .read(|s| s.request_leases(SECOND, true))
                .unwrap()
                .is_empty()
        );
        for late in [claim(SECOND), Step::Remove] {
            assert!(!step(&mut store, 1020, late));
        }
        assert!(!store.write(|w| w.open_lease(ID)).unwrap());

        // The restore journal still has the answer. Both records name one end.
        let kept = outbox::attempt(&store, ID, 1).unwrap().unwrap();
        assert_eq!(
            kept,
            answer_of(OutboxResponse::Error(outbox::Failure::Canceled))
        );
        assert!(kept.agrees(&first) && first.agrees(&kept));
        let other = answer_of(OutboxResponse::Ok(b"other".to_vec()));
        assert!(kept.agrees(&other) && !first.agrees(&other));
    }
}
