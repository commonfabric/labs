pub(super) mod ffi;

use super::{Result, measure};
use rusqlite::{Connection, params};
use std::{cmp::Ordering, collections::BinaryHeap, fmt::Write, path::Path};

const PER_POLICY: usize = 100_000;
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
            let packed: usize = row.get(1)?;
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

fn prepare(db: &mut Connection, parts: usize) -> Result<()> {
    ffi::register(db)?;
    db.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA synchronous=OFF;
         CREATE VIRTUAL TABLE search USING fts5(body,content='',contentless_delete=1,tokenize='floor_ascii');
         CREATE TABLE stats(part INTEGER PRIMARY KEY, rows INTEGER NOT NULL, tokens INTEGER NOT NULL, matched INTEGER NOT NULL);",
    )?;
    let transaction = db.transaction()?;
    {
        let part_size = PER_POLICY / parts;
        let mut insert = transaction.prepare("INSERT INTO search(rowid,body) VALUES(?1,?2)")?;
        let mut stats = transaction.prepare("INSERT INTO stats VALUES(?1,?2,?3,?4)")?;
        for part in 0..(parts * 2) {
            stats.execute(params![part, part_size, part_size * WORDS, part_size / 10])?;
            for id in part * part_size..(part + 1) * part_size {
                insert.execute(params![id, document(part, terms(id), "unrelated")])?;
            }
        }
    }
    transaction.commit()?;
    let indexed: usize = db.query_row("SELECT count(*) FROM search", [], |row| row.get(0))?;
    assert_eq!(indexed, PER_POLICY * 2);
    Ok(())
}

fn replace(db: &mut Connection, sample: usize) -> rusqlite::Result<()> {
    let matched = sample % 2 == 1;
    let text = document(0, if matched { terms(0) } else { [0; 3] }, "replacement");
    let transaction = db.transaction()?;
    assert_eq!(
        transaction.execute("DELETE FROM search WHERE rowid=0", [])?,
        1
    );
    transaction.execute("INSERT INTO search(rowid,body) VALUES(0,?1)", [text])?;
    let difference = if matched { 1 } else { -1 };
    transaction.execute(
        "UPDATE stats SET matched=matched+?1 WHERE part=0",
        [difference],
    )?;
    transaction.commit()
}

pub(super) fn run(samples: usize, scratch: &Path) -> Result<()> {
    for parts in [10, 1_000] {
        let path = scratch.join(format!("text-{parts}.sqlite"));
        let mut db = Connection::open(&path)?;
        prepare(&mut db, parts)?;
        let mut reference = (0..PER_POLICY)
            .filter(|id| id.is_multiple_of(10))
            .map(|id| {
                let idf = weight(PER_POLICY, PER_POLICY / 10);
                let score = terms(id)
                    .iter()
                    .map(|count| idf * ((*count as f64 * 2.2) / (*count as f64 + 1.2)))
                    .sum();
                Match { id, score }
            })
            .collect::<Vec<_>>();
        reference.sort_unstable();
        reference.truncate(WINDOW);
        measure(
            &format!("F18-{parts}-classes"),
            samples,
            "FTS5 registered class-qualifying ASCII tokenizer, 10,000 matches scored with Rust BM25 and top-20 heap",
            |_| top_20(&db, parts).unwrap(),
            |_, (count, nearest)| {
                assert_eq!(count, PER_POLICY / 10);
                assert_eq!(nearest, reference);
            },
        );

        let verifier = Connection::open(&path)?;
        ffi::register(&verifier)?;
        db.execute_batch("PRAGMA synchronous=FULL; PRAGMA fullfsync=ON;")?;
        assert_eq!(
            db.pragma_query_value(None, "synchronous", |row| row.get::<_, u32>(0))?,
            2
        );
        assert_eq!(
            db.pragma_query_value(None, "fullfsync", |row| row.get::<_, u32>(0))?,
            1
        );
        measure(
            &format!("F22-{parts}-classes"),
            samples,
            "Replace 200 tokens in FTS5 and update class statistics in one SQLite WAL FULL transaction with fullfsync requested",
            |sample| replace(&mut db, sample).unwrap(),
            |sample, ()| {
                let membership: usize = verifier
                    .query_row(
                        "SELECT count(*) FROM search WHERE rowid=0 AND search MATCH ?1",
                        [query(0)],
                        |row| row.get(0),
                    )
                    .unwrap();
                assert_eq!(membership, sample % 2);
                let matches: usize = verifier
                    .query_row("SELECT matched FROM stats WHERE part=0", [], |row| {
                        row.get(0)
                    })
                    .unwrap();
                assert_eq!(matches, PER_POLICY / parts / 10 - 1 + sample % 2);
            },
        );
        verifier.close().map_err(|(_, error)| error)?;
        db.close().map_err(|(_, error)| error)?;
        std::fs::remove_file(path)?;
    }
    Ok(())
}
