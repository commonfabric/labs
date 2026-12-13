//! Materialized member projections and one-plan-at-a-time edits.

use super::*;
use commonfabric_core_exec::members::{
    Interface, Member, Plans, Read, Window as Selection, Work as MemberWork,
};
use commonfabric_core_server::plans;
use commonfabric_core_workloads::mixed;

fn code(n: usize) -> (PlanHash, Vec<u8>) {
    let p = mixed::member(n as u32);
    let hash = commonfabric_core_verify::verify_plan(&p).unwrap().hash();
    (hash, encode_executable(&p).unwrap())
}

struct Collection {
    db: Db,
    interface: Interface,
    board: bool,
}
fn fields(n: i64, title: i64) -> Fields {
    vec![
        text(format!("Title {title:06}")),
        Value::Bool(n % 5 != 0),
        Value::Int(n),
        text(format!("Body {n}")),
    ]
}
fn member(n: i64, hash: PlanHash) -> Member {
    Member {
        instance: id(n),
        plan: hash,
    }
}

fn update<F: FnMut(PlanHash) -> binding::Result<Option<Vec<u8>>>>(
    layout: &Layout,
    w: &Writer<'_>,
    interface: &Interface,
    plans: &mut Plans<F>,
    member: Member,
    data: Fields,
) -> binding::Result<Option<commonfabric_core_exec::members::Refresh>> {
    let n = n_of(member.instance.as_bytes());
    if layout.arm == Rows {
        layout.put(w, 0, n, data.clone())?;
        interface
            .maintain(w, member.instance, member, plans, |p, _, instance, _| {
                Ok(evaluate(p, instance, &data, None))
            })
            .map(Some)
    } else {
        plans.run(member.plan, |p| {
            shape(&layout.plan).bind(&shape(p.executable())).unwrap();
            layout.put(w, 0, n, values(evaluate(p, member.instance, &data, None)))
        })?;
        Ok(None)
    }
}

impl Collection {
    fn new(arm: Arrangement, board: bool, size: usize, count: usize) -> Self {
        let mut db = Db::new(arm, if board { mixed::board() } else { mixed::list() });
        let mut interface =
            Interface::new(id(0), ViewId(0), shape(&db.layout.plan), Shape::default()).unwrap();
        let code = (1..=count).map(code).collect::<BTreeMap<_, _>>();
        assert_eq!(code.len(), count);
        let hashes = code.keys().copied().collect::<Vec<_>>();
        // Seed only code blobs. Creating ten thousand member schemas would
        // turn this into a measurement of ten thousand independent tables.
        db.park();
        {
            let mut catalog = rusqlite::Connection::open(db.dir.path().join("space")).unwrap();
            let tx = catalog.transaction().unwrap();
            for (hash, bytes) in &code {
                tx.prepare_cached("INSERT INTO plans(hash,executable) VALUES(?,?)")
                    .unwrap()
                    .execute(rusqlite::params![hash.0, bytes])
                    .unwrap();
            }
            tx.commit().unwrap();
        }
        db.reopen();
        let mut plans = plans::open(db.store(), count).unwrap();
        // Distinct lineages can dirty a separate index page per member.
        // Keep seed transactions within the store's 512-frame WAL budget.
        const SEED_BATCH: usize = 128;
        for start in (1..=size).step_by(SEED_BATCH) {
            let changes = db.write(|l, w| {
                let mut changes = vec![];
                for i in start..=(start + SEED_BATCH - 1).min(size) {
                    let n = i as i64;
                    let hash = hashes[i % count];
                    w.create_instance(
                        commonfabric_core_store::instances::Instance {
                            id: id(n),
                            owner: None,
                            plan: hash,
                            lineage: plans.load(hash)?.verified().executable().header.lineage,
                        },
                        &Default::default(),
                    )?;
                    if let Some(refresh) = update(
                        l,
                        w,
                        &interface,
                        &mut plans,
                        member(n, hashes[i % count]),
                        fields(n, n),
                    )? {
                        changes.push(refresh)
                    }
                }
                Ok(changes)
            });
            for change in changes {
                interface.publish(change)
            }
        }
        assert_eq!(
            (plans.work.plans_loaded, plans.work.plan_evals),
            (count, size)
        );
        assert_eq!(
            db.read(&mut Sample::default(), |l, s, _| l.scan(s, 0).len()),
            size
        );
        db.store().take_work();
        Self {
            db,
            interface,
            board,
        }
    }

