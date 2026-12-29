//! Durable correctness and read-scaling checks for the Topics workload.

#![cfg(not(target_arch = "wasm32"))]

use std::{
    rc::Rc,
    sync::{Barrier, mpsc},
};

use commonfabric_core_exec::{
    Refusal, Value,
    demand::{Cached, Consumer, Key, Views},
    eval::{
        QueryOutput,
        indexed::{EqualitySeek, Source, WindowRead},
        invalidation::Positions,
    },
};
use commonfabric_core_ir::plan::{Demand, ViewId, ViewInput, executable_hash};
use commonfabric_core_kernel::{Atom, MemoPosition};
use commonfabric_core_store::{
    binding::Store,
    labels::{Grant, LabelStore},
    schema::Index,
};
use commonfabric_core_workloads::topics::*;

#[allow(dead_code)]
mod fixture;
use fixture::*;

mod statistics;
use statistics::timing_statistics;

#[test]
fn timing_statistics_rank_unsorted_samples() {
    let samples = (1..=300).rev().map(f64::from).collect::<Vec<_>>();
    assert_eq!(
        timing_statistics(&samples),
        serde_json::json!({
            "samples": 300, "min_ms": 1.0, "mean_ms": 150.5, "median_ms": 150.5,
            "p75_ms": 225.0, "p95_ms": 285.0, "p99_ms": 297.0, "max_ms": 300.0,
        })
    );
    assert_eq!(timing_statistics(&[3.0, 1.0, 2.0])["median_ms"], 2.0);
}

#[test]
fn topics_plan_verifies() {
    let plan = plan();
    commonfabric_core_verify::verify_plan(&plan).unwrap();
}

#[test]
fn concurrent_filing_allocates_distinct_ids_and_consecutive_numbers_in_one_batch() {
    let dir = tempfile::tempdir().unwrap();
    let mut board = Fixture::new(&dir.path().join("board"), false, false);
    let before = board.wake().durable().batch;
    let barrier = Barrier::new(2);
    let (send, receive) = mpsc::channel();
    std::thread::scope(|scope| {
        for title in ["First submitter", "Second submitter"] {
            let send = send.clone();
            let barrier = &barrier;
            scope.spawn(move || {
                barrier.wait();
                send.send(title).unwrap();
            });
        }
    });
    let actions = [receive.recv().unwrap(), receive.recv().unwrap()]
        .map(|title| file(board.counter, title, ""));
    let report = board.accepted(&actions);
    assert_eq!(report.durable.batch, before + 1);
    let [a, b] = created(&report, TOPICS).try_into().unwrap();
    assert_ne!(a, b);
    let (listing, _, _) = board.read(LISTING, &[], READER, true);
    let listing = listing.unwrap();
    assert_eq!(
        listing
            .rows
            .iter()
            .map(|r| *r.id.as_bytes())
            .collect::<Vec<_>>(),
        [a, b]
    );
    assert_eq!(
        listing
            .rows
            .iter()
            .map(|r| &*r.field(NUMBER).unwrap().value)
            .collect::<Vec<_>>(),
        [&Value::Int(1), &Value::Int(2)]
    );
    let (filed, _, _) = board.read(TOTAL_FILED, &[], READER, false);
    assert_eq!(
        *filed.unwrap().rows[0].field(FILED_COUNT).unwrap().value,
        Value::Int(2)
    );
}

fn mention(source: RowId, target: RowId) -> Action {
    Action::new(
        MENTION,
        vec![reference(TOPICS, source), reference(TOPICS, target)],
    )
}

fn visible_rows(output: &QueryOutput) -> Vec<i64> {
    output
        .rows
        .iter()
        .map(|row| {
            let Value::Int(number) = *row.field(NUMBER).unwrap().value else {
                panic!("Expected topic number")
            };
            number
        })
        .collect()
}

