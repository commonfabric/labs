pub(super) mod ffi;

use super::{Result, Run, probes};
use rusqlite::{Connection, params};
use std::{cmp::Ordering, collections::BinaryHeap, fmt::Write, path::Path};

const WORDS: usize = 200;
const WINDOW: usize = 20;
const TERM_NAMES: [&str; 3] = ["alpha", "beta", "gamma"];

#[derive(Debug, PartialEq)]
struct Match {
    id: usize,
    score: f64,
}
impl Eq for Match {}
impl PartialOrd for Match {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Match {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .score
            .total_cmp(&self.score)
            .then(self.id.cmp(&other.id))
    }
}

pub(super) fn terms(id: usize) -> [usize; 3] {
    if id.is_multiple_of(10) {
        [1 + id / 10 % 3, 1 + id / 30 % 3, 1 + id / 90 % 3]
    } else {
        [0; 3]
    }
}

pub(super) fn document(part: usize, frequencies: [usize; 3], filler: &str) -> String {
    let mut text = format!("{part:04}|");
    for (term, frequency) in TERM_NAMES.into_iter().zip(frequencies) {
        for _ in 0..frequency {
            write!(text, "{term} ").unwrap();
        }
    }
    for _ in frequencies.into_iter().sum()..WORDS {
        write!(text, "{filler} ").unwrap();
    }
    text
}

fn query(part: usize) -> String {
    format!("c{part:04}alpha AND c{part:04}beta AND c{part:04}gamma")
}

fn weight(rows: usize, matched: usize) -> f64 {
    (1.0 + ((rows - matched) as f64 + 0.5) / (matched as f64 + 0.5)).ln()
}

fn score(frequencies: [usize; 3], idf: f64, length: usize, average: f64) -> f64 {
    let mut score = 0.0;
    for count in frequencies {
        let count = count as f64;
        score += idf * ((count * 2.2) / (count + 1.2 * (0.25 + 0.75 * length as f64 / average)));
    }
    score
}

fn top_20(db: &Connection, parts: usize) -> rusqlite::Result<(usize, Vec<Match>)> {
    let (total, words, matched): (usize, usize, usize) = db.query_row(
        "SELECT sum(rows),sum(tokens),sum(matched) FROM stats WHERE part<?1",
        [parts],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    let idf = weight(total, matched);
    let average = words as f64 / total as f64;
    let mut heap = BinaryHeap::with_capacity(WINDOW);
    let mut count = 0;
    let mut statement =
        db.prepare_cached("SELECT rowid,floor_terms(search) FROM search WHERE search MATCH ?1")?;
    for part in 0..parts {
        let mut rows = statement.query([query(part)])?;
        while let Some(row) = rows.next()? {
            let packed: usize = probes::entry(row.get(1)?);
            let frequencies = [packed & 255, (packed >> 8) & 255, (packed >> 16) & 255];
            let candidate = Match {
                id: row.get(0)?,
                score: score(frequencies, idf, WORDS, average),
            };
            count += 1;
            if heap.len() < WINDOW {
                heap.push(candidate);
            } else if let Some(mut largest) = heap.peek_mut()
                && candidate < *largest
            {
                *largest = candidate;
            }
        }
    }
    Ok((count, heap.into_sorted_vec()))
}

fn prepare(db: &mut Connection, parts: usize, per_policy: usize) -> Result<()> {
    ffi::register(db)?;
    db.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA synchronous=OFF;
         CREATE VIRTUAL TABLE search USING fts5(body,content='',tokenize='floor_ascii');
         INSERT INTO search(search, rank) VALUES('secure-delete', 1);
         CREATE TABLE replaced (id INTEGER PRIMARY KEY, body TEXT NOT NULL);
         CREATE TABLE stats(part INTEGER PRIMARY KEY, rows INTEGER NOT NULL, tokens INTEGER NOT NULL, matched INTEGER NOT NULL);",
    )?;
    let transaction = db.transaction()?;
    {
        let part_size = per_policy / parts;
        let mut insert = transaction.prepare("INSERT INTO search(rowid,body) VALUES(?1,?2)")?;
        let mut stats = transaction.prepare("INSERT INTO stats VALUES(?1,?2,?3,?4)")?;
        for part in 0..(parts * 2) {
            stats.execute(params![part, part_size, part_size * WORDS, part_size / 10])?;
            for id in part * part_size..(part + 1) * part_size {
                insert.execute(params![id, document(part, terms(id), "unrelated")])?;
            }
        }
    }
    transaction.execute(
        "INSERT INTO replaced VALUES(0,?1)",
        [document(0, terms(0), "unrelated")],
    )?;
    transaction.commit()?;
    let indexed: usize = db.query_row("SELECT count(*) FROM search", [], |row| row.get(0))?;
    assert_eq!(indexed, per_policy * 2);
    Ok(())
}