    fn list(&self, m: &mut Sample, cold: bool) -> Vec<Fields> {
        let order = if self.board { 0 } else { 2 };
        let read = |l: &Layout, s: &Snapshot<'_>, m: &mut Sample| {
            let mut labels = LabelDictionary::new();
            let public = labels.public();
            let viewer = clearance("ada");
            assert!(m.authorize("ada", 0, labels.can_access_id(&viewer, &public).unwrap()));
            if l.arm == Documents {
                let mut rows = l.scan(s, 0);
                rows.retain(|(_, v)| {
                    labels.can_access_id(&viewer, &public).unwrap() && v[1] == Value::Bool(true)
                });
                rows.sort_unstable_by(|a, b| {
                    if self.board {
                        let (Value::Text(a), Value::Text(b)) = (&a.1[0], &b.1[0]) else {
                            panic!()
                        };
                        a.cmp(b)
                    } else {
                        int(&b.1[2]).cmp(&int(&a.1[2]))
                    }
                });
                return rows.into_iter().take(50).map(|(_, v)| v).collect();
            }
            let mut work = MemberWork::default();
            let mut access = Read {
                classes: &[(0, public)].into(),
                clearance: &viewer,
                labels: &mut labels,
                mode: RowSetMode::Strict,
                audit: &mut |_| panic!(),
            };
            let rows = self
                .interface
                .window(
                    s,
                    &mut access,
                    &Selection {
                        order: FieldId(order),
                        descending: !self.board,
                        predicates: [FieldId(1)].into(),
                        limit: 50,
                    },
                    &mut work,
                    |v| v[&FieldId(1)].as_ref().unwrap().value == Value::Bool(true),
                )
                .unwrap();
            let mut loader = Plans::new(1, |hash| s.plan_bytes(hash));
            let titles =
                self.interface
                    .select(&rows, FieldId(0), &mut access, &mut loader, |_, _, _| {
                        panic!("Title left the interface")
                    });
            for (r, t) in rows.iter().zip(titles) {
                assert_eq!(r.fields[&FieldId(0)].as_ref().unwrap(), &t.unwrap())
            }
            m.loads += loader.work.plans_loaded;
            m.evals += loader.work.plan_evals;
            m.loads += work.plans_loaded;
            m.evals += work.plan_evals;
            assert!(work.rows_read <= 64);
            rows.into_iter()
                .map(|r| r.fields.into_values().map(|v| v.unwrap().value).collect())
                .collect()
        };
        if cold {
            self.db.cold(m, read)
        } else {
            self.db.read(m, read)
        }
    }
    fn edit(&mut self, m: &mut Sample, new_title: i64) -> Fields {
        let mut plans = plans::open(self.db.store(), 1).unwrap();
        m.event("edit", new_title);
        let target = member(
            1,
            self.db
                .read(m, |_, s, _| s.instance(id(1)).unwrap().unwrap().plan),
        );
        let (result, refresh) = self.db.write(|l, w| {
            let mut data = l.unpack(w.get(l.key(0), target.instance.as_bytes())?.unwrap());
            data[0] = text(format!("Title {new_title:06}"));
            let refresh = update(l, w, &self.interface, &mut plans, target, data.clone())?;
            Ok((data, refresh))
        });
        if let Some(refresh) = refresh {
            self.interface.publish(refresh)
        }
        m.add(self.db.store().take_work());
        m.loads = plans.work.plans_loaded;
        m.evals = plans.work.plan_evals;
        assert_eq!((m.loads, m.evals), (1, 1));
        result
    }
}