#[test]
fn private_backlink_is_omitted_without_changing_the_visible_count() {
    let dir = tempfile::tempdir().unwrap();
    let mut board = Fixture::new(&dir.path().join("board"), true, false);
    board.seed(2, |_| String::new());
    let target = board.topics[0];
    board.accepted(&[mention(board.topics[1], target)]);
    let args = [Value::Int(1)];
    let baseline = board.read(MENTIONED_BY, &args, READER, false).0.unwrap();
    assert_eq!(visible_rows(&baseline), [2]);
    let filed = board.accepted(&[Action {
        handler: FILE_RESTRICTED,
        fields: vec![
            Value::Int(-1),
            text("Confidential source"),
            text("Confidential body"),
        ],
        private: true,
    }]);
    let mut secret_mention = mention(created(&filed, TOPICS)[0], target);
    secret_mention.private = true;
    board.accepted(&[secret_mention]);

    let (skip, _, _) = board.read(MENTIONED_BY, &args, READER, false);
    assert_equivalent(&skip, &Ok(baseline));
    let (strict, _, _) = board.read(STRICT_BACKLINKS, &args, READER, false);
    assert!(matches!(strict, Err(Refusal::Denied(_))));
    let (authorized, _, _) = board.read(MENTIONED_BY, &args, OWNER, false);
    assert_eq!(visible_rows(&authorized.unwrap()), [-1, 2]);
    let (filed, _, _) = board.read(TOTAL_FILED, &[], READER, false);
    assert_eq!(
        *filed.unwrap().rows[0].field(FILED_COUNT).unwrap().value,
        Value::Int(2)
    );
}

fn assert_equivalent(
    actual: &Result<QueryOutput, Refusal>,
    expected: &Result<QueryOutput, Refusal>,
) {
    match (actual, expected) {
        (Ok(actual), Ok(expected)) => {
            assert_eq!(actual.existence, expected.existence);
            assert_eq!(actual.rows.len(), expected.rows.len());
            for (a, b) in actual.rows.iter().zip(&expected.rows) {
                assert_eq!(a.id, b.id);
                assert_eq!(a.record, b.record);
            }
            assert_eq!(
                actual.cursors.keys().collect::<Vec<_>>(),
                expected.cursors.keys().collect::<Vec<_>>()
            );
            for (id, cursor) in &actual.cursors {
                assert_eq!(cursor.fields, expected.cursors[id].fields);
            }
        }
        // A cached failure cannot repeat the kernel decision of the fresh read.
        (Err(Refusal::Unavailable), Err(Refusal::Denied(_))) => {}
        (Err(a), Err(b)) => assert_eq!(a, b),
        _ => panic!(
            "View and recomputation diverged: {:?} vs {:?}",
            actual.as_ref().err(),
            expected.as_ref().err()
        ),
    }
}

fn check_views(
    board: &mut Fixture,
    views: &mut Views<Result<QueryOutput, Refusal>>,
    viewer: Viewer,
    revision: u64,
) {
    let target = board.topics[0];
    let cases = [
        (ACTIVITY, vec![]),
        (LISTING, vec![]),
        (DETAIL, vec![Value::Int(1)]),
        (DETAIL_COMMENTS, vec![reference(TOPICS, target)]),
        (DETAIL_LINKS, vec![reference(TOPICS, target)]),
        (MENTIONED_BY, vec![Value::Int(1)]),
        (STRICT_BACKLINKS, vec![Value::Int(1)]),
        (TEXT_SEARCH, vec![text("weather")]),
        (TWO_HOP, vec![]),
        (TOTAL_FILED, vec![]),
    ];
    let time = board.clock;
    let live = board.life.open_space(0, |_| Ok(())).unwrap();
    let head = live.durable();
    let memo = MemoPosition {
        policy: 0,
        grants: revision,
    };
    let plan = board.engine.plan();
    for (view, args) in cases {
        let positions = Positions {
            generation: head.generation,
            batch: head.batch,
            inputs: plan.views[&view]
                .inputs
                .iter()
                .cloned()
                .map(|input| {
                    let changed = match input {
                        ViewInput::GrantPosition => revision,
                        ViewInput::Relation { .. } => head.space_position,
                        _ => 0,
                    };
                    (input, changed)
                })
                .collect(),
        };
        let key = Key {
            plan: executable_hash(plan).unwrap(),
            view,
            parameters: vec![],
            class: viewer.name.as_bytes().to_vec(),
            window: vec![],
        };
        let expected = board
            .engine
            .read(live, view, &args, viewer, false, (time, memo))
            .0;
        let actual = views.acquire(key, Consumer::Rule(1), time as u64, 0, &positions, |_| {
            let indexed = matches!(
                view,
                ACTIVITY
                    | LISTING
                    | DETAIL
                    | DETAIL_COMMENTS
                    | DETAIL_LINKS
                    | MENTIONED_BY
                    | STRICT_BACKLINKS
            );
            Cached {
                value: board
                    .engine
                    .read(live, view, &args, viewer, indexed, (time, memo))
                    .0,
                interests: vec![],
                ranges: vec![],
                bytes: 0,
                positions: positions.clone(),
            }
        });
        assert_equivalent(actual, &expected);
    }
}

