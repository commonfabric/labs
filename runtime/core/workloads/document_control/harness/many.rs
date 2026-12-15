//! Same-server reads and durable handoffs, with no network or client.

use super::*;
use commonfabric_core_kernel::{FactoredLabel, Label};
use commonfabric_core_store::{
    events::{Admission, EventTarget, PrincipalId},
    labels::{Grant, LabelStore},
    log::EventOutcome,
    sequencer::{BatchOptions, EventOverlay, OverlayView, QueuedEvent},
    two_commit::{Handoff, Space, Ticket},
};
use commonfabric_core_workloads::home;
use std::sync::mpsc;

const ADA: [u8; 32] = [1; 32];
const LINK: [u8; 32] = [8; 32];

fn space(arm: Arrangement, n: i64) -> Db {
    let mut db = Db::new(arm, home::directory());
    LabelStore::open(db.store())
        .unwrap()
        .write(db.writer(), |tx| {
            tx.intern_class(Label::default())?;
            tx.record_grant(Grant {
                id: ADA,
                resource: LINK,
                grantee: Atom::User("ada".into()),
                kind: "read".into(),
                deadline: None,
            })?;
            Ok(())
        })
        .unwrap();
    db.write(|l, w| {
        for i in 0..10 {
            l.put(
                w,
                0,
                i,
                vec![
                    Value::Int(n + i),
                    text(format!("Room {}", n + i)),
                    text("Summary"),
                ],
            )?;
        }
        Ok(())
    });
    db
}

fn summary(l: &Layout, s: &Snapshot<'_>, n: i64) -> Fields {
    let labels = LabelStore::load(s).unwrap();
    let grant = labels.grant(&ADA).unwrap();
    assert_eq!(
        (
            &grant.grantee,
            grant.resource,
            grant.kind.as_str(),
            grant.deadline
        ),
        (&Atom::User("ada".into()), LINK, "read", None)
    );
    let mut classes = LabelDictionary::new();
    assert!(
        classes
            .can_access_id(&clearance("ada"), &classes.public())
            .unwrap()
    );
    let mut result = l.window(s, 0, 0, &[Value::Int(n)], false, 1).pop().unwrap();
    let row = s.get(l.key(0), id(0).as_bytes()).unwrap().unwrap();
    assert_eq!(l.unpack(row.clone()), result);
    result.push(Value::Int(row.labels.existence.into()));
    result
}

struct Worker {
    start: mpsc::Sender<bool>,
    reply: mpsc::Receiver<(Fields, Work)>,
    ready: mpsc::Receiver<()>,
}

fn parallel(size: usize, samples: usize) {
    std::thread::scope(|scope| {
        let mut pair = [Rows, Documents].map(|arm| {
            (1..=size)
                .map(|i| {
                    let (start, commands) = mpsc::channel();
                    let (results, reply) = mpsc::channel();
                    let (signal, ready) = mpsc::channel();
                    scope.spawn(move || {
                        let n = i as i64;
                        let mut db = space(arm, n);
                        db.park();
                        let mut lifecycle =
                            SpaceLifecycle::new(ParkedSpace::new(db.dir.path().join("space")));
                        signal.send(()).unwrap();
                        while let Ok(park) = commands.recv() {
                            let live = lifecycle.open_for_read(0, |_| Ok(())).unwrap();
                            let mut m = Sample::default();
                            m.add(live.take_work());
                            let (row, w) = live.read(|s| Ok(summary(&db.layout, s, n))).unwrap();
                            m.add(w);
                            results.send((row, m.w)).unwrap();
                            if park {
                                lifecycle.park(&Default::default(), |_| Ok(())).unwrap();
                            }
                            signal.send(()).unwrap();
                        }
                    });
                    Worker {
                        start,
                        reply,
                        ready,
                    }
                })
                .collect::<Vec<_>>()
        });
        let mut series = Series::new("many", size, 1);
        for park in [true, false] {
            for round in 0..samples + usize::from(!park) {
                let request = |workers: &mut Vec<Worker>, m: &mut Sample| {
                    for w in &*workers {
                        w.ready.recv().unwrap();
                    }
                    m.begin();
                    for w in &*workers {
                        w.start.send(park).unwrap();
                    }
                    workers
                        .iter()
                        .map(|w| {
                            let (row, work) = w.reply.recv().unwrap();
                            m.add(work);
                            row
                        })
                        .collect::<Vec<_>>()
                };
                if !park && round == 0 {
                    for workers in &mut pair {
                        request(workers, &mut Sample::default());
                    }
                } else {
                    series.pair(&mut pair, if park { "parked" } else { "warm" }, request);
                }
            }
        }
        for worker in pair.iter().flatten() {
            worker.ready.recv().unwrap();
        }
        series.print()
    });
}

