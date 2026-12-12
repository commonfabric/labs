//! Local computation targets, separating loaded input from durable work.

use super::*;
use commonfabric_core_exec::eval::invalidation::Positions;
use commonfabric_core_workloads::topics::*;
use std::hint::black_box;
#[allow(dead_code)]
#[path = "../../topics/fixture.rs"]
pub(super) mod fixture;

fn loaded(size: usize, view: ViewId, samples: usize) {
    use fixture::{Action, Fixture, READER, reference};
    let dir = tempfile::tempdir().unwrap();
    let mut board = Fixture::new(&dir.path().join("board"), false, false);
    board.seed(size, |_| String::new());
    if view == TWO_HOP {
        for chunk in board.topics.clone().chunks(10) {
            let events = chunk
                .iter()
                .flat_map(|&source| {
                    [
                        Action::new(
                            COMMENT,
                            vec![reference(TOPICS, source), fixture::text("Comment")],
                        ),
                        Action::new(
                            MENTION,
                            vec![
                                reference(TOPICS, source),
                                reference(TOPICS, board.topics[0]),
                            ],
                        ),
                    ]
                })
                .collect::<Vec<_>>();
            board.accepted(&events);
        }
    }
    let time = board.clock;
    let live = board.life.open_space(0, |_| Ok(())).unwrap();
    let (world, _) = live
        .read(|s| board.engine.load_world(s, view, time))
        .unwrap();
    let mut docs = Db::new(Documents, plan());
    // Loading is outside this endpoint. Check every document against the
    // source row before sharing the resulting typed in-memory representation.
    for table in [TOPICS, COMMENTS, MENTIONS] {
        let key = board.engine.key(table);
        let (rows, _) = live.read(|s| s.scan_relation(key)).unwrap();
        for chunk in rows.chunks(200) {
            docs.write(|l, w| {
                for row in chunk {
                    let mut doc = l.row(table.0, 0, row.fields.values().cloned().collect());
                    doc.id = row.id;
                    w.upsert(key, &doc)?;
                }
                Ok(())
            });
        }
        docs.read(&mut Sample::default(), |l, s, _| {
            let documents = s.scan_relation(key).unwrap();
            assert_eq!(documents.len(), rows.len());
            for (doc, row) in documents.into_iter().zip(rows) {
                assert_eq!(doc.id, row.id);
                assert_eq!(l.unpack(doc), row.fields.into_values().collect::<Vec<_>>());
            }
        });
    }
    let mut pair = [world.clone(), world];
    let mut series = Series::new("server", size, 1);
    for _ in 0..samples {
        series.pair(
            &mut pair,
            if view == TWO_HOP { "join" } else { "cold_view" },
            |world, m| {
                let (result, counters) = board.engine.evaluate(
                    world,
                    view,
                    &[],
                    READER,
                    None,
                    (time, Default::default()),
                );
                let result = result.unwrap();
                m.finish();
                m.w.rows_read = counters.rows_scanned;
                assert_eq!(result.rows.len(), if view == TWO_HOP { size } else { 50 });
                result
                    .rows
                    .into_iter()
                    .map(|r| (r.id, r.record))
                    .collect::<Vec<_>>()
            },
        );
    }
    series.print()
}

fn kernel(samples: usize) {
    let mut series = Series::new("server", 1000, 1);
    let mut pair = [Rows, Documents].map(|_| {
        let mut labels = LabelDictionary::new();
        let values = (0..10)
            .map(|i| {
                labels
                    .intern(commonfabric_core_kernel::Label {
                        confidentiality: vec![vec![
                            Atom::User("ada".into()),
                            Atom::User(format!("team-{i}")),
                        ]],
                        ..Default::default()
                    })
                    .unwrap()
            })
            .collect::<Vec<_>>();
        (labels, values, clearance("ada"))
    });
    for i in 0..samples {
        series.pair(&mut pair, "cfc", |(labels, classes, viewer), _| {
            for j in 0..800 {
                assert!(
                    labels
                        .can_access_id(viewer, &classes[(i + j) % 10])
                        .unwrap()
                );
            }
            for j in 0..200 {
                let l = &classes[(i + j) % 10];
                assert!(labels.can_write_ids(l, l).unwrap());
            }
        });
        let position = Positions {
            generation: 0,
            batch: i as u64,
            inputs: [(ViewInput::Relation { relation: TOPICS }, i as u64)].into(),
        };
        let saved = position.clone();
        series.pair(&mut pair, "current", |_, _| {
            assert!(black_box(&position).current(black_box(&saved)))
        });
    }
    series.print();
}
fn batch(samples: usize) {
    let mut pair = [Rows, Documents].map(|a| Db::new(a, plan()));
    let mut series = Series::new("server", 100, 1);
    let plan = plan();
    let p = commonfabric_core_verify::verify_plan(&plan).unwrap();
    for i in 0..samples {
        align_wals(pair.each_mut());
        let n = 1 + i as i64 * 100;
        series.pair(&mut pair, "handler", |_, _| boards::file(&p, n));
        series.pair(&mut pair, "batch", |db, m| {
            let rows = (n..n + 100)
                .map(|n| boards::file(&p, n))
                .collect::<Vec<_>>();
            db.write(|l, w| {
                for (i, row) in rows.iter().enumerate() {
                    l.put(w, 0, i as i64, row.clone())?;
                }
                Ok(())
            });
            m.add(db.store().take_work());
            rows
        });
    }
    series.print();
}
pub fn run(samples: usize) {
    kernel(samples);
    batch(samples);
    for size in [20, 200, 2000] {
        loaded(size, TWO_HOP, samples)
    }
    for size in [100, 1000, 10000] {
        loaded(size, ACTIVITY, samples)
    }
}