#[test]
fn t_view_1_topics_views_agree_with_fresh_recomputation_at_each_position() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("board");
    let mut board = Fixture::new(&path, true, false);
    let mut views = Views::new(10, 1024 * 1024);
    board.seed(65, |_| "weather and wind".into());
    check_views(&mut board, &mut views, READER, 0);
    let target = board.topics[0];
    let comment = board.accepted(&[Action::new(
        COMMENT,
        vec![reference(TOPICS, target), text("Wind")],
    )]);
    check_views(&mut board, &mut views, READER, 0);
    board.accepted(&[Action::new(
        LINK,
        vec![
            reference(TOPICS, target),
            text("https://example.com"),
            text("source"),
            text("Weather"),
        ],
    )]);
    board.accepted(&[mention(board.topics[1], target)]);
    board.accepted(&[title(target, "Updated weather")]);
    check_views(&mut board, &mut views, READER, 0);
    board.accepted(&[Action::new(
        RETRACT_COMMENT,
        vec![reference(COMMENTS, created(&comment, COMMENTS)[0])],
    )]);
    check_views(&mut board, &mut views, READER, 0);

    let restricted = board.accepted(&[Action {
        handler: FILE_RESTRICTED,
        fields: vec![Value::Int(-1), text("Private weather"), text("Weather")],
        private: true,
    }]);
    let source = created(&restricted, TOPICS)[0];
    let mut secret = mention(source, target);
    secret.private = true;
    board.accepted(&[secret]);
    let mut restricted_title = title(board.topics[64], "Restricted title");
    restricted_title.private = true;
    board.accepted(&[restricted_title]);
    check_views(&mut board, &mut views, READER, 0);

    let id = [78; 32];
    for grant in [true, false] {
        board.park();
        let mut store = Store::open(&path).unwrap();
        let mut labels = LabelStore::open(&store).unwrap();
        labels
            .write(&mut store, |writer| {
                if grant {
                    writer.record_grant(Grant {
                        id,
                        kind: "read-topic".into(),
                        resource: source,
                        grantee: Atom::User(READER.name.into()),
                        deadline: None,
                    })
                } else {
                    writer.record_revocation(id)
                }
            })
            .unwrap();
        store.park().unwrap();
        let live = board.wake();
        let labels = live.labels().unwrap();
        let viewer = Viewer {
            restricted: labels.grant(&id).is_some_and(|active| {
                active.resource == source && active.grantee == Atom::User(READER.name.into())
            }),
            ..READER
        };
        let revision = labels.position().grants;
        assert_eq!(viewer.restricted, grant);
        check_views(&mut board, &mut views, viewer, revision);
    }
    board
        .life
        .park_with_views(&Default::default(), |_| Ok(()), || views.park())
        .unwrap();
    assert_eq!(views.retained(), 0);
    let memo = board.wake().labels().unwrap().position();
    check_views(&mut board, &mut views, READER, memo.grants);
}

