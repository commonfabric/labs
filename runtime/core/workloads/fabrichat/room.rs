//! Ordered conversation, thread and private occurrence state.

use super::*;
use Value::{Bool, Int};
use commonfabric_core_exec::{
    instances::State,
    members::Plans,
    pattern_refs::{self, Access, Application, PerRowRef, Site},
};
use commonfabric_core_ir::partition::Partition;
use commonfabric_core_store::instances::Labeled;
use commonfabric_core_workloads::fabrichat;

fn labeled(value: Value) -> Labeled {
    Labeled { value, label: 0 }
}
fn private(site: u8) -> State {
    let plan = if site == 2 {
        fabrichat::thread_composer()
    } else {
        fabrichat::message_row()
    };
    State {
        lineage: plan.header.lineage,
        site: SiteId([site; 32]),
        default: labeled(if site == 2 {
            text("")
        } else {
            Value::Record([(0, Bool(false)), (1, Bool(false)), (2, text(""))].into())
        }),
    }
}
fn partition(actor: &str) -> Partition<'_> {
    Partition::User {
        space: "room",
        actor,
    }
}

struct SessionView<'a> {
    user: &'a str,
    count: usize,
    thread: Option<i64>,
}
impl<'a> SessionView<'a> {
    fn new(user: &'a str) -> Self {
        Self {
            user,
            count: 30,
            thread: None,
        }
    }
    fn earlier(&mut self) {
        self.count = (self.count + 30).min(100)
    }
}

#[derive(Debug, Eq, PartialEq)]
struct Screen {
    title: Option<Value>,
    messages: Vec<Fields>,
    private: Vec<Value>,
    draft: Option<Value>,
    tallies: Vec<Vec<(Value, usize, bool)>>,
    quotes: Vec<Option<Value>>,
}
fn render_rich(s: &Snapshot<'_>, m: &mut Sample, row: &mut Fields, user: &str) {
    let slot = int(&row[7]);
    if slot == 0 {
        return;
    }
    let mut plans = Plans::new(1, |h| s.plan_bytes(h));
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let clearance = clearance(user);
    let mut site = Site::new(
        SiteId([7; 32]),
        Default::default(),
        Some((ViewId(0), shape(&fabrichat::rich_body()))),
    );
    let mut op = PerRowRef {
        site: &mut site,
        partition: partition(user),
        default: labeled(text("")),
        fallback: Some(labeled(text("Attachment unavailable"))),
    };
    let projected = op
        .apply(
            s,
            &mut plans,
            &mut Access {
                viewer: &clearance,
                classes: &[(0, public.clone())].into(),
                requirements: &BTreeMap::new(),
                actor: &public,
                floor: &clearance,
                labels: &mut labels,
                destination: 0,
            },
            &[(
                id(int(&row[0])),
                Application {
                    slot,
                    location: 0,
                    supplied: Default::default(),
                },
            )],
            |_| Ok(Shape::default()),
            |p, _, group| {
                Ok(group
                    .iter()
                    .map(|a| {
                        labeled(
                            values(evaluate(p, a.owner.row, &vec![row[2].clone()], None)).remove(0),
                        )
                    })
                    .collect())
            },
        )
        .unwrap();
    row[2] = projected[0].value.value.clone();
    m.loads += plans.work.plans_loaded;
    m.evals += plans.work.plan_evals;
}

fn screen(l: &Layout, s: &Snapshot<'_>, m: &mut Sample, v: &SessionView) -> Screen {
    let mut labels = LabelDictionary::new();
    assert!(
        m.authorize(
            v.user,
            0,
            labels
                .can_access_id(&clearance(v.user), &labels.public())
                .unwrap()
        )
    );
    let root = v.thread;
    let mut messages = l.window(
        s,
        0,
        u32::from(root.is_some()),
        &[root.map_or(Bool(true), Int)],
        true,
        v.count,
    );
    if let Some(n) = root {
        let row = l.get(s, 0, n).expect("Unknown thread");
        assert_eq!(row[4], Int(0));
        messages.push(row);
    }
    messages.reverse();
    let owners = messages
        .iter()
        .map(|row| id(int(&row[0])))
        .collect::<Vec<_>>();
    let state = private(if root.is_some() { 1 } else { 0 })
        .window(s, partition(v.user), &owners)
        .unwrap()
        .into_iter()
        .map(|v| v.value)
        .collect::<Vec<_>>();
    let draft = root.map(|n| {
        private(2)
            .window(s, partition(v.user), &[id(n)])
            .unwrap()
            .remove(0)
            .value
    });
    let title = root.and_then(|n| l.get(s, 1, n).map(|r| r[1].clone()));
    let mut quotes = vec![];
    let mut tallies = vec![];
    for (row, local) in messages.iter_mut().zip(&state) {
        render_rich(s, m, row, v.user);
        let Value::Record(r) = local else { panic!() };
        quotes.push(
            (r[&0] == Bool(true) && row[5] != Int(0))
                .then(|| l.get(s, 0, int(&row[5])).unwrap()[2].clone()),
        );
        let mut tally: Vec<(Value, usize, bool)> = vec![];
        for reaction in l.window(s, 2, 0, &[row[0].clone()], false, u32::MAX as usize) {
            let mine = reaction[1] == text(v.user);
            if let Some(item) = tally.iter_mut().find(|t| t.0 == reaction[2]) {
                item.1 += 1;
                item.2 |= mine;
            } else {
                tally.push((reaction[2].clone(), 1, mine))
            }
        }
        tallies.push(tally);
    }
    Screen {
        messages,
        private: state,
        title,
        draft,
        tallies,
        quotes,
    }
}

