//! Paired actions using the M3 cast and tally and M4 Topics filing handler.

use super::*;
use commonfabric_core_workloads::topics;
#[path = "../../lunch_poll/tests/plan.rs"]
mod plan;

#[allow(dead_code)]
mod poll {
    use super::{Arrangement, Db, Documents, Sample};
    use commonfabric_core_exec::runtime as engine;
    use commonfabric_core_store::binding;
    include!("../../lunch_poll/tests/reference.rs");

    fn run(
        machine: &mut Interpreter,
        handler: HandlerId,
        arguments: Vec<Datum>,
        ingress: u64,
    ) -> Result<Run, SubjectError> {
        let verified = commonfabric_core_verify::verify_plan(machine.plan).map_err(backend)?;
        let Value::Principal(actor) = &*machine.world.context[&ContextValue::Principal].value
        else {
            unreachable!()
        };
        let session = commonfabric_core_exec::cfc::Session::authenticated(
            actor.clone(),
            machine.labels.public(),
            machine.clearance.clone(),
            vec![],
            vec![],
            0,
        );
        commonfabric_core_exec::eval::Evaluator::new(
            &verified,
            &machine.world,
            &session,
            &identity(),
            &BTreeMap::new(),
            &BTreeMap::new(),
        )
        .trace_handler(handler, arguments, ingress, &mut machine.labels, BUDGET)
        .map_err(backend)
    }

    fn put(
        arm: Arrangement,
        w: &binding::Writer<'_>,
        key: RelationKey,
        mut row: Row,
    ) -> binding::Result<()> {
        if arm == Documents {
            let encoded = serde_json::to_vec(&(&row.fields, &row.field_labels)).unwrap();
            row.fields = [(0, Stored::Bytes(encoded))].into();
            row.field_labels.clear();
            row.visibility.retain(|k, _| *k == Index::Owner);
        }
        w.upsert(key, &row)
    }
    pub fn setup(arm: Arrangement) -> Db {
        let mut db = Db::new(arm, executable(10));
        db.write(|l, w| {
            for n in 1..=10 {
                let v = Viewer(n);
                put(
                    arm,
                    w,
                    l.key(PROFILES.0),
                    row(
                        profile_id(v),
                        v,
                        0,
                        [
                            (VOTER, Stored::Int(n.into())),
                            (JOINED, Stored::Bool(true)),
                            (SECRET, Stored::Int(0)),
                            (GRANT_VERSION, Stored::Int(0)),
                        ],
                    ),
                )?;
                put(
                    arm,
                    w,
                    l.key(OPTIONS.0),
                    option_row(OptionId(n), &format!("Lunch {n}"), Viewer(1), 0),
                )?;
            }
            put(
                arm,
                w,
                l.key(CONTROL.0),
                row(
                    fixture_id(CONTROL, 0),
                    Viewer(1),
                    0,
                    [(HOST, Stored::Int(1)), (DAY, Stored::Int(0))],
                ),
            )
        });
        db
    }
    pub fn vote(db: &mut Db, m: &mut Sample, recast: bool) -> View {
        let (mut snapshot, labels) = db.read(m, |l, s, _| {
            let mut rows = BTreeMap::new();
            for rel in RELATIONS {
                for mut row in s.scan_relation(l.key(rel.0)).unwrap() {
                    if l.arm == Documents {
                        let Stored::Bytes(data) = &row.fields[&0] else {
                            panic!()
                        };
                        (row.fields, row.field_labels) = serde_json::from_slice(data).unwrap();
                        for (&field, value) in &row.fields {
                            if matches!(value, Stored::Ref(_)) {
                                row.visibility.insert(Index::Inverse(field), 0);
                            }
                        }
                    }
                    rows.insert((rel, row.id), row);
                }
            }
            (Snapshot { rows }, LabelStore::load(s).unwrap())
        });
        let request = Request::new(
            Viewer(1),
            if recast { 2 } else { 1 },
            Action::Cast(OptionId(1), if recast { Color::Red } else { Color::Green }),
        );
        m.event("vote", request.at);
        let (receipt, writes) = execute(
            &db.layout.plan,
            &labels,
            0,
            &snapshot,
            &request,
            request.at as u64,
            &mut vec![],
        )
        .unwrap();
        assert!(m.authorize("voter-1", 1, receipt.outcome == Outcome::Accepted));
        assert_eq!(writes.upserts.len(), 1);
        assert!(writes.deletes.is_empty());
        db.write(|l, w| {
            for (key, row) in writes.upserts {
                snapshot.rows.insert((key.relation, row.id), row.clone());
                put(l.arm, w, key, row)?;
            }
            Ok(())
        });
        m.add(db.store().take_work());
        let view = evaluate_tally(
            &db.layout.plan,
            &snapshot,
            &labels,
            snapshot.clearance(&labels, Viewer(1), 2),
            0,
        )
        .unwrap();
        assert_eq!(view.tally.len(), 10);
        let tally = &view
            .tally
            .iter()
            .find(|t| t.value.option == OptionId(1))
            .unwrap()
            .value;
        assert_eq!(
            (tally.green, tally.red),
            if recast { (0, 1) } else { (1, 0) }
        );
        view
    }
    pub fn reset(db: &mut Db) {
        let vote = db.read(&mut Sample::default(), |l, s, _| {
            s.scan_relation(l.key(VOTES.0)).unwrap()[0].id
        });
        db.write(|l, w| w.delete(l.key(VOTES.0), &vote));
    }
}