#[test]
fn t_view_17_parameter_ranges_decode_only_matches_and_join_sources() {
    use commonfabric_core_store::schema::Value as Stored;
    let dir = tempfile::tempdir().unwrap();
    let mut counts = None;
    for size in [100, 1_000, 10_000] {
        let mut board = Fixture::new(&dir.path().join(size.to_string()), false, false);
        board.seed(size, |_| String::new());
        let target = board.topics[0];
        let source = board.topics[1];
        for topic in [target, source, target, board.topics[size - 1]] {
            board.accepted(&[
                Action::new(COMMENT, vec![reference(TOPICS, topic), text("Discussion")]),
                Action::new(
                    LINK,
                    vec![
                        reference(TOPICS, topic),
                        text("https://example.com"),
                        text("source"),
                        text("Weather"),
                    ],
                ),
                mention(source, topic),
            ]);
        }
        board.park();
        let mut observed = vec![];
        for (view, arg, decoded, returned) in [
            (DETAIL, Value::Int(1), 1, 1),
            (DETAIL, Value::Int(-1), 0, 0),
            (DETAIL_COMMENTS, reference(TOPICS, target), 2, 2),
            (DETAIL_LINKS, reference(TOPICS, target), 2, 2),
            (MENTIONED_BY, Value::Int(1), 3, 1),
            (STRICT_BACKLINKS, Value::Int(1), 3, 1),
            (MENTIONED_BY, Value::Int(2), 2, 0),
        ] {
            let args = [arg];
            let (actual, work, counters) = board.read(view, &args, READER, true);
            assert_eq!(actual.as_ref().unwrap().rows.len(), returned);
            assert_eq!(work.rows_decoded, decoded, "{size} {view:?}");
            assert_eq!(counters.rows_scanned, decoded);
            assert_eq!(work.read_sorts, 0);
            observed.push(work.rows_read);
            let expected = board.read(view, &args, READER, false).0;
            assert_equivalent(&actual, &expected);
        }
        assert_eq!(counts.get_or_insert_with(|| observed.clone()), &observed);
        let plan = board.engine.plan();
        let seek = EqualitySeek::parameter(plan, plan.views[&DETAIL].query).unwrap();
        let columns = board.engine.topic_columns.clone();
        let live = board.wake();
        live.load_relation(seek.relation(), &columns).unwrap();
        let image = live.loaded_relation(seek.relation()).unwrap();
        live.take_work();
        let rows = seek
            .read(Source::Loaded(image), &[0], Stored::Int(1), 0)
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, target);
        assert_eq!(live.take_work().rows_read, 0);
    }
}

fn window_counts(board: &mut Fixture, view: ViewId) -> (u64, u64, u64) {
    let (rows, work, _) = board.read(view, &[], READER, true);
    assert_eq!(rows.unwrap().rows.len(), WINDOW_ROWS as usize);
    assert_eq!(work.rows_decoded, WINDOW_ROWS as u64);
    assert_eq!(work.read_sorts, 0);
    assert_eq!(work.rows_written, 0);
    assert_eq!((work.syncs, work.full_syncs, work.bytes_written), (0, 0, 0));
    (work.rows_read, work.pages_read, work.bytes_read)
}

fn seek_page_budget(topics: usize) -> u64 {
    // SQLite reads sixteen schema pages (including owner-scoped projection
    // and label-admission indexes) and six data pages at 100 topics.
    // Each end of the visibility range can add one level per decade.
    16 + 6 + 2 * u64::from(topics.ilog10() - 2)
}

fn scaling_counts() -> Vec<(usize, usize, (u64, u64, u64))> {
    let dir = tempfile::tempdir().unwrap();
    let mut result = vec![];
    for topics in [100, 1000, 10000] {
        let mut board = Fixture::new(&dir.path().join(topics.to_string()), false, false);
        board.seed(topics, |_| String::new());
        let mut previous = 0;
        let mut first_cost = None;
        for history in [100, 1000, 10000] {
            let outside_window = board.topics[..50].to_vec();
            board.history(history - previous, &outside_window);
            previous = history;
            let last = board.topics[topics - 50..]
                .iter()
                .map(|&row| title(row, "Recent"))
                .collect::<Vec<_>>();
            board.accepted(&last);
            board.park();
            let wake = board.wake_for_read().take_work();
            assert_eq!(
                (
                    wake.syncs,
                    wake.full_syncs,
                    wake.bytes_written,
                    wake.rows_written,
                    wake.transactions
                ),
                (0, 0, 0, 0, 0),
                "{wake:?}"
            );
            let counts = window_counts(&mut board, ACTIVITY);
            let key = board.engine.key(TOPICS);
            let index = Index::Declared(ACTIVITY_INDEX.0);
            let now = board.clock;
            let (_, first) = board
                .wake_for_read()
                .read(|snapshot| {
                    let classes = snapshot.live_classes(key, index, now)?;
                    let mut read = WindowRead::new(index, 1);
                    read.now = now;
                    assert_eq!(
                        read.read(Source::Sqlite(snapshot, key), &classes)
                            .unwrap()
                            .len(),
                        1
                    );
                    Ok(())
                })
                .unwrap();
            // A fresh one-row seek pays for both ends of the visibility
            // range. Measure the rest of the payload separately from that cost.
            let cost = (first.rows_read, first.pages_read, first.bytes_read);
            assert_eq!(*first_cost.get_or_insert(cost), cost);
            assert!(first.pages_read <= seek_page_budget(topics), "{first:?}");
            assert!(
                first.bytes_read <= seek_page_budget(topics) * 4096 + 100,
                "{first:?}"
            );
            assert_eq!(counts.0, first.rows_read + 49);
            assert!(counts.1 <= first.pages_read + 2, "{first:?} {counts:?}");
            assert!(
                counts.2 <= first.bytes_read + 2 * 4096,
                "{first:?} {counts:?}"
            );
            result.push((topics, history, counts));
        }
    }
    result
}