fn message(n: i64, root: i64, main: bool, quote: i64, slot: i64) -> Fields {
    vec![
        Int(n),
        text("ada"),
        text(format!("Message {n}")),
        Bool(main),
        Int(root),
        Int(quote),
        Int(0),
        Int(slot),
    ]
}
fn send(l: &Layout, w: &Writer<'_>, p: &VerifiedPlan<'_>, data: Fields) -> binding::Result<()> {
    let n = int(&data[0]);
    let root = int(&data[4]);
    if root != 0 {
        let mut parent = l.unpack(w.get(l.key(0), id(root).as_bytes())?.unwrap());
        assert_eq!(parent[4], Int(0));
        parent[6] = Int(int(&parent[6]) + 1);
        l.put(w, 0, root, parent)?;
    }
    l.put(
        w,
        0,
        n,
        values(evaluate(p, id(n), &data, Some(HandlerId(0)))),
    )
}
fn seed(arm: Arrangement, size: i64, installed: bool) -> Db {
    let mut db = Db::new(arm, fabrichat::plan());
    let rich = fabrichat::rich_body();
    for plan in [fabrichat::message_row(), fabrichat::thread_composer()] {
        db.writer().install_plan(&plan).unwrap();
    }
    if installed {
        db.writer().install_plan(&rich).unwrap();
    }
    let reference = pattern_refs::pattern(
        id(1),
        &commonfabric_core_verify::verify_plan(&rich).unwrap(),
    )
    .unwrap()
    .reference();
    let root = size - 4;
    let slot = db.write(|l, w| {
        l.put(w, 1, root, vec![Int(root), text("Plans")])?;
        for (i, user) in ["ada", "bea", "ada"].into_iter().enumerate() {
            l.put(
                w,
                2,
                i as i64,
                vec![
                    Int(root),
                    text(user),
                    text(if i == 2 { "heart" } else { "wave" }),
                ],
            )?;
        }
        w.intern_pattern(&reference)
    });
    let plan = fabrichat::plan();
    let p = commonfabric_core_verify::verify_plan(&plan).unwrap();
    for start in (1..=size).step_by(500) {
        db.write(|l, w| {
            for n in start..=(start + 499).min(size) {
                let data = match size - n {
                    0 => message(n, 0, true, 0, slot),
                    1 => message(n, 0, true, root, 0),
                    2 => message(n, root, true, 0, 0),
                    3 => message(n, root, false, 0, 0),
                    _ => message(n, 0, true, 0, 0),
                };
                send(l, w, &p, data)?;
            }
            Ok(())
        });
    }
    assert_eq!(
        db.read(&mut Sample::default(), |l, s, _| l.scan(s, 0).len()),
        size as usize
    );
    db.store().take_work();
    db
}
fn change(db: &mut Db, actor: &str, n: i64, site: u8, edit: impl FnOnce(&mut Value)) {
    db.write(|_, w| {
        private(site).handle(w, partition(actor), id(n), |_, old| {
            let mut v = old.clone();
            edit(&mut v.value);
            Ok(v)
        })
    });
}
fn expand(db: &mut Db, n: i64) {
    change(db, "ada", n, 0, |v| {
        let Value::Record(fields) = v else { panic!() };
        fields.insert(0, Bool(fields[&0] != Bool(true)));
    })
}
fn open(db: &Db, m: &mut Sample, v: &SessionView) -> Screen {
    db.read(m, |l, s, m| screen(l, s, m, v))
}
fn post(db: &mut Db, m: &mut Sample, n: i64, p: &VerifiedPlan<'_>) -> Screen {
    m.event("send", n);
    db.write(|l, w| send(l, w, p, message(n, 0, true, 0, 0)));
    m.add(db.store().take_work());
    open(db, m, &SessionView::new("ada"))
}

pub fn run(samples: usize) {
    for size in [30, 120, 10000] {
        let mut arms = [Rows, Documents].map(|arm| seed(arm, size, true));
        let mut series = Series::new("fabrichat", size as usize, 1);
        let plan = fabrichat::plan();
        let p = commonfabric_core_verify::verify_plan(&plan).unwrap();
        for db in &mut arms {
            db.park()
        }
        for _ in 0..samples {
            series.pair(&mut arms, "cold_open", |db, m| {
                db.cold(m, |l, s, m| screen(l, s, m, &SessionView::new("ada")))
            });
        }
        for db in &mut arms {
            db.reopen()
        }
        for _ in 0..samples {
            align_wals(arms.each_mut());
            series.pair(&mut arms, "send", |db, m| post(db, m, size + 1, &p));
            for db in &mut arms {
                db.write(|l, w| w.delete(l.key(0), id(size + 1).as_bytes()));
                db.store().take_work();
            }
            series.pair(&mut arms, "expand_quote", |db, m| {
                m.event("expand", size - 1);
                expand(db, size - 1);
                m.add(db.store().take_work());
                open(db, m, &SessionView::new("ada"))
            });
            for db in &mut arms {
                expand(db, size - 1);
                db.store().take_work();
            }
            series.pair(&mut arms, "open_thread", |db, m| {
                let mut v = SessionView::new("ada");
                v.thread = Some(size - 4);
                open(db, m, &v)
            });
            series.pair(&mut arms, "show_earlier", |db, m| {
                let mut v = SessionView::new("ada");
                v.earlier();
                open(db, m, &v)
            });
        }
        series.print()
    }
}