pub(super) fn file(p: &VerifiedPlan<'_>, n: i64) -> Fields {
    use commonfabric_core_exec::Reference;
    use topics::*;
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let session = Session::authenticated(
        "ada".into(),
        public.clone(),
        clearance("ada"),
        vec![],
        vec![],
        n,
    );
    let mut world = World::default();
    let policy = || WritePolicy {
        ceiling: public.clone(),
        integrity: None,
    };
    for rel in [TOPICS, COUNTERS] {
        world.existence.insert(rel, public.clone());
        world
            .destinations
            .insert(Destination::Membership(rel), policy());
        for &field in p.executable().relations[&rel].fields.keys() {
            world.field_labels.insert((rel, field), public.clone());
            world
                .destinations
                .insert(Destination::Field(rel, field), policy());
        }
    }
    let key = RowKey {
        relation: COUNTERS,
        id: id(0),
    };
    let datum = |v| Datum::new(v, public.clone());
    world.rows.insert(
        key.clone(),
        commonfabric_core_exec::Row {
            existence: public.clone(),
            fields: [LAST_NUMBER, FILED_COUNT]
                .map(|k| (k, datum(Scalar::Int(n - 1))))
                .into(),
        },
    );
    let arg = datum(Scalar::Record(
        [
            (0, datum(Scalar::Reference(Reference::Row(key)))),
            (1, datum(Scalar::Text(format!("Topic {n}").as_str().into()))),
            (2, datum(Scalar::Text("Weather".into()))),
        ]
        .into(),
    ));
    let run = Evaluator::new(
        p,
        &world,
        &session,
        &SpaceIdentity::new(&[1; 32]),
        &Default::default(),
        &Default::default(),
    )
    .handler(FILE, vec![arg], n as u64, &mut labels, 100000)
    .unwrap();
    let row = run
        .into_iter()
        .find_map(|step| match step.change {
            Change::Create(_, row) => Some(row),
            _ => None,
        })
        .unwrap();
    row.fields
        .iter()
        .map(|(f, v)| {
            commonfabric_core_exec::client::encode_field(
                p.executable(),
                p.executable().relations[&TOPICS].fields[f].ty.ty,
                v,
            )
            .unwrap()
        })
        .collect()
}

fn activity(l: &Layout, s: &Snapshot<'_>, limit: usize) -> Vec<Fields> {
    if l.arm == Rows {
        return l.window(s, 0, topics::ACTIVITY_INDEX.0, &[], false, limit);
    }
    let mut rows = l.scan(s, 0);
    rows.sort_unstable_by_key(|(id, r)| (std::cmp::Reverse(int(&r[4])), *id));
    rows.into_iter().take(limit).map(|(_, row)| row).collect()
}
fn topic_pair(size: usize, samples: usize) {
    let plan = topics::plan();
    let p = commonfabric_core_verify::verify_plan(&plan).unwrap();
    let mut arms = [Rows, Documents].map(|a| Db::new(a, topics::plan()));
    for start in (1..=size).step_by(200) {
        let rows = (start..=(start + 199).min(size))
            .map(|i| file(&p, i as i64))
            .collect::<Vec<_>>();
        for db in &mut arms {
            db.write(|l, w| {
                for row in &rows {
                    l.put(w, 0, int(&row[0]), row.clone())?;
                }
                Ok(())
            });
        }
    }
    let mut series = Series::new("topics", size, 1);
    for db in &mut arms {
        assert_eq!(
            db.read(&mut Sample::default(), |l, s, _| l.scan(s, 0).len()),
            size
        );
        db.park();
    }
    for _ in 0..samples {
        series.pair(&mut arms, "wake", |db, m| {
            db.cold(m, |l, s, _| activity(l, s, 50))
        });
    }
    for db in &mut arms {
        db.reopen();
    }
    for _ in 0..samples {
        align_wals(arms.each_mut());
        let next = size as i64 + 1;
        series.pair(&mut arms, "create", |db, m| {
            m.event("file", next);
            let data = file(&p, next);
            db.write(|l, w| l.put(w, 0, next, data.clone()));
            m.add(db.store().take_work());
            data
        });
        for (name, count) in [("window", 50), ("summary", 200)] {
            let result = series.pair(&mut arms, name, |db, m| {
                db.read(m, |l, s, _| activity(l, s, count))
            });
            assert_eq!(result[0][0][0], Value::Int(next));
        }
        for db in &mut arms {
            db.write(|l, w| w.delete(l.key(0), id(next).as_bytes()));
        }
    }
    series.print();
}

pub fn run(samples: usize) {
    let mut pair = [Rows, Documents].map(poll::setup);
    let mut series = Series::new("lunch_poll", 10, 1);
    for _ in 0..samples {
        align_wals(pair.each_mut());
        series.pair(&mut pair, "cast", |db, m| poll::vote(db, m, false));
        series.pair(&mut pair, "recast", |db, m| poll::vote(db, m, true));
        for db in &mut pair {
            poll::reset(db)
        }
    }
    series.print();
    for size in [100, 1000, 10000] {
        topic_pair(size, samples);
    }
}