#[test]
fn t_view_74_activity_window_counts_are_independent_of_unrelated_history() {
    let results = scaling_counts();
    assert!(
        results
            .iter()
            .all(|(_, _, counts)| counts.0 == results[0].2.0),
        "{results:?}"
    );
    // Rewriting the window can move its last row across one leaf boundary.
    for same_size in results.as_chunks::<3>().0 {
        assert!(
            same_size
                .iter()
                .all(|(_, _, counts)| counts.1.abs_diff(same_size[0].2.1) <= 1
                    && counts.2.abs_diff(same_size[0].2.2) <= 4096),
            "{same_size:?}"
        );
    }
}

#[test]
fn t_view_74_activity_window_physical_io_is_flat_across_topic_counts() {
    let results = scaling_counts();
    for &(topics, _, (rows, pages, bytes)) in &results {
        let bound = seek_page_budget(topics) + 2;
        assert_eq!(rows, 62);
        assert!(pages <= bound, "{results:?}");
        assert!(bytes <= bound * 4096 + 100, "{results:?}");
    }
}

#[test]
fn parked_10000_topic_space_releases_the_image_and_its_retained_window() {
    let dir = tempfile::tempdir().unwrap();
    let mut board = Fixture::new(&dir.path().join("board"), false, false);
    board.seed(10_000, |_| String::new());
    let key = board.engine.key(TOPICS);
    let plan = executable_hash(board.engine.plan()).unwrap();
    let columns = board.engine.topic_columns.clone();
    let live = board.wake();
    live.load_relation(key, &columns).unwrap();
    let account = live.image_accounting();
    assert!(account.total_bytes() > 0);
    let rows = WindowRead::new(Index::Declared(ACTIVITY_INDEX.0), 50)
        .read(Source::Loaded(live.loaded_relation(key).unwrap()), &[0])
        .unwrap();
    let mut views = Views::new(10, 1024 * 1024);
    let positions = Positions::default();
    let key = Key {
        plan,
        view: ACTIVITY,
        parameters: vec![],
        class: vec![0],
        window: vec![],
    };
    let kept = views.acquire(key.clone(), Consumer::Rule(1), 0, 0, &positions, |_| {
        Cached {
            value: Rc::new(rows),
            positions: positions.clone(),
            interests: vec![],
            ranges: vec![],
            bytes: 1,
        }
    });
    let window = Rc::downgrade(kept);
    views.release(&key, Consumer::Rule(1), 1);
    assert_eq!(views.state(&key), Demand::Parked);
    assert!(views.parked_bytes() > 0);
    board
        .life
        .park_with_views(&Default::default(), |_| Ok(()), || views.park())
        .unwrap();
    assert!(board.life.is_parked());
    assert_eq!(account.total_bytes(), 0);
    assert_eq!(views.parked_bytes(), 0);
    assert!(window.upgrade().is_none());
    window_counts(&mut board, ACTIVITY);
}

#[test]
fn fts5_indexes_the_same_weighted_title_and_body_search_as_recomputation() {
    let dir = tempfile::tempdir().unwrap();
    let mut board = Fixture::new(&dir.path().join("search"), false, true);
    board.seed(6, |n| {
        if n % 2 == 0 {
            "weather and wind"
        } else {
            "rain"
        }
        .into()
    });
    board.accepted(&[title(board.topics[0], "Weather")]);
    let (scan, _, _) = board.read(TEXT_SEARCH, &[text("weat")], READER, false);
    let live = board.life.open_space(0, |_| Ok(())).unwrap();
    let (fts, _) = board.engine.search(live, "weat");
    let expected = scan
        .unwrap()
        .rows
        .into_iter()
        .map(|r| r.id.as_bytes().to_vec())
        .collect::<Vec<_>>();
    let found = fts
        .hits
        .into_iter()
        .map(|r| r.cursor.row.id)
        .collect::<Vec<_>>();
    assert_eq!(found, expected);
    assert_eq!(found.len(), 3);
}
