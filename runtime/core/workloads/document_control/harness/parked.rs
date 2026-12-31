//! Refresh a parked filing window after unrelated durable Topics commits.

use super::*;
use commonfabric_core_exec::eval::indexed::{Source, WindowRead};
use commonfabric_core_store::sequencer::{ChangeWindow, read_change_range};
use commonfabric_core_workloads::topics::*;
use std::collections::BTreeSet;

use super::server::fixture;

pub fn run() {
    for history in [100, 1000, 10000] {
        let dir = tempfile::tempdir().unwrap();
        let mut board = fixture::Fixture::new(&dir.path().join("topics"), false, false);
        board.follow_filing_window();
        board.seed(100, |_| String::new());
        let key = board.engine.key(TOPICS);
        let after = board.wake().durable().space_position;
        let index = Index::Declared(FILING_INDEX.0);
        let (range, _) = board
            .wake()
            .read(|s| {
                let mut tracked = WindowRead::new(index, 50)
                    .tracked(Source::Sqlite(s, key), &[0], 0)
                    .unwrap();
                assert_eq!(tracked.rows.len(), 50);
                Ok(tracked.ranges.remove(0))
            })
            .unwrap();
        let unrelated = board.topics[99];
        board.history(history, &[unrelated]);
        let updates = board.topics[..50]
            .iter()
            .map(|&id| fixture::title(id, "Updated"))
            .collect::<Vec<_>>();
        board.accepted(&updates);
        let expected = board.topics[..50].iter().copied().collect::<BTreeSet<_>>();
        let live = board.wake();
        // The measured request starts after all writes. Marshal the identical
        // committed snapshot into the document layout outside both timers.
        let (rows, _) = live.read(|s| s.scan_relation(key)).unwrap();
        assert_eq!(rows.len(), 100);
        let mut docs = Db::new(Documents, plan());
        docs.write(|l, w| {
            for row in &rows {
                let mut doc = l.row(0, 0, row.fields.values().cloned().collect());
                doc.id = row.id;
                w.upsert(key, &doc)?;
            }
            Ok(())
        });
        let mut series = Series::new("topics", history, 1);
        for _ in 0..300 {
            series.pair(&mut [Rows, Documents], "catch_up", |arm, m| {
                let mut labels = LabelDictionary::new();
                assert!(
                    m.authorize(
                        "reader",
                        0,
                        labels
                            .can_access_id(&clearance("reader"), &labels.public())
                            .unwrap()
                    )
                );
                if *arm == Documents {
                    return docs.read(m, |l, s, _| {
                        let mut rows = s
                            .scan_relation(key)
                            .unwrap()
                            .into_iter()
                            .map(|r| (r.id, l.unpack(r)))
                            .collect::<Vec<_>>();
                        rows.sort_unstable_by_key(|(id, f)| (int(&f[0]), *id));
                        rows.truncate(50);
                        rows
                    });
                }
                let ((changes, window), work) = live
                    .read(|s| {
                        let changes = read_change_range(
                            s,
                            key,
                            ChangeWindow {
                                index,
                                partition: range.stream.partition,
                                visibility: range.stream.class,
                                lower: &range.lower,
                                upper: &range.upper,
                                after,
                            },
                        )?;
                        let window = s
                            .window(
                                key,
                                Window {
                                    index,
                                    class: 0,
                                    prefix: &[],
                                    reverse: false,
                                    limit: 50,
                                },
                            )?
                            .into_iter()
                            .map(|r| (r.id, r.fields.into_values().collect()))
                            .collect::<Vec<_>>();
                        Ok((changes, window))
                    })
                    .unwrap();
                m.add(work);
                m.finish();
                assert_eq!(
                    changes.iter().map(|c| c.id).collect::<BTreeSet<_>>(),
                    expected
                );
                window
            });
        }
        series.print();
    }
}
