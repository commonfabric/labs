#[cfg(feature = "sqlite-vec-floor")]
mod indexed_vector;
mod text;
mod vector;

use commonfabric_core_floors::event;
use rusqlite::{Connection, params};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    hint::black_box,
    path::{Path, PathBuf},
    thread,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const ROWS: usize = 10_000;
const WINDOW: usize = 50;

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn measure<T>(
    floor: &str,
    samples: usize,
    detail: &str,
    operation: impl FnMut(usize) -> T,
    verify: impl FnMut(usize, T),
) {
    measure_batch(floor, samples, 1, detail, operation, verify);
}

fn measure_batch<T>(
    floor: &str,
    samples: usize,
    operations: usize,
    detail: &str,
    mut operation: impl FnMut(usize) -> T,
    mut verify: impl FnMut(usize, T),
) {
    let mut raw = Vec::with_capacity(samples);
    for sample in 0..samples {
        let start = Instant::now();
        let result = black_box(operation(black_box(sample)));
        raw.push(start.elapsed().as_secs_f64() * 1000.0 / operations as f64);
        verify(sample, result);
    }
    let mut rank = raw.clone();
    rank.sort_unstable_by(f64::total_cmp);
    println!(
        "{}",
        json!({
            "floor":floor,"count":samples,"operationsPerSample":operations,"medianMs":(rank[(samples-1)/2]+rank[samples/2])/2.0,
            "p95Ms":rank[(samples*95).div_ceil(100)-1],"samples":raw,"endpoint":detail,
            "eligibility":"local diagnostic; no reference-hardware or stable-media validation"
        })
    );
}

fn connect(path: &Path) -> rusqlite::Result<Connection> {
    let db = Connection::open(path)?;
    db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA fullfsync=ON;")?;
    let sync: i64 = db.query_row("PRAGMA synchronous", [], |row| row.get(0))?;
    let full: i64 = db.query_row("PRAGMA fullfsync", [], |row| row.get(0))?;
    let journal: String = db.query_row("PRAGMA journal_mode", [], |row| row.get(0))?;
    assert_eq!((sync, full, journal.as_str()), (2, 1, "wal"));
    Ok(db)
}

