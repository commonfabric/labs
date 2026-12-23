//! The measurement matrix and the timed server operations.

use std::{
    collections::{BTreeMap, BTreeSet},
    hint::black_box,
    path::Path,
    process::Command,
    time::Instant,
};

use commonfabric_core_exec::eval::{
    indexed::{Source, WindowRead},
    invalidation::{Freshness, Positions, catch_up},
};
use commonfabric_core_ir::plan::ViewInput;
use commonfabric_core_kernel::MemoPosition;
use commonfabric_core_store::{
    binding::Work,
    park::{ParkedSpace, SpaceLifecycle},
    schema::Index,
    sequencer::{ChangeWindow, read_change_range},
};
use commonfabric_core_workloads::topics::*;
use serde_json::{Value as Json, json};

#[allow(dead_code)]
#[path = "fixture.rs"]
mod fixture;
use fixture::*;

const SAMPLES: usize = 300;
const SIZES: [usize; 3] = [100, 1000, 10000];
const READS: [&str; 4] = [
    "cold_woken",
    "after_relevant_write",
    "first_other_viewer",
    "repeated_identical",
];

#[derive(Default)]
struct Series {
    time: Vec<f64>,
    work: Vec<Work>,
    input_rows: Vec<u64>,
    other: Vec<[usize; 3]>,
}

impl Series {
    fn push(&mut self, started: Instant, work: Work) {
        self.time.push(started.elapsed().as_secs_f64() * 1000.0);
        self.work.push(work);
    }

    fn output(&self, label: Json) {
        assert_eq!(self.time.len(), SAMPLES);
        let mut result = label.as_object().unwrap().clone();
        let mut times = self.time.clone();
        times.sort_by(f64::total_cmp);
        let percentile = |percent: usize| times[(SAMPLES * percent).div_ceil(100) - 1];
        let median = |field: fn(&Work) -> u64| {
            let mut values = self.work.iter().map(field).collect::<Vec<_>>();
            values.sort_unstable();
            values[values.len() / 2]
        };
        result.extend(
            json!({
                "kind": "figure",
                "samples": times.len(),
                "min_ms": times[0],
                "mean_ms": times.iter().sum::<f64>() / SAMPLES as f64,
                "median_ms": (times[SAMPLES / 2 - 1] + times[SAMPLES / 2]) / 2.0,
                "p75_ms": percentile(75),
                "p95_ms": percentile(95),
                "p99_ms": percentile(99),
                "max_ms": times[SAMPLES - 1],
                "rows_read": median(|w| w.rows_read),
                "pages_read": median(|w| w.pages_read),
                "bytes_read": median(|w| w.bytes_read),
                "index_seeks": null,
                "syncs": median(|w| w.syncs),
                "full_syncs": median(|w| w.full_syncs),
                "rows_decoded": median(|w| w.rows_decoded),
                "sqlite_read_steps": median(|w| w.read_steps),
            })
            .as_object()
            .unwrap()
            .clone(),
        );
        if !self.input_rows.is_empty() {
            let mut values = self.input_rows.clone();
            values.sort_unstable();
            result.insert(
                "evaluator_input_rows".into(),
                json!(values[values.len() / 2]),
            );
        }
        if !self.other.is_empty() {
            for (index, field) in ["fts_postings", "fts_candidates", "fts_documents"]
                .into_iter()
                .enumerate()
            {
                let mut values = self
                    .other
                    .iter()
                    .map(|counts| counts[index])
                    .collect::<Vec<_>>();
                values.sort_unstable();
                result.insert(field.into(), json!(values[values.len() / 2]));
            }
        }
        println!("{}", Json::Object(result));
    }
}

fn combined(first: Work, second: Work) -> Work {
    Work {
        rows_read: first.rows_read + second.rows_read,
        rows_decoded: first.rows_decoded + second.rows_decoded,
        pages_read: first.pages_read + second.pages_read,
        bytes_read: first.bytes_read + second.bytes_read,
        syncs: first.syncs + second.syncs,
        full_syncs: first.full_syncs + second.full_syncs,
        read_steps: first.read_steps + second.read_steps,
        ..Default::default()
    }
}

fn command(program: &str, args: &[&str]) -> String {
    Command::new(program)
        .args(args)
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .unwrap_or_default()
}

