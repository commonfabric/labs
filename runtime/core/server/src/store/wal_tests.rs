//! Local WAL qualification using real writer commits and overlapping snapshots.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use rusqlite::{Connection, OpenFlags, config::DbConfig};
use serde_json::json;
use tokio::sync::oneshot;
use uuid::Uuid;

use super::{
    Program,
    batch_tests::{TempDirectory, commit_count},
    wal,
};
use crate::{
    Event,
    directory::{Space, sweep},
    sequencer::Admission,
};

const WORKLOAD: &str = "wal-check";
const COMMITS: u64 = 100_000;
const TEST_BOUND: u64 = 64 * 1024 * 1024;
const WRITE_BURST: u64 = 512;
const BETWEEN_BURSTS: Duration = Duration::from_millis(400);
const READER_WORK: Duration = Duration::from_millis(2);
const MAX_REQUEST: Duration = Duration::from_millis(250);

fn begin_read(db: &Connection) -> Instant {
    let start = Instant::now();
    db.execute_batch("BEGIN DEFERRED").unwrap();
    let revision: i64 = db
        .query_row(
            "SELECT revision FROM spaces WHERE workload='wal-check' AND scope=''",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let value: i64 = db
        .query_row(
            "SELECT json_extract(body,'$.n') FROM rows
         WHERE workload='wal-check' AND scope='' AND relation='values' AND row_key='current'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(revision, value);
    start
}

#[derive(Default)]
struct ReaderStats {
    count: u64,
    max_held: Duration,
    max_wait: Duration,
    max_latency: Duration,
}

fn requests(
    path: PathBuf,
    space: Arc<Space>,
    stop: Arc<AtomicBool>,
    ready: mpsc::SyncSender<()>,
) -> ReaderStats {
    let db = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    let mut stats = ReaderStats::default();
    while !stop.load(Ordering::Acquire) {
        let offered = Instant::now();
        space.with_wal_snapshot(|| {
            let wait = offered.elapsed();
            let started = begin_read(&db);
            if stats.count == 0 {
                ready.send(()).unwrap();
            }
            thread::sleep(READER_WORK);
            db.execute_batch("COMMIT").unwrap();
            stats.max_held = stats.max_held.max(started.elapsed());
            stats.max_wait = stats.max_wait.max(wait);
        });
        stats.count += 1;
        stats.max_latency = stats.max_latency.max(offered.elapsed());
    }
    stats
}

struct Stop(Arc<AtomicBool>);

impl Drop for Stop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

fn one_commit(space: &Space, token: &str, n: u64) {
    let (reply, _response) = oneshot::channel();
    let admission = Admission {
        event: Event {
            id: Uuid::from_u128(u128::from(n)),
            workload: WORKLOAD.into(),
            action: "set".into(),
            args: json!({"n":n}),
            instance: None,
        },
        token: Some(token.into()),
        fence: None,
        incoming: None,
        attachments: None,
        reply,
    };
    let result = space
        .with(|store| store.submit(&[admission]))
        .unwrap()
        .pop()
        .unwrap()
        .unwrap();
    assert_eq!(result.reply["revision"], n);
}

fn pragma(db: &Connection, name: &str) -> i64 {
    db.pragma_query_value(None, name, |row| row.get(0)).unwrap()
}

fn wal_size(database: &Path) -> u64 {
    std::fs::metadata(wal::path(database)).map_or(0, |metadata| metadata.len())
}

fn reservations(database: &Path) -> u64 {
    let mut sidecar = database.as_os_str().to_owned();
    sidecar.push(".restore.sqlite");
    let db = Connection::open_with_flags(PathBuf::from(sidecar), OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    db.query_row("SELECT count(*) FROM reservations", [], |row| row.get(0))
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "local durability qualification: 100,000 FULL single-event commits"]
async fn bounds_main_wal_across_one_hundred_thousand_durable_commits() {
    let temporary = TempDirectory::new();
    let path = temporary.0.join("wal-load.sqlite");
    let plan = Program::load(
        json!({
            "tables":{"values":{"write":"writer","fields":{"n":"integer"}}},
            "initial":{"values":{"current":{"n":0}}},
            "events":{"set":[{"op":"put","table":"values","key":"current","fields":{"n":{"$":"arg","name":"n"}}}]},
            "view":{"n":{"$":"get","table":"values","key":"current","field":"n"}}
        }), false, false,
    ).unwrap();
    let programs = Arc::new(BTreeMap::from([(WORKLOAD.into(), plan)]));
    let space = Arc::new(Space::parked(path.clone(), programs));
    let (token, commits) = space
        .with(|store| {
            let (actor, token) = store.register()?;
            assert_eq!(store.read(WORKLOAD, &actor, None)?.reply["view"]["n"], 0);
            assert_eq!(pragma(&store.db, "synchronous"), 2);
            assert_eq!(pragma(&store.db, "fullfsync"), 1);
            assert_eq!(pragma(&store.db, "checkpoint_fullfsync"), 1);
            assert_eq!(pragma(&store.db, "wal_autocheckpoint"), 0);
            assert!(
                store
                    .db
                    .db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE)?
            );
            Ok((token, commit_count(&store.db)))
        })
        .unwrap();
    let initial_reservations = reservations(&path);
    let scheduler = tokio::spawn(sweep(vec![space.clone()], None));
    let finished = Arc::new(AtomicBool::new(false));
    let guard = Stop(finished.clone());
    let (ready, started) = mpsc::sync_channel(2);
    let readers: Vec<_> = (0..2)
        .map(|_| {
            let path = path.clone();
            let space = space.clone();
            let stop = finished.clone();
            let ready = ready.clone();
            thread::spawn(move || requests(path, space, stop, ready))
        })
        .collect();
    for _ in &readers {
        started.recv_timeout(Duration::from_secs(5)).unwrap();
    }
    let start = Instant::now();
    let writing = space.clone();
    let file = path.clone();
    let (highest, mut acknowledgements) = tokio::task::spawn_blocking(move || {
        let mut highest = 0;
        let mut acknowledgements = Vec::with_capacity(COMMITS as usize);
        for n in 1..=COMMITS {
            let before = Instant::now();
            one_commit(&writing, &token, n);
            acknowledgements.push(before.elapsed());
            highest = highest.max(wal_size(&file));
            if n.is_multiple_of(10_000) {
                eprintln!("WAL qualification: {n} committed events, high water {highest} bytes");
            }
            if n.is_multiple_of(WRITE_BURST) {
                thread::sleep(BETWEEN_BURSTS);
            }
        }
        (highest, acknowledgements)
    })
    .await
    .unwrap();
    drop(guard);
    let readers: Vec<_> = readers
        .into_iter()
        .map(|reader| reader.join().unwrap())
        .collect();
    scheduler.abort();
    // Aborting the scheduler can leave its current blocking job running.
    let checkpoint_file = path.clone();
    let sample = tokio::task::spawn_blocking(move || {
        space.with_wal_snapshot(|| wal::passive(&checkpoint_file))
    })
    .await
    .unwrap()
    .unwrap();
    let writer_transactions = commits.load(Ordering::Relaxed) as u64;
    let reserve_transactions = reservations(&path) - initial_reservations;
    let db = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    let (receipts, batches): (u64, u64) = db
        .query_row(
            "SELECT (SELECT count(*) FROM receipts WHERE workload='wal-check'),
                (SELECT count(*) FROM event_batches WHERE workload='wal-check')",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    let requests: u64 = readers.iter().map(|reader| reader.count).sum();
    let max_held = readers.iter().map(|reader| reader.max_held).max().unwrap();
    let max_wait = readers.iter().map(|reader| reader.max_wait).max().unwrap();
    let max_latency = readers
        .iter()
        .map(|reader| reader.max_latency)
        .max()
        .unwrap();
    acknowledgements.sort_unstable();
    let percentile = |position: usize| {
        acknowledgements[acknowledgements.len() * position / 100 - 1].as_secs_f64() * 1000.0
    };
    println!(
        "{}",
        json!({
            "commits":COMMITS, "peakWalBytes":highest, "testedBoundBytes":TEST_BOUND,
            "durableReceipts":receipts, "eventBatches":batches,
            "writerTransactions":writer_transactions, "reservationTransactions":reserve_transactions,
            "requests":requests, "maxSnapshotMillis":max_held.as_secs_f64()*1000.0,
            "maxReadGateWaitMillis":max_wait.as_secs_f64()*1000.0,
            "maxRequestMillis":max_latency.as_secs_f64()*1000.0,
            "commitP50Millis":percentile(50),"commitP95Millis":percentile(95),"commitP100Millis":percentile(100),
        "writeBurst":WRITE_BURST, "betweenBurstsMillis":BETWEEN_BURSTS.as_millis(),
            "elapsedSeconds":start.elapsed().as_secs_f64(), "checkpointBytes":wal::CHECK_BYTES,
            "checkpointIntervalMillis":wal::CHECK_INTERVAL.as_millis(),
            "finalFrames":sample.frames,"finalBackfilled":sample.backfilled,
        })
    );
    assert!(sample.complete());
    assert_eq!((receipts, batches), (COMMITS, COMMITS));
    assert_eq!(writer_transactions, COMMITS + reserve_transactions);
    assert!(highest <= TEST_BOUND, "peak WAL was {highest} bytes");
    assert!(
        max_held <= MAX_REQUEST,
        "longest held snapshot was {max_held:?}"
    );
    assert!(requests > 2, "reader requests did not cycle");
}
