mod indexed_vector;
mod interactions;
mod probes;
mod text;
mod vector;
mod viewers;
mod wave;

use commonfabric_core_floors::event;
use hmac::{Hmac, Mac};
use rusqlite::{Connection, params};
use serde_json::json;
use sha2::Sha256;
use std::{
    collections::BTreeMap,
    fs,
    hint::black_box,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

pub(super) type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const ROWS: usize = 10_000;
const WINDOW: usize = 50;

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Run<'a> {
    emit: &'a dyn Fn(serde_json::Value),
    samples: usize,
    selectors: Vec<String>,
    checkout: Checkout,
}

/// The commit of the checkout this binary was built in, and whether that
/// checkout has changes or could not be read, as Git reports them when the
/// floors start.
struct Checkout {
    revision: String,
    dirty: bool,
}

impl Checkout {
    fn read() -> Self {
        let git = |args: &[&str]| {
            let output = Command::new("git")
                .current_dir(env!("CARGO_MANIFEST_DIR"))
                .args(args)
                .output()
                .ok()?;
            output
                .status
                .success()
                .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        };
        let revision = git(&["rev-parse", "HEAD"]).unwrap_or_default();
        let status = git(&["--no-optional-locks", "status", "--porcelain"]);
        let dirty = revision.is_empty() || status.is_none_or(|status| !status.is_empty());
        Self { revision, dirty }
    }
}

fn selects(key: &str, floor: &str) -> bool {
    // Gate A requests whole families but accepts only its original variants.
    if matches!(floor, "F7-51" | "F9-parallel-3") {
        return key == floor;
    }
    floor == key
        || floor
            .strip_prefix(key)
            .is_some_and(|suffix| suffix.starts_with('-'))
}

impl Run<'_> {
    fn includes(&self, floor: &str) -> bool {
        if self.selectors.is_empty() {
            // The default smoke report accepts timings. F42 measures bytes.
            return floor != "F42";
        }
        self.selectors.iter().any(|key| selects(key, floor))
    }

    fn measure<T>(
        &self,
        floor: &str,
        detail: &str,
        operation: impl FnMut(usize) -> T,
        verify: impl FnMut(usize, T),
    ) {
        self.measure_prepared(floor, detail, |sample| sample, operation, verify);
    }

    fn measure_prepared<S, T>(
        &self,
        floor: &str,
        detail: &str,
        mut setup: impl FnMut(usize) -> S,
        mut operation: impl FnMut(S) -> T,
        mut verify: impl FnMut(usize, T),
    ) {
        if !self.includes(floor) {
            return;
        }
        let mut raw = Vec::with_capacity(self.samples);
        let mut min = [u64::MAX; probes::NAMES.len()];
        let mut max = [0; probes::NAMES.len()];
        for sample in 0..self.samples {
            let input = black_box(setup(sample));
            probes::take();
            let start = Instant::now();
            let result = black_box(operation(input));
            raw.push(start.elapsed().as_secs_f64() * 1000.0);
            let counts = probes::take();
            for (index, count) in counts.into_iter().enumerate() {
                min[index] = min[index].min(count);
                max[index] = max[index].max(count);
            }
            verify(sample, result);
        }
        let mut rank = raw.clone();
        rank.sort_unstable_by(f64::total_cmp);
        let counts = probes::NAMES
            .into_iter()
            .enumerate()
            .filter(|(i, name)| {
                max[*i] > 0
                    || ["pagesRead", "storeBytesRead", "syncs"].contains(name)
                    || (floor == "F11" && *name == "rowsRead")
                    || (floor == "F40-swap" && matches!(*name, "rowsRead" | "rowsWritten"))
            })
            .map(|(i, name)| (name, json!({"min": min[i], "max": max[i]})))
            .collect::<BTreeMap<_, _>>();
        (self.emit)(json!({
            "floor": floor,
            "revision": self.checkout.revision,
            "dirty": self.checkout.dirty,
            "count": self.samples, "medianMs": (rank[(self.samples-1)/2]+rank[self.samples/2])/2.0,
            "p95Ms": rank[(self.samples*95).div_ceil(100)-1], "samples": raw,
            "naiveCheck": true, "counts": counts, "endpoint": detail,
            "scope": "Synthetic primitives; no compiled plans or production labels.",
            "hardware": std::env::consts::OS.to_owned() + "/" + std::env::consts::ARCH,
        }));
    }
}