fn seed(path: &Path, size: usize) -> rusqlite::Result<Connection> {
    let mut db = connect(path)?;
    db.execute_batch(
        "CREATE TABLE sample (id INTEGER PRIMARY KEY, value INTEGER NOT NULL);
         CREATE TABLE log (turn INTEGER PRIMARY KEY, width INTEGER NOT NULL);",
    )?;
    let tx = db.transaction()?;
    {
        let mut insert = tx.prepare("INSERT INTO sample VALUES(?1,?2)")?;
        for index in 0..size {
            insert.execute(params![index, index * 3])?;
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
            assert_eq!(change.execute(params![revision, row])?, 1);
        }
    }
    tx.execute("INSERT INTO log VALUES (?1,?2)", params![revision, width])?;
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

fn native_reads(samples: usize, scratch: &Path) -> Result<()> {
    let db = seed(&scratch.join("lookup.sqlite"), ROWS)?;
    let data: Vec<_> = (0..ROWS).map(|id| (id, id * 3)).collect();
    let start = |sample| sample % (ROWS - WINDOW);
    let mut query =
        db.prepare_cached("SELECT id,value FROM sample WHERE id>=?1 ORDER BY id LIMIT 50")?;
    measure(
        "F1-sqlite",
        samples,
        "Indexed 50-row window in SQLite",
        |sample| {
            query
                .query_map([start(sample)], |row| Ok((row.get(0)?, row.get(1)?)))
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
    measure(
        "F1-memory",
        samples,
        "Indexed 50-row window in memory",
        |sample| {
            let index = data.partition_point(|(key, _)| *key < start(sample));
            data[index..index + WINDOW].to_vec()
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
        measure(
            &floor,
            samples,
            "One filter and window pass over columns",
            |sample| {
                let mut window = Vec::with_capacity(50);
                for value in columns.iter().copied() {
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
    let next = (0..1_000).rev().collect::<Vec<_>>();
    let joined = (0..2_000).rev().collect::<Vec<_>>();
    let route = (0..1_000).collect::<Vec<_>>();
    measure(
        "F3-single",
        samples,
        "Two-hop walk covering 2,000 rows in one column set",
        |_| {
            route
                .iter()
                .map(|index| joined[joined[*index]])
                .collect::<Vec<_>>()
        },
        |_, actual| assert_eq!(actual, route),
    );
    measure(
        "F3-cross",
        samples,
        "Two-hop walk covering 2,000 rows in two column sets",
        |_| next.iter().map(|index| next[*index]).collect::<Vec<_>>(),
        |_, actual| assert_eq!(actual, route),
    );

    let labels = (0..1_000).map(|id| id % 32).collect::<Vec<_>>();
    let memo = (0..32).map(|label| label % 3 == 0).collect::<Vec<_>>();
    let expected = labels.iter().filter(|id| **id % 3 == 0).count();
    measure(
        "F4",
        samples,
        "Check 1,000 label identifiers in a memo table",
        |_| labels.iter().filter(|id| memo[**id]).count(),
        |_, actual| assert_eq!(actual, expected),
    );

    const TRIAL_BATCH: usize = 1_000;
    measure_batch(
        "F5-native",
        samples,
        TRIAL_BATCH,
        "One authored event through lookup, policy memo, write and tally; amortized over 1,000 calls",
        |index| {
            let mut tally = index as u64;
            let mut row = index as u64 + 2;
            let memo = black_box(&[true; 16]);
            for offset in 0..TRIAL_BATCH as u64 {
                black_box(event(&mut row, &mut tally, index as u64 + offset, memo));
            }
            (row, tally)
        },
        |index, actual| assert_eq!(actual, (index as u64 + 999, index as u64 + 1_000)),
    );

    let mut query = db.prepare_cached("SELECT id,value FROM sample ORDER BY id")?;
    measure(
        "F10",
        samples,
        "Load 10,000 SQLite rows to separate columns",
        |_| {
            query
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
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
    let left = (0..samples)
        .map(|index| (17_u64, index as u64))
        .collect::<Vec<_>>();
    let right = (0..samples)
        .map(|index| (17_u64, index as u64 + index as u64 % 2))
        .collect::<Vec<_>>();
    measure_batch(
        "F11",
        samples,
        TRIAL_BATCH,
        "Compare two stored position tuples; amortized over 1,000 comparisons",
        |index| {
            (0..TRIAL_BATCH)
                .filter(|_| black_box(left[index]) == black_box(right[index]))
                .count()
        },
        |index, equal| assert_eq!(equal, if index % 2 == 0 { TRIAL_BATCH } else { 0 }),
    );

    let index = data.iter().copied().collect::<BTreeMap<_, _>>();
    measure(
        "F12",
        samples,
        "Read 50 entries by key range and apply to a 50-row window",
        |sample| {
            let offset = start(sample);
            let mut window = [0; WINDOW];
            for (id, value) in index.range(offset..offset + WINDOW) {
                window[*id - offset] = *value;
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
        .map(|space| (0..100).map(|id| (space + id) % 32).collect::<Vec<_>>())
        .collect::<Vec<_>>();
    for (fanout, floor) in [(100, "F13"), (20, "F13-20")] {
        measure(
            floor,
            samples,
            &format!("{fanout} array lookups across worker threads with label checks"),
            |sample| {
                thread::scope(|scope| {
                    let memo = &memo;
                    stores[..fanout]
                        .chunks(10)
                        .map(|chunk| {
                            scope.spawn(move || {
                                chunk
                                    .iter()
                                    .filter(|storage| memo[storage[sample % 100]])
                                    .count()
                            })
                        })
                        .collect::<Vec<_>>()
                        .into_iter()
                        .map(|worker| worker.join().unwrap())
                        .sum::<usize>()
                })
            },
            |sample, actual| {
                assert_eq!(
                    actual,
                    (0..fanout)
                        .filter(|space| (space + sample % 100) % 32 % 3 == 0)
                        .count()
                );
            },
        );
    }
    measure(
        "F14",
        samples,
        "Mint 1,000 domain-separated SHA-256 identifiers",
        |sample| {
            (0_u64..1_000)
                .map(|ordinal| {
                    let mut hash = Sha256::new();
                    hash.update(b"cf-row-floor-v1\0");
                    hash.update(sample.to_le_bytes());
                    hash.update(ordinal.to_le_bytes());
                    <[u8; 32]>::from(hash.finalize())
                })
                .collect::<Vec<_>>()
        },
        |_, identifiers| assert_eq!(identifiers.into_iter().collect::<HashSet<_>>().len(), 1_000),
    );
    Ok(())
}

fn file_floors(samples: usize, scratch: &Path) -> Result<()> {
    for (floor, width) in [("F6", 1), ("F7", 100)] {
        let mut db = seed(&scratch.join(format!("{floor}.sqlite")), 100)?;
        measure(
            floor,
            samples,
            "One SQLite WAL FULL transaction with a log row",
            |sample| write(&mut db, sample + 300, width),
            |_, result| result.unwrap(),
        );
        for sample in 0..samples {
            let recorded: usize = db.query_row(
                "SELECT width FROM log WHERE turn=?1",
                [sample + 300],
                |row| row.get(0),
            )?;
            assert_eq!(recorded, width);
        }
        verify_write(&db, samples - 1 + 300, width);
    }
    let mut left = seed(&scratch.join("left.sqlite"), 1)?;
    let mut right = seed(&scratch.join("right.sqlite"), 1)?;
    measure(
        "F8",
        samples,
        "Two sequential WAL FULL transactions in different files",
        |sample| {
            write(&mut left, sample + 300, 1)?;
            write(&mut right, sample + 300, 1)
        },
        |_, result| result.unwrap(),
    );
    verify_write(&left, samples - 1 + 300, 1);
    verify_write(&right, samples - 1 + 300, 1);
    let files = (0..100)
        .map(|index| scratch.join(format!("open-{index}.sqlite")))
        .collect::<Vec<_>>();
    for path in &files {
        seed(path, 100)?;
    }
    fn open(path: &Path, id: usize) -> usize {
        let conn =
            Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        conn.query_row("SELECT value FROM sample WHERE id=?1", [id], |row| {
            row.get(0)
        })
        .unwrap()
    }
    measure(
        "F9-single",
        samples,
        "Open one closed SQLite file and read one indexed key; OS cache residency uncontrolled",
        |sample| open(&files[0], sample % 100),
        |sample, actual| assert_eq!(actual, (sample % 100) * 3),
    );
    for (fanout, floor) in [(100, "F9-parallel"), (20, "F9-parallel-20")] {
        measure(
            floor,
            samples,
            &format!(
                "Open {fanout} closed SQLite files on concurrent threads and read one indexed key per file; OS cache residency uncontrolled"
            ),
            |sample| {
                thread::scope(|scope| {
                    files[..fanout]
                        .iter()
                        .map(|file| scope.spawn(move || open(file, sample % 100)))
                        .collect::<Vec<_>>()
                        .into_iter()
                        .map(|worker| worker.join().unwrap())
                        .sum::<usize>()
                })
            },
            |sample, actual| assert_eq!(actual, fanout * (sample % 100) * 3),
        );
    }
    Ok(())
}

pub(super) fn run() -> Result<()> {
    let samples = std::env::args()
        .nth(1)
        .as_deref()
        .unwrap_or("300")
        .parse::<usize>()?;
    if samples < 300 {
        return Err("at least 300 samples are required".into());
    }
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let scratch =
        Scratch(std::env::temp_dir().join(format!("row-floors-{}-{stamp}", std::process::id())));
    fs::create_dir(&scratch.0)?;
    match std::env::args().nth(2).as_deref() {
        Some("vector") => vector::run(samples, &scratch.0)?,
        #[cfg(feature = "sqlite-vec-floor")]
        Some("indexed-vector") => indexed_vector::run(samples, &scratch.0)?,
        Some("text") => text::run(samples, &scratch.0)?,
        None => {
            native_reads(samples, &scratch.0)?;
            file_floors(samples, &scratch.0)?;
        }
        Some(_) => return Err("unknown floor group".into()),
    }
    Ok(())
}