fn replace(db: &Connection, sample: usize) -> rusqlite::Result<()> {
    let matched = sample % 2 == 1;
    let text = document(0, if matched { [10; 3] } else { [0; 3] }, "replacement");
    let transaction = db.unchecked_transaction()?;
    let previous: String =
        probes::row(
            transaction.query_row("SELECT body FROM replaced WHERE id=0", [], |row| row.get(0))?,
        );
    let previously_matched = previous[5..]
        .split_ascii_whitespace()
        .any(|word| word == "alpha");
    probes::index_write(transaction.execute(
        "INSERT INTO search(search,rowid,body) VALUES('delete',0,?1)",
        [previous],
    )?);
    probes::index_write(
        transaction.execute("INSERT INTO search(rowid,body) VALUES(0,?1)", [&text])?,
    );
    probes::written(transaction.execute("UPDATE replaced SET body=?1 WHERE id=0", [&text])?);
    let difference = i32::from(matched) - i32::from(previously_matched);
    probes::index_write(transaction.execute(
        "UPDATE stats SET matched=matched+?1 WHERE part=0",
        [difference],
    )?);
    transaction.commit()
}

pub(super) fn run(run: &Run, scratch: &Path) -> Result<()> {
    for (per_policy, parts) in [(10_000, 10), (100_000, 10), (100_000, 1000)] {
        let suffix = format!("{per_policy}-{parts}-classes");
        let search = format!("F18-{suffix}");
        let update = format!("F22-{suffix}");
        if !run.includes(&search) && !run.includes(&update) {
            continue;
        }
        // Correctness tests run the same class layout with ten rows per class.
        let per_policy = if run.samples < 300 {
            parts * 10
        } else {
            per_policy
        };
        let path = scratch.join(format!("text-{parts}.sqlite"));
        let mut db = Connection::open(&path)?;
        prepare(&mut db, parts, per_policy)?;
        let reference = [false, true].map(|matched| {
            let matches = per_policy / 10 - 1 + usize::from(matched);
            let idf = weight(per_policy, matches);
            let mut rows = (0..per_policy)
                .filter(|id| id.is_multiple_of(10) && (*id != 0 || matched))
                .map(|id| {
                    let frequencies = if id == 0 { [10; 3] } else { terms(id) };
                    let score = frequencies
                        .iter()
                        .map(|count| idf * ((*count as f64 * 2.2) / (*count as f64 + 1.2)))
                        .sum();
                    Match { id, score }
                })
                .collect::<Vec<_>>();
            rows.sort_unstable();
            rows.truncate(WINDOW);
            (matches, rows)
        });
        run.measure_prepared(
            &search,
            "FTS5 class-qualified ASCII search with Rust BM25 and a top-20 heap after an untimed input change",
            |sample| replace(&db, sample).unwrap(),
            |_| top_20(&db, parts).unwrap(),
            |sample, actual| assert_eq!(&actual, &reference[sample % 2]),
        );

        let verifier = Connection::open(&path)?;
        ffi::register(&verifier)?;
        run.measure(
            &update,
            "One FTS5 secure-delete and replacement with class statistics in a transaction without sync",
            |sample| replace(&db, sample).unwrap(),
            |sample, ()| {
                let membership: usize = verifier
                    .query_row(
                        "SELECT count(*) FROM search WHERE rowid=0 AND search MATCH ?1",
                        [query(0)],
                        |row| row.get(0),
                    )
                    .unwrap();
                assert_eq!(membership, sample % 2);
                let counts: (usize, usize, usize) = verifier.query_row(
                    "SELECT rows,tokens,matched FROM stats WHERE part=0", [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                ).unwrap();
                assert_eq!(counts, (per_policy / parts, per_policy / parts * WORDS, per_policy / parts / 10 - 1 + sample % 2));
                let body: String = verifier.query_row("SELECT body FROM replaced WHERE id=0", [], |row| row.get(0)).unwrap();
                assert_eq!(body[5..].split_whitespace().count(), WORDS);
                assert_eq!(body[5..].split_whitespace().filter(|word| *word == "alpha").count(), (sample % 2) * 10);
                assert_eq!(verifier.query_row(
                    "SELECT count(*) FROM search WHERE rowid=0 AND search MATCH 'c0000replacement'",
                    [], |row| row.get::<_, usize>(0),
                ).unwrap(), 1);
            },
        );
        verifier.close().map_err(|(_, error)| error)?;
        db.close().map_err(|(_, error)| error)?;
        std::fs::remove_file(path)?;
    }
    Ok(())
}