fn read_window(board: &mut Fixture, viewer: Viewer) -> Work {
    let (result, work, _) = board.read(ACTIVITY, &[], viewer, true);
    assert_eq!(black_box(result.unwrap().rows.len()), WINDOW_ROWS as usize);
    assert_eq!(work.rows_decoded, WINDOW_ROWS as u64);
    work
}

struct BoardCase {
    board: Fixture,
    topics: usize,
    history: usize,
    series: [Series; 4],
}

impl BoardCase {
    fn new(path: &Path, topics: usize, history: usize) -> Self {
        let mut board = Fixture::new(path, false, false);
        board.seed(topics, |_| "Weather".to_string());
        let outside_window = board.topics[..50].to_vec();
        board.history(history, &outside_window);
        let selected = board.topics[topics - 50..]
            .iter()
            .map(|&topic| title(topic, "Current"))
            .collect::<Vec<_>>();
        board.accepted(&selected);
        let key = board.engine.key(TOPICS);
        let (rows, _) = board
            .wake()
            .read(|snapshot| Ok(snapshot.scan_relation(key)?.len()))
            .unwrap();
        assert_eq!(rows, topics);
        board.park();
        Self {
            board,
            topics,
            history,
            series: Default::default(),
        }
    }

    fn sample(&mut self, sample: usize) {
        let board = &mut self.board;
        let started = Instant::now();
        let wake = board.wake_for_read().take_work();
        let work = combined(wake, read_window(board, READER));
        self.series[0].push(started, work);
        assert_eq!((work.syncs, work.full_syncs), (0, 0));

        board.accepted(&[title(
            board.topics[self.topics - 1],
            &format!("Edited {sample:03}"),
        )]);
        for (series, viewer) in self.series[1..].iter_mut().zip([READER, OTHER, OTHER]) {
            let started = Instant::now();
            series.push(started, read_window(board, viewer));
        }
        board.park();
    }
}

pub fn run() {
    let directory = tempfile::tempdir().unwrap();
    let base = directory.path();
    println!(
        "{}",
        json!({
            "kind": "metadata", "mode": "release", "samples_per_row": SAMPLES, "warmup_samples": 0,
        "revision": command("git", &["rev-parse", "HEAD"]),
        "dirty": !command("git", &["status", "--porcelain"]).is_empty(),
            "machine": command("uname", &["-smr"]),
            "hardware": command("sysctl", &["-n", "hw.model", "hw.memsize"]),
            "load_at_start": command("uptime", &[]),
            "source": "runtime/core/workloads/topics/measure.rs",
            "command": "cargo test --release --locked -p commonfabric-core-workloads --test topics-figures -- --measure",
            "endpoint": "one process, core request to verified output or durable commit and output",
            "plan": "hand-written Topics executable, verified with authenticated local fixture sessions",
            "seeding": "file-backed source rows written by verified handlers; real SQLite syncs",
            "cold": "space parked and SQLite reopened; OS file cache follows host behavior",
            "index_seeks": "unavailable in binding Work; sqlite_read_steps reports real SQLite VM work",
            "controls": "none", "floors": "none",
            "sqlite": commonfabric_core_store::search::sqlite_version(),
        })
    );
    search_figures(base);
    write_figures(base);
    join_figures(base);
    parked_figures(base);
    board_figures(base);
    println!(
        "{}",
        json!({"kind":"completion","load_at_end":command("uptime", &[])})
    );
}

fn board_figures(base: &Path) {
    let mut cases = SIZES
        .into_iter()
        .flat_map(|topics| SIZES.map(|history| (topics, history)))
        .map(|(topics, history)| {
            BoardCase::new(
                &base.join(format!("board-{topics}-{history}")),
                topics,
                history,
            )
        })
        .collect::<Vec<_>>();
    for sample in 0..SAMPLES {
        let arms = cases.len();
        for offset in 0..arms {
            cases[(sample + offset) % arms].sample(sample);
        }
    }
    for case in &cases {
        for (phase, series) in READS.into_iter().zip(&case.series) {
            series.output(json!({
                "operation": "activity_window", "read": phase, "topics": case.topics,
                "unrelated_history": case.history, "window_rows": WINDOW_ROWS
            }));
        }
    }
    cases.last().unwrap().series[0].output(json!({
        "operation": "wake_from_disk_and_first_window", "topics": 10000, "unrelated_history": 10000,
    }));
    emit_board_diagnostics(&cases);
    detail_diagnostics(&mut cases);
}