fn connect(path: &Path) -> rusqlite::Result<Connection> {
    let db = Connection::open(path)?;
    db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA fullfsync=ON; PRAGMA wal_autocheckpoint=0;")?;
    let sync: i64 = db.query_row("PRAGMA synchronous", [], |row| row.get(0))?;
    let full: i64 = db.query_row("PRAGMA fullfsync", [], |row| row.get(0))?;
    let journal: String = db.query_row("PRAGMA journal_mode", [], |row| row.get(0))?;
    assert_eq!((sync, full, journal.as_str()), (2, 1, "wal"));
    Ok(db)
}

fn seed(path: &Path, size: usize, value_offset: usize) -> rusqlite::Result<Connection> {
    let mut db = connect(path)?;
    db.execute_batch(
        "CREATE TABLE sample (id INTEGER PRIMARY KEY, value INTEGER NOT NULL);
         CREATE TABLE log (turn INTEGER PRIMARY KEY, width INTEGER NOT NULL);",
    )?;
    let tx = db.transaction()?;
    {
        let mut insert = tx.prepare("INSERT INTO sample VALUES(?1,?2)")?;
        for index in 0..size {
            insert.execute(params![index, value_offset + index * 3])?;
        }
    }
    tx.commit()?;
    Ok(db)
}

fn write(db: &mut Connection, revision: usize, width: usize) -> rusqlite::Result<()> {
    let tx = db.transaction()?;
    {
        let mut change = tx.prepare_cached("UPDATE sample SET value=?1 WHERE id=?2")?;
        for row in 0..width {
            probes::written(change.execute(params![revision, row])?);
        }
    }
    probes::log(tx.execute("INSERT INTO log VALUES (?1,?2)", params![revision, width])?);
    tx.commit()
}