fn measure(board: bool, size: usize, count: usize, samples: usize) {
    let mut series = Series::new(if board { "board" } else { "list" }, size, count);
    let mut pair = [Rows, Documents].map(|a| Collection::new(a, board, size, count));
    for i in 0..samples {
        align_wals(pair.each_mut().map(|c| &mut c.db));
        series.pair(&mut pair, "edit", |c, m| {
            c.edit(m, if i % 2 == 0 { size as i64 + 1 } else { 1 })
        });
        series.pair(&mut pair, "window", |c, m| c.list(m, false));
    }
    for c in &mut pair {
        c.db.park();
    }
    for _ in 0..samples {
        series.pair(&mut pair, "wake", |c, m| c.list(m, true));
    }
    for c in &mut pair {
        c.db.reopen();
    }
    for i in 0..samples {
        let (hash, bytes) = code(size + i + 1);
        let mut hot = [0, 1].map(|_| {
            let mut cache = Plans::new(1, |_| Ok(Some(bytes.clone())));
            cache.load(hash).unwrap();
            cache.work = MemberWork::default();
            cache
        });
        let n = size as i64 + 1;
        align_wals(pair.each_mut().map(|c| &mut c.db));
        series.pair(&mut pair, "add", |c, m| {
            let cache = &mut hot[usize::from(c.db.layout.arm == Documents)];
            m.event("add", n);
            let result = fields(n, n);
            let refresh = c.db.write(|l, w| {
                assert!(!w.has_plan(hash)?);
                w.create_instance(
                    commonfabric_core_store::instances::Instance {
                        id: id(n),
                        owner: Some(id(0)),
                        plan: hash,
                        lineage: cache.load(hash)?.verified().executable().header.lineage,
                    },
                    &Default::default(),
                )?;
                update(l, w, &c.interface, cache, member(n, hash), result.clone())
            });
            if let Some(refresh) = refresh {
                c.interface.publish(refresh)
            }
            m.add(c.db.store().take_work());
            m.loads = cache.work.plans_loaded;
            m.evals = cache.work.plan_evals;
            result
        });
        for c in &mut pair {
            let refresh = c.db.write(|l, w| {
                w.remove_owned(id(0))?;
                assert!(w.delete(l.key(0), id(n).as_bytes())?);
                if l.arm == Rows {
                    c.interface.remove(w, id(n)).map(Some)
                } else {
                    Ok(None)
                }
            });
            if let Some(refresh) = refresh {
                c.interface.publish(refresh)
            }
            c.db.store().take_work();
        }
    }
    series.print();
}
pub fn run(samples: usize) {
    let mut verification = Series::new("mixed", 10000, 10000);
    for i in 0..samples {
        let plan = mixed::member((20000 + i) as u32);
        let mut bytes = [
            encode_executable(&plan).unwrap(),
            encode_executable(&plan).unwrap(),
        ];
        let hash = executable_hash(&plan).unwrap();
        verification.pair(&mut bytes, "verify_unseen", |encoded, _| {
            commonfabric_core_verify::InstalledPlan::install(encoded, hash)
                .unwrap()
                .verified()
                .hash()
        });
    }
    verification.print();
    std::thread::scope(|scope| {
        for board in [true, false] {
            for size in [1000, 10000] {
                scope.spawn(move || {
                    for count in [1, 10, 100, size] {
                        measure(board, size, count, samples);
                    }
                });
            }
        }
    });
}

#[test]
fn ten_thousand_member_plans_need_no_code_to_list_and_one_to_edit() {
    let _probe = io_probe_lock();
    let mut c = Collection::new(Rows, true, 10000, 10000);
    let all = c.db.read(&mut Sample::default(), |l, s, _| l.scan(s, 0));
    let expected = recompute(
        &c.db.layout.plan,
        1,
        &all,
        vec![Value::Bool(true), Value::Int(50)],
    );
    for cold in [false, true] {
        if cold {
            c.db.park()
        }
        let mut m = Sample::default();
        m.begin();
        let results = c.list(&mut m, cold);
        assert_eq!(results.len(), 50);
        assert_eq!(results, expected);
        assert_eq!(results[0], fields(1, 1));
        assert_eq!((m.loads, m.evals), (0, 0));
    }
    c.db.reopen();
    c.edit(&mut Sample::default(), 20000);
    assert_eq!(c.list(&mut Sample::default(), false)[0], fields(2, 2));
}