fn emit_board_diagnostics(cases: &[BoardCase]) {
    for (i, phase) in READS.into_iter().enumerate() {
        for (axis, arms) in [
            (
                "topics",
                cases
                    .iter()
                    .filter(|c| c.history == 100)
                    .collect::<Vec<_>>(),
            ),
            (
                "unrelated_history",
                cases
                    .iter()
                    .filter(|c| c.topics == 10000)
                    .collect::<Vec<_>>(),
            ),
        ] {
            let counts = arms
                .iter()
                .map(|case| {
                    let series = &case.series[i];
                    let mut figures = series
                        .work
                        .iter()
                        .map(|w| (w.rows_read, w.pages_read, w.bytes_read))
                        .collect::<Vec<_>>();
                    figures.sort_unstable();
                    figures[figures.len() / 2]
                })
                .collect::<Vec<_>>();
            let mut median_ms = vec![];
            for case in arms {
                let mut times = case.series[i].time.clone();
                times.sort_by(f64::total_cmp);
                median_ms.push((times[SAMPLES / 2 - 1] + times[SAMPLES / 2]) / 2.0);
            }
            println!(
                "{}",
                json!({
                    "kind":"diagnostic", "operation":"activity_window", "read":phase, "axis":axis,
                    "sizes": SIZES, "median_rows_pages_bytes": counts, "median_ms":median_ms,
                    "candidate":"ordered_page: covering visibility and order index",
                })
            );
        }
    }
}

fn detail_diagnostics(cases: &mut [BoardCase]) {
    for case in cases.iter_mut().filter(|case| case.history == 100) {
        let board = &mut case.board;
        let target = board.topics[0];
        let source = board.topics[1];
        board.accepted(&[
            Action::new(COMMENT, vec![reference(TOPICS, target), text("Discussion")]),
            Action::new(
                LINK,
                vec![
                    reference(TOPICS, target),
                    text("https://example.com"),
                    text("source"),
                    text("Weather"),
                ],
            ),
            Action::new(
                MENTION,
                vec![reference(TOPICS, source), reference(TOPICS, target)],
            ),
        ]);
        for (operator, view, args) in [
            (
                "detail_equality",
                DETAIL,
                vec![commonfabric_core_exec::Value::Int(1)],
            ),
            (
                "comments_equality",
                DETAIL_COMMENTS,
                vec![reference(TOPICS, target)],
            ),
            (
                "links_equality",
                DETAIL_LINKS,
                vec![reference(TOPICS, target)],
            ),
            (
                "backlinks_equality_join_distinct",
                MENTIONED_BY,
                vec![commonfabric_core_exec::Value::Int(1)],
            ),
        ] {
            let (rows, work, evaluations) = board.read(view, &args, READER, true);
            let (output_rows, refusal) = match rows {
                Ok(rows) => {
                    assert_eq!(rows.rows.len(), 1);
                    (Some(rows.rows.len()), None)
                }
                Err(error) => (None, Some(format!("{error:?}"))),
            };
            println!(
                "{}",
                json!({"kind":"diagnostic","operation":operator,"topics":case.topics,
                "rows_read":work.rows_read,"pages_read":work.pages_read,"bytes_read":work.bytes_read,
                "rows_decoded":work.rows_decoded,"rows_scanned":evaluations.rows_scanned,"output_rows":output_rows,"refusal":refusal})
            );
        }
    }
}

fn write_figures(base: &Path) {
    let mut board = Fixture::new(&base.join("writes"), false, false);
    board.seed(100, |_| String::new());
    let mut edits = Series::default();
    let mut bursts = Series::default();
    let mut creates = Series::default();
    for i in 0..SAMPLES {
        let start = Instant::now();
        let (report, writes) = board.submit(&[title(board.topics[99], &format!("Edited {i:03}"))]);
        assert_eq!(report.accepted, 1);
        let reads = read_window(&mut board, READER);
        edits.push(start, combined(writes, reads));

        let start = Instant::now();
        let (report, writes) = board.submit(&[file(board.counter, &format!("Filed {i:03}"), "")]);
        assert_eq!(report.accepted, 1);
        let reads = read_window(&mut board, READER);
        creates.push(start, combined(writes, reads));

        let actions = board
            .topics
            .iter()
            .enumerate()
            .map(|(j, &topic)| title(topic, &format!("Burst {i:03} topic {j:03}")))
            .collect::<Vec<_>>();
        let start = Instant::now();
        let (report, writes) = board.submit(&actions);
        assert_eq!(report.accepted, 100);
        let reads = read_window(&mut board, READER);
        bursts.push(start, combined(writes, reads));
    }
    for (operation, series) in [
        ("durable_edit_and_window", edits),
        ("durable_create_and_window", creates),
        ("durable_100_event_batch_and_window", bursts),
    ] {
        series.output(json!({"operation":operation,"topics_at_start":100,"topics_at_end":400}));
    }
}