fn verify_write(db: &Connection, revision: usize, width: usize) {
    let values: usize = db
        .query_row(
            "SELECT count(*) FROM sample WHERE id<?1 AND value=?2",
            params![width, revision],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(values, width);
    let recorded: usize = db
        .query_row("SELECT width FROM log WHERE turn=?1", [revision], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(recorded, width);
}

fn native_reads(run: &Run, scratch: &Path) -> Result<()> {
    let db = seed(&scratch.join("lookup.sqlite"), ROWS, 0)?;
    let data: Vec<_> = (0..ROWS).map(|id| (id, id * 3)).collect();
    let start = |sample| sample * 137 % (ROWS - WINDOW);
    let mut query =
        db.prepare_cached("SELECT id,value FROM sample WHERE id>=?1 ORDER BY id LIMIT 50")?;
    run.measure(
        "F1-sqlite",
        "Indexed 50-row window in SQLite",
        |sample| {
            query
                .query_map([start(sample)], |row| {
                    Ok(probes::row((row.get(0)?, row.get(1)?)))
                })
                .unwrap()
                .collect::<rusqlite::Result<Vec<(usize, usize)>>>()
                .unwrap()
        },
        |sample, actual| {
            assert_eq!(
                actual.as_slice(),
                &data[start(sample)..start(sample) + WINDOW]
            )
        },
    );
    run.measure(
        "F1-memory",
        "Indexed 50-row window in memory",
        |sample| {
            let index = data.partition_point(|(key, _)| *key < start(sample));
            data[index..index + WINDOW]
                .iter()
                .copied()
                .map(probes::row)
                .collect::<Vec<_>>()
        },
        |sample, actual| {
            assert_eq!(
                actual.as_slice(),
                &data[start(sample)..start(sample) + WINDOW]
            )
        },
    );
    for size in [200, 1_000] {
        let columns = (0..size).map(|id| id * 3).collect::<Vec<_>>();
        let floor = format!("F2-{size}");
        run.measure(
            &floor,
            "One filter and window pass over columns",
            |sample| {
                let mut window = Vec::with_capacity(50);
                for value in columns.iter().copied().map(probes::row) {
                    if value % 7 >= sample % 5 && window.len() < 50 {
                        window.push(value);
                    }
                }
                window
            },
            |sample, actual| {
                let expected = (0..size)
                    .map(|id| id * 3)
                    .filter(|value| value % 7 >= sample % 5)
                    .take(50)
                    .collect::<Vec<_>>();
                assert_eq!(actual, expected);
            },
        );
    }
    let left: Vec<_> = (0..2_000).map(|row| (row + 17) % 2_000).collect();
    let right: Vec<_> = (0..2_000).map(|row| (row * 3 + 11) % 2_000).collect();
    for (floor, second, cross) in [("F3-single", &left, false), ("F3-cross", &right, true)] {
        run.measure(
            floor,
            "Two indexed hops for 2,000 starting rows",
            |sample| {
                (sample % 2000..sample % 2000 + 2000)
                    .map(|row| probes::row(second[probes::row(left[row % 2_000])]))
                    .collect::<Vec<_>>()
            },
            |sample, actual| {
                let expected: Vec<_> = (sample % 2000..sample % 2000 + 2000)
                    .map(|row| {
                        if cross {
                            (((row + 17) % 2_000) * 3 + 11) % 2_000
                        } else {
                            (row + 34) % 2_000
                        }
                    })
                    .collect();
                assert_eq!(actual, expected);
            },
        );
    }
    let labels = (0..1_000).map(|id| id % 32).collect::<Vec<_>>();
    let memo = (0..32).map(|label| label % 3 == 0).collect::<Vec<_>>();
    run.measure(
        "F4",
        "Check 1,000 label identifiers in a memo table",
        |sample| {
            labels
                .iter()
                .cycle()
                .skip(sample % 32)
                .take(1000)
                .filter(|id| probes::memo(memo[**id]))
                .count()
        },
        |sample, actual| {
            assert_eq!(
                actual,
                (0..1000)
                    .map(|i| ((i + sample % 32) % 1000) % 32)
                    .filter(|id| id % 3 == 0)
                    .count()
            )
        },
    );

    let event_memo: [bool; 16] = std::array::from_fn(|pair| pair / 4 == pair % 4);
    run.measure(
        "F5-native",
        "One accepted event through a row read, memo check, row write and tally",
        |sample| {
            let mut tally = 0;
            let mut row = probes::row(sample as u64);
            let desired = (sample + 4) as u64;
            let memo = black_box(&event_memo);
            let accepted = event(&mut row, &mut tally, desired, |pair| {
                probes::memo(memo[pair])
            });
            probes::written(usize::from(accepted));
            (accepted, row, tally)
        },
        |sample, actual| assert_eq!(actual, (true, (sample + 4) as u64, 1)),
    );

    let mut query = db.prepare_cached("SELECT id,value FROM sample ORDER BY id")?;
    run.measure(
        "F10",
        "Load 10,000 SQLite rows to separate columns",
        |_| {
            query
                .query_map([], |row| Ok(probes::row((row.get(0)?, row.get(1)?))))
                .unwrap()
                .map(|row| row.unwrap())
                .unzip::<usize, usize, Vec<usize>, Vec<usize>>()
        },
        |_, (keys, values)| {
            assert_eq!(keys.len(), ROWS);
            assert!(
                keys.into_iter()
                    .zip(values)
                    .enumerate()
                    .all(|(index, (id, value))| id == index && value == index * 3)
            );
        },
    );
    let left = (0..run.samples)
        .map(|index| (17_u64, index as u64))
        .collect::<Vec<_>>();
    let right = (0..run.samples)
        .map(|index| (17_u64, index as u64 + index as u64 % 2))
        .collect::<Vec<_>>();
    run.measure(
        "F11",
        "Compare two stored position tuples",
        |sample| black_box(left[sample]) == black_box(right[sample]),
        |sample, equal| assert_eq!(equal, sample % 2 == 0),
    );

    let index = data.iter().copied().collect::<BTreeMap<_, _>>();
    run.measure(
        "F12",
        "Read 50 entries by key range and apply to a 50-row window",
        |sample| {
            let offset = start(sample);
            let mut window = [0; WINDOW];
            for (id, value) in index.range(offset..offset + WINDOW) {
                window[*id - offset] = probes::entry(*value);
            }
            window
        },
        |sample, actual| {
            for (index, value) in actual.into_iter().enumerate() {
                assert_eq!(value, (index + start(sample)) * 3);
            }
        },
    );

    let stores = (0..100)
        .map(|space| {
            (0..100)
                .map(|id| (space * 100 + id, (space + id) % 32))
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    for (fanout, floor) in [(100, "F13"), (20, "F13-20")] {
        run.measure(
            floor,
            &format!("{fanout} array lookups across worker threads with label checks"),
            |sample| {
                thread::scope(|scope| {
                    let memo = &memo;
                    let barrier = std::sync::Arc::new(std::sync::Barrier::new(fanout));
                    stores[..fanout]
                        .iter()
                        .map(|storage| {
                            let barrier = barrier.clone();
                            scope.spawn(move || {
                                barrier.wait();
                                let (value, label) = probes::row(storage[sample % 100]);
                                let allowed = probes::memo(memo[label]);
                                ((value, label, allowed), probes::take_local())
                            })
                        })
                        .collect::<Vec<_>>()
                        .into_iter()
                        .map(|worker| {
                            let (result, counts) = worker.join().unwrap();
                            probes::merge_local(counts);
                            result
                        })
                        .collect::<Vec<_>>()
                })
            },
            |sample, actual| {
                assert_eq!(actual.len(), fanout);
                for (space, result) in actual.into_iter().enumerate() {
                    let label = (space + sample % 100) % 32;
                    assert_eq!(result, (space * 100 + sample % 100, label, label % 3 == 0));
                }
            },
        );
    }
    run.measure(
        "F14",
        "Mint 1,000 domain-separated HMAC-SHA256 identifiers with a fixed test key",
        |sample| {
            (0_u64..1_000)
                .map(|ordinal| {
                    let mut hash = Hmac::<Sha256>::new_from_slice(b"floor-test-key").unwrap();
                    hash.update(b"cf-row-floor\0");
                    hash.update(&(sample as u64).to_le_bytes());
                    hash.update(&ordinal.to_le_bytes());
                    probes::identifier(<[u8; 32]>::from(hash.finalize().into_bytes()))
                })
                .collect::<Vec<_>>()
        },
        |sample, identifiers| {
            let expected: Vec<_> = (0_u64..1_000)
                .map(|ordinal| {
                    let data = [
                        b"cf-row-floor\0".as_slice(),
                        &(sample as u64).to_le_bytes(),
                        &ordinal.to_le_bytes(),
                    ]
                    .concat();
                    let mut mac = Hmac::<Sha256>::new_from_slice(b"floor-test-key").unwrap();
                    mac.update(&data);
                    <[u8; 32]>::from(mac.finalize().into_bytes())
                })
                .collect();
            assert_eq!(identifiers, expected);
        },
    );
    Ok(())
}

fn file_floors(run: &Run, scratch: &Path) -> Result<()> {
    for (floor, width, rows) in [
        ("F6", 1, "one data row"),
        ("F7", 100, "100 data rows"),
        ("F7-51", 51, "50 export rows and their watermark"),
    ] {
        if !run.includes(floor) {
            continue;
        }
        let mut db = seed(&scratch.join(format!("{floor}.sqlite")), 100, 0)?;
        let verify = Connection::open(scratch.join(format!("{floor}.sqlite")))?;
        // The second connection reads the committed snapshot outside the clock.
        run.measure(
            floor,
            &format!("One WAL FULL transaction for {rows} plus one log row"),
            |sample| {
                write(&mut db, sample + 300, width).unwrap();
                sample + 300
            },
            |_, revision| verify_write(&verify, revision, width),
        );
    }
    if run.includes("F8") {
        let left_path = scratch.join("left.sqlite");
        let right_path = scratch.join("right.sqlite");
        let mut left = seed(&left_path, 1, 0)?;
        let mut right = seed(&right_path, 1, 0)?;
        let verify_left = Connection::open(left_path)?;
        let verify_right = Connection::open(right_path)?;
        run.measure(
            "F8",
            "Two sequential WAL FULL transactions in different files",
            |sample| {
                write(&mut left, sample + 300, 1).unwrap();
                write(&mut right, sample + 300, 1).unwrap();
                sample + 300
            },
            |_, revision| {
                verify_write(&verify_left, revision, 1);
                verify_write(&verify_right, revision, 1);
            },
        );
    }
    let parallel = [
        (3, "F9-parallel-3"),
        (20, "F9-parallel-20"),
        (100, "F9-parallel"),
    ];
    if !run.includes("F9-single") && !parallel.iter().any(|(_, name)| run.includes(name)) {
        return Ok(());
    }
    let files = (0..100)
        .map(|index| scratch.join(format!("open-{index}.sqlite")))
        .collect::<Vec<_>>();
    for (file, path) in files.iter().enumerate() {
        seed(path, 100, file * 300)?;
    }
    fn open(path: &Path, id: usize) -> usize {
        let conn =
            Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        conn.query_row("SELECT value FROM sample WHERE id=?1", [id], |row| {
            row.get(0)
        })
        .unwrap()
    }
    run.measure(
        "F9-single",
        "Open one closed SQLite file and read one indexed key; OS cache residency uncontrolled",
        |sample| probes::row(open(&files[sample % files.len()], sample % 100)),
        |sample, actual| assert_eq!(actual, (sample % files.len()) * 300 + (sample % 100) * 3),
    );
    for (fanout, floor) in parallel {
        run.measure(
            floor,
            &format!(
                "Open {fanout} closed SQLite files on concurrent threads and read one indexed key per file; OS cache residency uncontrolled"
            ),
            |sample| {
                thread::scope(|scope| {
                    let barrier = std::sync::Arc::new(std::sync::Barrier::new(fanout));
                    files[..fanout]
                        .iter()
                        .map(|file| {
                            let barrier = barrier.clone();
                            scope.spawn(move || {
                                barrier.wait();
                                open(file, sample % 100)
                            })
                        })
                        .collect::<Vec<_>>()
                        .into_iter()
                        .map(|worker| probes::row(worker.join().unwrap()))
                        .collect::<Vec<_>>()
                })
            },
            |sample, actual| {
                assert_eq!(actual.len(), fanout);
                for (file, result) in actual.into_iter().enumerate() {
                    assert_eq!(result, file * 300 + (sample % 100) * 3);
                }
            },
        );
    }
    Ok(())
}

const STORE_FLOORS: &[&str] = &[
    "F1-sqlite",
    "F1-memory",
    "F2-200",
    "F2-1000",
    "F3-single",
    "F3-cross",
    "F4",
    "F5-native",
    "F6",
    "F7",
    "F7-51",
    "F8",
    "F9-single",
    "F9-parallel",
    "F9-parallel-3",
    "F9-parallel-20",
    "F10",
    "F11",
    "F12",
    "F13",
    "F13-20",
    "F14",
    "F18",
    "F19",
    "F20",
    "F21",
    "F22",
    "F23",
];

const MEMORY_FLOORS: [&str; 7] = ["F38", "F39", "F40", "F40-swap", "F41", "F42", "F43"];

fn run_selected(run: &Run) -> Result<()> {
    if run.includes("F42") {
        viewers::measure(run)?;
    }
    interactions::run(run)?;
    wave::run(run);
    if !run.selectors.is_empty()
        && run
            .selectors
            .iter()
            .all(|key| MEMORY_FLOORS.contains(&key.as_str()))
    {
        return Ok(());
    }
    static INSTALL: std::sync::Once = std::sync::Once::new();
    INSTALL.call_once(probes::install);
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let scratch =
        Scratch(std::env::temp_dir().join(format!("row-floors-{}-{stamp}", std::process::id())));
    fs::create_dir(&scratch.0)?;
    native_reads(run, &scratch.0)?;
    file_floors(run, &scratch.0)?;
    text::run(run, &scratch.0)?;
    vector::run(run, &scratch.0)?;
    indexed_vector::run(run, &scratch.0)
}

pub(super) fn run() -> Result<()> {
    let (samples, selectors) = parse_args(std::env::args().skip(1))?;
    run_selected(&Run {
        samples,
        selectors,
        emit: &|record| println!("{record}"),
        checkout: Checkout::read(),
    })
}

/// Read the sample count and the floor selectors from the command line.
fn parse_args(mut args: impl Iterator<Item = String>) -> Result<(usize, Vec<String>)> {
    let mut samples = 300;
    let mut selectors = Vec::new();
    let mut pending = args.next();
    if pending.as_deref() == Some("--samples") {
        samples = args.next().ok_or("--samples requires a number")?.parse()?;
        pending = args.next();
    }
    for key in pending.into_iter().chain(args) {
        if !STORE_FLOORS
            .iter()
            .chain(&MEMORY_FLOORS)
            .any(|name| selects(&key, name))
            && ![18, 19, 20, 22, 23].into_iter().any(|floor| {
                [10, 1000].into_iter().any(|classes| {
                    [10_000, 100_000]
                        .into_iter()
                        .any(|size| key == format!("F{floor}-{size}-{classes}-classes"))
                })
            })
        {
            return Err(format!("unknown native floor: {key}").into());
        }
        selectors.push(key);
    }
    if samples < 300 {
        return Err("at least 300 samples are required".into());
    }
    Ok((samples, selectors))
}

#[cfg(test)]
fn collect_floors(selectors: Vec<String>) -> Result<BTreeMap<String, serde_json::Value>> {
    use std::cell::RefCell;

    let records = RefCell::new(BTreeMap::new());
    run_selected(&Run {
        samples: 2,
        selectors,
        emit: &|record| {
            let name = record["floor"].as_str().unwrap().to_owned();
            assert!(records.borrow_mut().insert(name, record).is_none());
        },
        checkout: Checkout::read(),
    })?;
    Ok(records.into_inner())
}

#[test]
fn native_floors_agree_with_their_oracles() -> Result<()> {
    let records = collect_floors(Vec::new())?;
    assert!(!records.contains_key("F42"));
    for (floor, counter, count) in [
        ("F7", "rowsWritten", 100),
        ("F7-51", "rowsWritten", 51),
        ("F9-single", "rowsRead", 1),
        ("F9-parallel-3", "rowsRead", 3),
        ("F9-parallel-20", "rowsRead", 20),
        ("F9-parallel", "rowsRead", 100),
        ("F38", "signaturesVerified", 1),
        ("F39", "rowsWritten", 1),
        ("F40", "rowsRead", 4),
        ("F40", "rowsWritten", 3),
        ("F40-swap", "rowsRead", 0),
        ("F40-swap", "rowsWritten", 0),
        ("F41", "digestsComputed", 2),
        ("F43", "rowsWritten", 32),
        ("F43", "frames", 4),
    ] {
        let record = &records[floor];
        assert_eq!(record["count"], 2);
        assert_eq!(record["naiveCheck"], true);
        let samples = record["samples"].as_array().unwrap();
        assert_eq!(samples.len(), 2);
        for value in samples
            .iter()
            .chain([&record["medianMs"], &record["p95Ms"]])
        {
            let ms = value.as_f64().unwrap();
            assert!(ms.is_finite() && ms >= 0.0);
        }
        let counts = &record["counts"];
        assert_eq!(
            counts[counter],
            json!({"min": count, "max": count}),
            "{floor}"
        );
        let syncs = usize::from(floor.starts_with("F7"));
        assert_eq!(
            counts["syncs"],
            json!({"min": syncs, "max": syncs}),
            "{floor}"
        );
    }
    Ok(())
}

#[test]
fn explicit_f42_emits_only_the_viewer_memory_measurement() -> Result<()> {
    let records = collect_floors(vec!["F42".into()])?;
    assert_eq!(records.len(), 1);
    let memory = &records["F42"];
    assert_eq!(memory["count"], 1);
    assert!(memory.get("samples").is_none());
    assert!(memory["arenaBytes"].as_u64().unwrap() > 0);
    assert!(memory["residentBytes"].is_u64());
    assert_eq!(memory["naiveCheck"], true);
    assert_eq!(
        memory["counts"],
        json!({
            "viewerClasses": 16, "sharedRows": 10000, "windowRows": 50, "bindings": 2
        })
    );
    Ok(())
}

#[test]
fn gate_a_selectors_exclude_the_cold_chain_variants() {
    for (key, expected) in [
        ("F7", vec!["F7"]),
        ("F7-51", vec!["F7-51"]),
        ("F9", vec!["F9-single", "F9-parallel", "F9-parallel-20"]),
        ("F9-parallel-3", vec!["F9-parallel-3"]),
    ] {
        let selected: Vec<_> = STORE_FLOORS
            .iter()
            .copied()
            .filter(|floor| selects(key, floor))
            .collect();
        assert_eq!(selected, expected, "{key}");
    }
}

#[test]
fn arguments_select_floors_and_a_sample_count() -> Result<()> {
    let parse = |args: &[&str]| parse_args(args.iter().map(|arg| arg.to_string()));
    assert_eq!(parse(&[])?, (300, vec![]));
    assert_eq!(
        parse(&["--samples", "500", "F1-sqlite", "F18-10000-10-classes"])?,
        (500, vec!["F1-sqlite".into(), "F18-10000-10-classes".into()])
    );
    for (args, error) in [
        (&["F99"][..], "unknown native floor: F99"),
        (
            &["F18-500-10-classes"],
            "unknown native floor: F18-500-10-classes",
        ),
        (&["--samples", "299"], "at least 300 samples are required"),
        (&["--samples"], "--samples requires a number"),
        (&["--samples", "many"], "invalid digit found in string"),
    ] {
        assert_eq!(parse(args).unwrap_err().to_string(), error, "{args:?}");
    }
    Ok(())
}