struct Chain {
    source: Space<'static>,
    target: Space<'static>,
    db: [Db; 2],
}

fn mount(db: &mut Db, n: i64) -> Space<'static> {
    db.park();
    db.reopen();
    let space = Space::open(*id(n).as_bytes(), db.store.take().unwrap(), 0, |_| Ok(())).unwrap();
    space.store().take_work();
    space
}

impl Chain {
    fn new(arm: Arrangement) -> Self {
        let mut db = [1, 2].map(|n| space(arm, n));
        Self {
            source: mount(&mut db[0], 1),
            target: mount(&mut db[1], 2),
            db,
        }
    }
    fn commit(
        space: &mut Space<'_>,
        layout: &Layout,
        n: i64,
        stage: Option<&Handoff>,
        retry: Option<Vec<u8>>,
    ) -> EventOutcome {
        let target = EventTarget {
            instance: ADA,
            handler: 1,
            owning_row: None,
        };
        let Admission::New(event) = space.admit(PrincipalId(ADA), target, retry, n).unwrap() else {
            panic!()
        };
        let hash = executable_hash(&layout.plan).unwrap();
        let event = event.queue(hash.0, vec![], None, n, [0; 32]);
        let mut handler = |q: &QueuedEvent, _: &mut OverlayView<'_>| {
            assert_eq!(q.principal, ADA);
            let mut labels = LabelDictionary::new();
            assert!(
                labels
                    .can_access_id(&clearance("ada"), &labels.public())
                    .unwrap()
            );
            let mut overlay = EventOverlay::new(EventOutcome::Accepted(n.to_be_bytes().to_vec()));
            overlay.upserts.push((
                layout.key(0),
                layout.row(0, 0, vec![Value::Int(n), text("Room"), text("Summary")]),
            ));
            Ok(overlay)
        };
        let report = space
            .submit(
                vec![event],
                &mut handler,
                BatchOptions {
                    coarse_time_ms: n,
                    write_plane: Some(Box::new(|w, _| {
                        if let Some(h) = stage {
                            h.stage(w)
                        } else {
                            Ok(())
                        }
                    })),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(report.accepted, 1);
        report.outcomes[0].1.clone()
    }
    fn fire(&mut self, m: &mut Sample, n: i64) -> EventOutcome {
        m.event("handoff", n);
        let h = Handoff {
            ticket: Ticket {
                source: self.source.id(),
                generation: self.source.durable().generation,
                batch: self.source.durable().batch + 1,
                ordinal: 0,
            },
            destination: self.target.id(),
            rule: 1,
            key: *id(0).as_bytes(),
            depth: 1,
            label: FactoredLabel::new(Label::default(), vec![]).unwrap(),
            principal: ADA,
            target: EventTarget {
                instance: ADA,
                handler: 1,
                owning_row: None,
            },
            plan: executable_hash(&self.db[1].layout.plan).unwrap().0,
            held_until: None,
        };
        Self::commit(&mut self.source, &self.db[0].layout, n, Some(&h), None);
        let pending = self.source.pending().unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].ticket, h.ticket);
        let outcome = Self::commit(
            &mut self.target,
            &self.db[1].layout,
            n,
            None,
            Some(h.ticket.retry_key()),
        );
        m.finish();
        m.add(self.source.store().take_work());
        m.add(self.target.store().take_work());
        self.source.acknowledge(h.ticket, &outcome).unwrap();
        self.target
            .release_receipt(h.ticket, h.principal, &h.target.encode())
            .unwrap();
        self.target.store().take_work();
        self.source.store().take_work();
        outcome
    }
}

pub fn run(samples: usize) {
    for size in [100, 1000, 10000] {
        let mut pair = [Rows, Documents].map(|arm| house::Directory::new(arm, 1, size - 1));
        let mut series = Series::new("many", size as usize, 1);
        for _ in 0..samples {
            series.pair(&mut pair, "follow", |source, m| source.read(1, m));
        }
        series.print()
    }
    let mut series = Series::new("many", 2, 1);
    let mut pair = [Rows, Documents].map(Chain::new);
    for i in 0..samples {
        if i % 4 == 0 && i > 0 {
            pair = [Rows, Documents].map(Chain::new);
        }
        series.pair(&mut pair, "rule", |c, m| c.fire(m, i as i64 + 1));
    }
    series.print();
    for size in [5, 20, 100] {
        parallel(size, samples);
    }
}