fn join_figures(base: &Path) {
    for size in [20, 200, 2000] {
        let mut board = Fixture::new(&base.join(format!("join-{size}")), false, false);
        board.seed(size, |_| String::new());
        for chunk in board.topics.clone().chunks(10) {
            let actions = chunk
                .iter()
                .flat_map(|&source| {
                    [
                        Action::new(COMMENT, vec![reference(TOPICS, source), text("Comment")]),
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
            board.accepted(&actions);
        }
        let mut series = Series::default();
        for sample in 0..SAMPLES {
            board.accepted(&[title(board.topics[0], &format!("Joined topic {sample:03}"))]);
            let memo = MemoPosition::default();
            let time = board.clock;
            let live = board.life.open_space(0, |_| Ok(())).unwrap();
            let (world, _) = live
                .read(|snapshot| board.engine.load_world(snapshot, TWO_HOP, time))
                .unwrap();
            let started = Instant::now();
            let (rows, counters) =
                board
                    .engine
                    .evaluate(&world, TWO_HOP, &[], READER, None, (time, memo));
            assert_eq!(black_box(rows.unwrap().rows.len()), size);
            series.push(started, Work::default());
            series.input_rows.push(counters.rows_scanned);
        }
        series.output(json!({"operation":"two_hop_join_loaded_world","topics":size,"comments":size,"mentions":size,"output_rows":size}));
    }
}

fn positions(board: &mut Fixture) -> Positions {
    let head = board.wake().durable();
    Positions {
        generation: head.generation,
        batch: head.batch,
        inputs: BTreeMap::from([(
            ViewInput::Relation { relation: TOPICS },
            head.space_position,
        )]),
    }
}

fn parked_figures(base: &Path) {
    for history in SIZES {
        let path = base.join(format!("parked-{history}"));
        let mut board = Fixture::new(&path, false, false);
        board.seed(100, |_| String::new());
        let before = positions(&mut board);
        let relation = board.engine.key(TOPICS);
        let (range, _) = board
            .wake()
            .read(|snapshot| {
                let mut tracked =
                    WindowRead::new(Index::Declared(FILING_INDEX.0), WINDOW_ROWS as usize)
                        .tracked(Source::Sqlite(snapshot, relation), &[0], 0)
                        .unwrap();
                assert_eq!(tracked.rows.len(), 50);
                Ok(tracked.ranges.remove(0))
            })
            .unwrap();
        let outside_filing_window = board.topics[99];
        board.history(history, &[outside_filing_window]);
        let before_relevant = positions(&mut board);
        let (fresh, _) = board
            .wake()
            .read(|snapshot| {
                catch_up(
                    snapshot,
                    &before,
                    &before_relevant,
                    0,
                    std::slice::from_ref(&range),
                )
            })
            .unwrap();
        assert_eq!(fresh, Freshness::Current);
        board.park();
        let clock = board.clock;
        let mut unchanged = Series::default();
        let mut catchup = Series::default();
        let expected = board.topics[..50].iter().copied().collect::<BTreeSet<_>>();
        let mut index_entries = Vec::with_capacity(SAMPLES);
        for sample in 0..SAMPLES {
            // Fork the same checkpoint so every fresh relevant batch sees the
            // full unrelated history after the parked view's saved position.
            let trial = tempfile::tempdir_in(base).unwrap();
            let copy = trial.path().join("board");
            std::fs::copy(&path, &copy).unwrap();
            board.life = SpaceLifecycle::new(ParkedSpace::new(&copy));
            board.clock = clock;
            let previous = positions(&mut board);
            let saved = previous.clone();
            let started = Instant::now();
            let same = black_box(&previous).current(black_box(&saved));
            unchanged.push(started, Work::default());
            assert!(same);

            let actions = board.topics[..50]
                .iter()
                .map(|&row| title(row, &format!("Changed {sample:03}")))
                .collect::<Vec<_>>();
            board.accepted(&actions);
            let current = positions(&mut board);
            let live = board.wake();
            let started = Instant::now();
            let ((changes, window), work) = live
                .read(|snapshot| {
                    let changes = read_change_range(
                        snapshot,
                        relation,
                        ChangeWindow {
                            index: range.stream.index,
                            partition: range.stream.partition,
                            visibility: range.stream.class,
                            lower: &range.lower,
                            upper: &range.upper,
                            after: before.inputs[&range.input],
                        },
                    )?;
                    let rows = WindowRead::new(range.stream.index, WINDOW_ROWS as usize)
                        .read(Source::Sqlite(snapshot, relation), &[range.stream.class])
                        .map_err(|_| {
                            commonfabric_core_store::binding::Error::Format(
                                "Filing window refresh failed",
                            )
                        })?;
                    Ok((changes, rows))
                })
                .unwrap();
            catchup.push(started, work);
            // A write may log an arrival and a departure for the same row.
            // Count every index entry in the work, and check semantic rows by ID.
            assert_eq!(
                changes
                    .iter()
                    .map(|change| change.id)
                    .collect::<BTreeSet<_>>(),
                expected
            );
            assert_eq!(
                window.iter().map(|row| row.id).collect::<BTreeSet<_>>(),
                expected
            );
            index_entries.push(changes.len());
            if sample == 0 {
                let (freshness, _) = live
                    .read(|snapshot| {
                        catch_up(snapshot, &before, &current, 0, std::slice::from_ref(&range))
                    })
                    .unwrap();
                assert_eq!(freshness, Freshness::Changed);
            }
            board.park();
        }
        unchanged.output(json!({"operation":"parked_positions_unchanged","topics":100,"unrelated_history":history}));
        catchup.output(
            json!({"operation":"catch_up_50_parked_changes_and_window","topics":100,"unrelated_history":history,
                "change_index_entries_returned":{"min":index_entries.iter().min().unwrap(),"max":index_entries.iter().max().unwrap()},"relevant_rows":50}),
        );
    }
}

fn search_figures(base: &Path) {
    for topics in SIZES {
        let mut board = Fixture::new(&base.join(format!("fts-{topics}")), false, true);
        board.seed(topics, |n| {
            format!("weather cohort{:03}{}", n % 60, " wind".repeat(198))
        });
        let mut series = Series::default();
        let mut scanned = Series::default();
        let mut refusal = None;
        for sample in 0..SAMPLES {
            let cohort = sample % 60;
            let term = ["weather", "wind", "weath", "win", "w"][sample / 60];
            let query = format!("cohort{cohort:03} {term}");
            let live = board.life.open_space(0, |_| Ok(())).unwrap();
            let started = Instant::now();
            let (search, work) = board.engine.search(live, &query);
            assert!(!search.hits.is_empty());
            series.push(started, work);
            series.other.push([
                search.work.postings_read,
                search.work.candidates_read,
                search.work.documents_read,
            ]);
            if sample % 10 == 0 {
                let started = Instant::now();
                let (rows, work, counters) =
                    board.read(TEXT_SEARCH, &[text(&query)], READER, false);
                match rows {
                    Ok(rows) => assert_eq!(rows.rows.len(), search.hits.len()),
                    Err(error) => refusal = Some(format!("{error:?}")),
                }
                scanned.push(started, work);
                scanned.input_rows.push(counters.rows_scanned);
            }
        }
        series.output(json!({"operation":"fts5_text_search","topics":topics,"body_words":200,"window_rows":50}));
        let mut times = scanned.time;
        times.sort_by(f64::total_cmp);
        println!(
            "{}",
            json!({"kind":"diagnostic","operation":"recomputed_text_search",
            "topics":topics,"body_words":200,"samples":times.len(),"median_ms":(times[14]+times[15])/2.0,
            "rows_scanned":scanned.input_rows[0],"rows_read":scanned.work[0].rows_read,
            "refusal":refusal,
            "pages_read":scanned.work[0].pages_read,"bytes_read":scanned.work[0].bytes_read})
        );
    }
}