#[test]
fn room_open_and_send_read_the_same_number_of_rows_at_scale() {
    let _probe = io_probe_lock();
    let counts = [120, 10000].map(|n| {
        let mut db = seed(Rows, n, true);
        db.park();
        let mut a = Sample::default();
        a.begin();
        let first = db.cold(&mut a, |l, s, m| screen(l, s, m, &SessionView::new("ada")));
        assert_eq!(first.messages.len(), 30);
        db.reopen();
        let mut b = Sample::default();
        let plan = fabrichat::plan();
        let after = post(
            &mut db,
            &mut b,
            n + 1,
            &commonfabric_core_verify::verify_plan(&plan).unwrap(),
        );
        assert_eq!(after.messages.last().unwrap()[0], Int(n + 1));
        (a.w.rows_read, b.w.rows_read)
    });
    assert_eq!(counts[0], counts[1]);
}

#[test]
fn t_view_1_recompute_windows_counts_tallies_and_partitioned_state() {
    let _probe = io_probe_lock();
    let mut db = seed(Rows, 120, true);
    let mut ada = SessionView::new("ada");
    let mut bea = SessionView::new("bea");
    expand(&mut db, 119);
    change(&mut db, "ada", 119, 0, |v| {
        let Value::Record(fields) = v else { panic!() };
        fields.insert(1, Bool(true));
        fields.insert(2, text("editing"));
    });
    change(&mut db, "ada", 116, 2, |v| *v = text("thread draft"));
    let all = db.read(&mut Sample::default(), |l, s, _| l.scan(s, 0));
    for count in [30, 60, 90, 100, 100] {
        assert_eq!(ada.count, count);
        for v in [&mut ada, &mut bea] {
            for root in [None, Some(116)] {
                v.thread = root;
                let screen = open(&db, &mut Sample::default(), v);
                let mut expected = all
                    .iter()
                    .filter(|(_, r)| root.map_or(r[3] == Bool(true), |n| r[4] == Int(n)))
                    .rev()
                    .take(v.count)
                    .map(|(_, r)| r.clone())
                    .collect::<Vec<_>>();
                if let Some(n) = root {
                    expected.push(all[(n - 1) as usize].1.clone())
                }
                expected.reverse();
                assert_eq!(screen.messages, expected);
                let mut query = recompute(
                    &db.layout.plan,
                    if root.is_some() { 6 } else { 5 },
                    &all,
                    vec![root.map_or(Bool(true), Int), Int(v.count as i64)],
                );
                if let Some(n) = root {
                    query.push(all[(n - 1) as usize].1.clone())
                }
                query.reverse();
                assert_eq!(query, screen.messages);
                for (i, row) in expected.iter().enumerate() {
                    let replies = all.iter().filter(|(_, r)| r[4] == row[0]).count();
                    assert_eq!(row[6], Int(replies as i64));
                    let changed = v.user == "ada" && row[0] == Int(119) && root.is_none();
                    assert_eq!(screen.quotes[i], changed.then(|| text("Message 116")));
                    let Value::Record(local) = &screen.private[i] else {
                        panic!()
                    };
                    assert_eq!(local[&0], Bool(changed));
                    assert_eq!(local[&1], Bool(changed));
                    assert_eq!(local[&2], text(if changed { "editing" } else { "" }));
                    let expected = if row[0] == Int(116) {
                        vec![(text("wave"), 2, true), (text("heart"), 1, v.user == "ada")]
                    } else {
                        vec![]
                    };
                    assert_eq!(screen.tallies[i], expected);
                }
                assert_eq!(screen.title, root.map(|_| text("Plans")));
                assert_eq!(
                    screen.draft,
                    root.map(|_| text(if v.user == "ada" { "thread draft" } else { "" }))
                );
            }
        }
        ada.earlier();
        assert_eq!(bea.count, 30);
    }
}
#[test]
fn missing_member_uses_only_the_declared_fallback() {
    let _probe = io_probe_lock();
    for installed in [true, false] {
        let db = seed(Rows, 30, installed);
        let mut m = Sample::default();
        let view = open(&db, &mut m, &SessionView::new("ada"));
        assert_eq!(
            view.messages.last().unwrap()[2],
            text(if installed {
                "Message 30"
            } else {
                "Attachment unavailable"
            })
        );
        assert_eq!(m.evals, usize::from(installed));
    }
}
