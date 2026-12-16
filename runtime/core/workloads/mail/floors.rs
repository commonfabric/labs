//! Floor experiments for a mirrored mail store at its design size.
//!
//! Each experiment is one operation written by hand in SQLite, with no
//! engine, in the layout the specification gives a store: a row table with
//! the indexes a plan declares, large values in a table of their own, and a
//! contentless text index with secure deletion (SEARCH-18). Where the
//! specification leaves a design open, the
//! program runs each candidate and prints them side by side. It prints one
//! JSON line per figure.
//!
//! The three modes run in processes of their own, in this order: `fill`
//! writes the store, `read` takes the read figures and the memory of a
//! process that has only read, and `write` takes the write figures.

// The workload's driver calls the one method of the generator that this
// program does not.
#[allow(dead_code)]
#[path = "generate.rs"]
mod generate;

use std::{
    path::{Path, PathBuf},
    time::Instant,
};

use generate::{Generator, Message, Shape};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const USAGE: &str = "mail-floors fill|read|write --work DIR [--messages 215000] \
[--body-bytes 7300] [--seed 1] [--batch 1000]";

const SCHEMA: &str = "
CREATE TABLE messages (
    id INTEGER PRIMARY KEY,
    conversation INTEGER NOT NULL,
    key TEXT NOT NULL,
    sent_at INTEGER NOT NULL,
    sender TEXT NOT NULL,
    from_me INTEGER NOT NULL,
    subject TEXT NOT NULL,
    snippet TEXT NOT NULL
);
CREATE UNIQUE INDEX messages_key ON messages(key);
CREATE INDEX messages_sent ON messages(sent_at DESC);
CREATE INDEX messages_conversation ON messages(conversation, sent_at DESC);
CREATE INDEX messages_sender ON messages(sender);
CREATE INDEX messages_sender_sent ON messages(sender, sent_at DESC);
CREATE TABLE bodies (id INTEGER PRIMARY KEY, body TEXT NOT NULL);
CREATE TABLE conversations (
    id INTEGER PRIMARY KEY,
    latest_at INTEGER NOT NULL,
    latest INTEGER NOT NULL,
    n INTEGER NOT NULL
);
CREATE INDEX conversations_latest ON conversations(latest_at DESC);
CREATE VIRTUAL TABLE search USING fts5(
    subject, body, sender,
    content='',
    tokenize='unicode61 remove_diacritics 1'
);
INSERT INTO search (search, rank) VALUES ('secure-delete', 1);
CREATE TABLE meta (name TEXT PRIMARY KEY, value INTEGER NOT NULL);
";

const COLUMNS: &str = "m.key, m.conversation, m.sender, m.subject, m.snippet, m.sent_at";

struct Options {
    mode: String,
    work: PathBuf,
    messages: u64,
    shape: Shape,
    batch: usize,
}

fn options() -> Result<Options> {
    let mut arguments = std::env::args().skip(1);
    let mut out = Options {
        mode: arguments.next().ok_or(USAGE)?,
        work: PathBuf::new(),
        messages: 215_000,
        shape: Shape::default(),
        batch: 1_000,
    };
    while let Some(name) = arguments.next() {
        let mut value = || arguments.next().ok_or(USAGE);
        match name.as_str() {
            "--work" => out.work = value()?.into(),
            "--messages" => out.messages = value()?.parse()?,
            "--body-bytes" => out.shape.body_bytes = value()?.parse()?,
            "--seed" => out.shape.seed = value()?.parse()?,
            "--batch" => {
                out.batch = value()?.parse()?;
                // A transaction of no messages would never finish the store.
                if out.batch == 0 {
                    return Err(USAGE.into());
                }
            }
            _ => return Err(USAGE.into()),
        }
    }
    if out.work.as_os_str().is_empty() {
        return Err(USAGE.into());
    }
    Ok(out)
}

/// Opens the store with commits that reach stable media and a 64 MiB cache.
fn open(path: &Path) -> rusqlite::Result<Connection> {
    let db = Connection::open(path)?;
    db.execute_batch(
        "PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA fullfsync=ON; \
         PRAGMA checkpoint_fullfsync=ON; PRAGMA cache_size=-65536;",
    )?;
    Ok(db)
}

/// Which derived state a write keeps current.
#[derive(Clone, Copy)]
struct Upkeep {
    text: bool,
    conversations: bool,
}

const FULL: Upkeep = Upkeep {
    text: true,
    conversations: true,
};

/// Writes the messages in one transaction with one sync.
fn write(db: &mut Connection, messages: &[Message], upkeep: Upkeep) -> rusqlite::Result<()> {
    let tx = db.transaction()?;
    insert(&tx, messages, upkeep)?;
    tx.commit()
}

fn insert(
    tx: &rusqlite::Transaction,
    messages: &[Message],
    upkeep: Upkeep,
) -> rusqlite::Result<()> {
    {
        let mut header = tx.prepare_cached("INSERT INTO messages VALUES (?,?,?,?,?,?,?,?)")?;
        let mut body = tx.prepare_cached("INSERT INTO bodies VALUES (?,?)")?;
        let mut text = tx
            .prepare_cached("INSERT INTO search (rowid, subject, body, sender) VALUES (?,?,?,?)")?;
        let mut conversation = tx.prepare_cached(
            "INSERT INTO conversations VALUES (?1, ?2, ?3, 1) ON CONFLICT(id) DO UPDATE SET \
             n = n + 1, \
             latest = CASE WHEN excluded.latest_at >= latest_at THEN excluded.latest \
                 ELSE latest END, \
             latest_at = max(latest_at, excluded.latest_at)",
        )?;
        for m in messages {
            header.execute(params![
                m.ordinal,
                m.conversation,
                m.key,
                m.sent_at,
                m.sender,
                m.from_me,
                m.subject,
                m.snippet
            ])?;
            body.execute(params![m.ordinal, m.body])?;
            if upkeep.text {
                text.execute(params![m.ordinal, m.subject, m.body, m.sender])?;
            }
            if upkeep.conversations {
                conversation.execute(params![m.conversation, m.sent_at, m.ordinal])?;
            }
        }
    }
    Ok(())
}

/// Times in milliseconds.
#[derive(Default)]
struct Series {
    ms: Vec<f64>,
    rows: Vec<usize>,
}

impl Series {
    fn percentile(&self, fraction: f64) -> f64 {
        let mut ordered = self.ms.clone();
        ordered.sort_by(f64::total_cmp);
        ordered[((ordered.len() as f64 * fraction) as usize).min(ordered.len() - 1)]
    }

    fn typical_rows(&self) -> usize {
        let mut ordered = self.rows.clone();
        ordered.sort_unstable();
        ordered[ordered.len() / 2]
    }
}

fn round(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

fn emit(figure: &str, messages: u64, mut fields: Value) {
    let map = fields.as_object_mut().unwrap();
    map.insert("figure".into(), figure.into());
    map.insert("messages".into(), messages.into());
    println!("{fields}");
}

fn report(figure: &str, messages: u64, series: &Series, mut extra: Value) {
    let map = extra.as_object_mut().unwrap();
    map.insert("median_ms".into(), round(series.percentile(0.5)).into());
    // A 95th percentile from fewer than 300 samples is not one.
    if series.ms.len() >= 300 {
        map.insert("p95_ms".into(), round(series.percentile(0.95)).into());
    }
    map.insert("samples".into(), series.ms.len().into());
    if !series.rows.is_empty() {
        map.insert("rows_returned".into(), series.typical_rows().into());
    }
    emit(figure, messages, extra);
}

/// Runs a query and reads every column of every row.
fn run<P: rusqlite::Params>(db: &Connection, sql: &str, parameters: P) -> rusqlite::Result<usize> {
    let mut statement = db.prepare_cached(sql)?;
    let mut rows = statement.query(parameters)?;
    let mut count = 0;
    while let Some(row) = rows.next()? {
        for column in 0..row.as_ref().column_count() {
            std::hint::black_box(row.get_ref(column)?);
        }
        count += 1;
    }
    Ok(count)
}

fn sample<P: rusqlite::Params>(
    db: &Connection,
    sql: &str,
    samples: usize,
    mut parameters: impl FnMut(usize) -> P,
) -> rusqlite::Result<Series> {
    let mut series = Series::default();
    // The first run prepares the statement and is not a sample.
    run(db, sql, parameters(0))?;
    for index in 0..samples {
        let bound = parameters(index + 1);
        let start = Instant::now();
        let rows = run(db, sql, bound)?;
        series.ms.push(start.elapsed().as_secs_f64() * 1000.0);
        series.rows.push(rows);
    }
    Ok(series)
}

/// SplitMix64, for choosing which stored rows a sample reads.
struct Random(u64);

impl Random {
    fn below(&mut self, bound: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (z ^ (z >> 31)) % bound
    }
}

/// The resident memory of this process, in bytes.
fn resident() -> Result<u64> {
    let out = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()?;
    Ok(String::from_utf8(out.stdout)?.trim().parse::<u64>()? * 1024)
}

fn meta(db: &Connection, name: &str) -> rusqlite::Result<u64> {
    db.query_row("SELECT value FROM meta WHERE name = ?", [name], |row| {
        row.get(0)
    })
}

/// The bytes each table and index holds, the text index's tables as one.
fn components(db: &Connection) -> rusqlite::Result<Value> {
    let mut statement = db.prepare("SELECT name, SUM(pgsize) FROM dbstat GROUP BY name")?;
    let mut rows = statement.query([])?;
    let mut out = serde_json::Map::new();
    while let Some(row) = rows.next()? {
        let name: String = row.get(0)?;
        let bytes: u64 = row.get(1)?;
        let name = if name.starts_with("search") {
            "search".to_owned()
        } else {
            name
        };
        let total = out.get(&name).and_then(Value::as_u64).unwrap_or(0) + bytes;
        out.insert(name, total.into());
    }
    Ok(out.into())
}

fn fill(options: &Options) -> Result<()> {
    std::fs::create_dir_all(&options.work)?;
    let path = options.work.join("store.db");
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
    }
    let mut db = open(&path)?;
    db.execute_batch(SCHEMA)?;
    let mut generator = Generator::new(options.shape);
    let total = options.messages;
    let (mut written, mut text, mut seconds) = (0u64, 0u64, 0f64);
    let (mut decile, mut decile_rows, mut decile_text, mut decile_seconds) =
        (1u64, 0u64, 0u64, 0.0);
    let start = Instant::now();
    while written < total {
        let count = options.batch.min((total - written) as usize);
        let batch = generator.by_ref().take(count).collect::<Vec<_>>();
        let bytes = batch.iter().map(|m| m.text_bytes() as u64).sum::<u64>();
        let begun = Instant::now();
        write(&mut db, &batch, FULL)?;
        let spent = begun.elapsed().as_secs_f64();
        written += count as u64;
        text += bytes;
        seconds += spent;
        decile_rows += count as u64;
        decile_text += bytes;
        decile_seconds += spent;
        // One transaction can end several tenths, and each gets its rate.
        let ended = written * 10 >= decile * total;
        while written * 10 >= decile * total {
            emit(
                "fill.decile",
                written,
                json!({
                    "decile": decile,
                    "messages_per_s": (decile_rows as f64 / decile_seconds).round(),
                    "text_mb_per_s": round(decile_text as f64 / 1e6 / decile_seconds),
                }),
            );
            decile += 1;
        }
        if ended {
            (decile_rows, decile_text, decile_seconds) = (0, 0, 0.0);
        }
    }
    db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
    db.execute("INSERT INTO meta VALUES ('messages', ?)", [written])?;
    db.execute("INSERT INTO meta VALUES ('text_bytes', ?)", [text])?;
    db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
    emit(
        "fill.total",
        written,
        json!({
            "rows_per_transaction": options.batch,
            "messages_per_s": (written as f64 / seconds).round(),
            "text_mb_per_s": round(text as f64 / 1e6 / seconds),
            "write_seconds": round(seconds),
            "wall_seconds": round(start.elapsed().as_secs_f64()),
        }),
    );
    let bytes = path.metadata()?.len();
    emit(
        "disk",
        written,
        json!({
            "store_bytes": bytes,
            "text_bytes": text,
            "ratio": round(bytes as f64 / text as f64),
            "components": components(&db)?,
        }),
    );
    Ok(())
}

fn quoted(words: &[&str]) -> String {
    words
        .iter()
        .map(|word| format!("\"{word}\""))
        .collect::<Vec<_>>()
        .join(" ")
}

fn read(options: &Options) -> Result<()> {
    let path = options.work.join("store.db");
    let before = resident()?;
    let window = format!("SELECT {COLUMNS} FROM messages m ORDER BY m.sent_at DESC LIMIT 50");

    // A wake opens the file and answers one window. The operating system's
    // file cache holds the pages, so this is the engine's part of a wake.
    let mut wake = Series::default();
    for _ in 0..300 {
        let start = Instant::now();
        let db = open(&path)?;
        let rows = run(&db, &window, [])?;
        wake.ms.push(start.elapsed().as_secs_f64() * 1000.0);
        wake.rows.push(rows);
    }
    let db = open(&path)?;
    let n = meta(&db, "messages")?;
    report("wake.window", n, &wake, json!({"file_cache": "warm"}));
    let mut random = Random(options.shape.seed ^ 0x5EED);

    report(
        "read.window",
        n,
        &sample(&db, &window, 300, |_| [])?,
        json!({}),
    );
    let with_bodies = format!(
        "SELECT {COLUMNS}, b.body FROM messages m JOIN bodies b ON b.id = m.id \
         ORDER BY m.sent_at DESC LIMIT 50"
    );
    report(
        "read.window_with_bodies",
        n,
        &sample(&db, &with_bodies, 300, |_| [])?,
        json!({}),
    );

    // The rows of one key, newest first: the sender with the most messages.
    let (sender, held): (String, u64) = db.query_row(
        "SELECT sender, count(*) FROM messages GROUP BY sender ORDER BY 2 DESC LIMIT 1",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    for (name, index, samples) in [
        (
            "read.key_window.compound_index",
            "messages_sender_sent",
            300,
        ),
        (
            "read.key_window.equality_index_then_sort",
            "messages_sender",
            30,
        ),
    ] {
        let sql = format!(
            "SELECT {COLUMNS} FROM messages m INDEXED BY {index} WHERE m.sender = ? \
             ORDER BY m.sent_at DESC LIMIT 50"
        );
        report(
            name,
            n,
            &sample(&db, &sql, samples, |_| [sender.as_str()])?,
            json!({"rows_with_key": held}),
        );
    }

    let conversations: u64 = db.query_row("SELECT max(conversation) FROM messages", [], |row| {
        row.get(0)
    })?;
    let thread = format!(
        "SELECT {COLUMNS}, b.body FROM messages m JOIN bodies b ON b.id = m.id \
         WHERE m.conversation = ? ORDER BY m.sent_at"
    );
    report(
        "read.conversation_with_bodies",
        n,
        &sample(&db, &thread, 300, |_| [1 + random.below(conversations)])?,
        json!({}),
    );
    let by_key = format!("SELECT m.id, {COLUMNS} FROM messages m WHERE m.key = ?");
    report(
        "read.by_key",
        n,
        &sample(&db, &by_key, 300, |_| {
            [format!("msg-{:07}", 1 + random.below(n))]
        })?,
        json!({}),
    );

    // The newest message of each of the 50 newest conversations, three ways.
    let anti = format!(
        "SELECT {COLUMNS} FROM messages m WHERE NOT EXISTS (SELECT 1 FROM messages o \
         WHERE o.conversation = m.conversation AND o.sent_at > m.sent_at) \
         ORDER BY m.sent_at DESC LIMIT 50"
    );
    report(
        "read.newest_per_key.walk_order_index",
        n,
        &sample(&db, &anti, 300, |_| [])?,
        json!({"conversations": conversations}),
    );
    let kept = format!(
        "SELECT {COLUMNS} FROM conversations c JOIN messages m ON m.id = c.latest \
         ORDER BY c.latest_at DESC LIMIT 50"
    );
    report(
        "read.newest_per_key.kept_relation",
        n,
        &sample(&db, &kept, 300, |_| [])?,
        json!({"conversations": conversations}),
    );

    // The memory of a process that has served the windows a mail client
    // subscribes to, before any search and before any pass over the rows.
    let grouped = "SELECT conversation, max(sent_at) AS at FROM messages \
                   GROUP BY conversation ORDER BY at DESC LIMIT 50";
    let memory = |figure: &str| -> Result<()> {
        emit(
            figure,
            n,
            json!({
                "resident_bytes_at_start": before,
                "resident_bytes": resident()?,
                "page_cache_bytes": 64 << 20,
            }),
        );
        Ok(())
    };
    memory("memory.after_windows")?;
    report(
        "read.newest_per_key.group_every_row",
        n,
        &sample(&db, grouped, 5, |_| [])?,
        json!({"conversations": conversations}),
    );
    memory("memory.after_a_pass")?;
    search(&db, n, options, &mut random)?;
    memory("memory.after_search")?;
    Ok(())
}

/// The scores of the best `limit` rows of a match expression, best first.
/// FTS5 gives the better row the lower number.
fn best(db: &Connection, expression: &str, limit: usize) -> rusqlite::Result<Vec<f64>> {
    db.prepare_cached("SELECT rank FROM search WHERE search MATCH ? ORDER BY rank LIMIT ?")?
        .query_map(params![expression, limit as i64], |row| row.get(0))?
        .collect()
}

fn any_of(words: &[(String, f64)]) -> String {
    words
        .iter()
        .map(|(word, _)| format!("\"{word}\""))
        .collect::<Vec<_>>()
        .join(" OR ")
}

/// Each distinct word with the most it can add to a row's score, rarest
/// first. FTS5's BM25 gives a word `idf * tf * (k1 + 1) / (tf + ...)`, which
/// stays below `idf * (k1 + 1)`, and gives a word in more than half the rows
/// an `idf` of one millionth.
fn ceilings(db: &Connection, n: u64, words: &[&str]) -> rusqlite::Result<Vec<(String, f64)>> {
    let mut held = vec![];
    for word in words {
        if held.iter().any(|(known, _): &(String, u64)| known == word) {
            continue;
        }
        let rows: Option<u64> = db
            .prepare_cached("SELECT doc FROM temp.search_vocabulary WHERE term = ?")?
            .query_row([word], |row| row.get(0))
            .optional()?;
        held.push((word.to_string(), rows.unwrap_or(0)));
    }
    held.sort_by_key(|(_, rows)| *rows);
    Ok(held
        .into_iter()
        .map(|(word, rows)| {
            let idf = ((n as f64 - rows as f64 + 0.5) / (rows as f64 + 0.5)).ln();
            (word, 2.2 * if idf <= 0.0 { 1e-6 } else { idf })
        })
        .collect())
}

/// The best `limit` rows that hold any of the words, without reading the
/// list of a word that cannot change them. The rows that hold one of the
/// rarest words are scored in full. Where the last of the best of them
/// scores above what the other words together can give a row, no row
/// without a rare word is among the best, and the lists of the other words
/// were read only at the rows the rare words named. Otherwise the next
/// word joins the rare ones. Returns the scores and how many words' lists
/// were read whole.
fn best_skipping(
    db: &Connection,
    words: &[(String, f64)],
    limit: usize,
) -> rusqlite::Result<(Vec<f64>, usize)> {
    for count in 1..words.len() {
        let (rare, frequent) = words.split_at(count);
        let (rare, others) = (any_of(rare), any_of(frequent));
        let mut scores = best(db, &format!("({rare}) AND ({others})"), limit)?;
        scores.extend(best(db, &format!("({rare}) NOT ({others})"), limit)?);
        scores.sort_by(f64::total_cmp);
        scores.truncate(limit);
        let ceiling = frequent.iter().map(|(_, most)| most).sum::<f64>();
        if scores.len() == limit && -scores[limit - 1] > ceiling {
            return Ok((scores, count));
        }
    }
    Ok((best(db, &any_of(words), limit)?, words.len()))
}

/// What a bound on the rows a search returns buys a search for any of its
/// words: every match scored, against the lists of the frequent words
/// skipped. The two give the same scores, which the first queries check.
fn top(db: &Connection, n: u64, figure: &str, queries: &[Vec<(String, f64)>]) -> Result<()> {
    let mut counts = queries
        .iter()
        .take(10)
        .map(|words| {
            db.query_row(
                "SELECT count(*) FROM search WHERE search MATCH ?",
                [any_of(words)],
                |row| row.get::<_, u64>(0),
            )
        })
        .collect::<rusqlite::Result<Vec<_>>>()?;
    counts.sort_unstable();
    let matches = json!({
        "matches_median": counts[counts.len() / 2],
        "matches_max": counts[counts.len() - 1],
    });
    for limit in [50, 1000] {
        let mut every = Series::default();
        let mut skipping = Series::default();
        let mut whole = 0;
        for (index, words) in queries.iter().enumerate() {
            let start = Instant::now();
            let all = best(db, &any_of(words), limit)?;
            every.ms.push(start.elapsed().as_secs_f64() * 1000.0);
            let start = Instant::now();
            let (kept, lists) = best_skipping(db, words, limit)?;
            skipping.ms.push(start.elapsed().as_secs_f64() * 1000.0);
            whole += lists;
            if index < 10 {
                let same = all.len() == kept.len()
                    && all.iter().zip(&kept).all(|(a, b)| (a - b).abs() < 1e-9);
                if !same {
                    return Err(format!("The two searches for {words:?} differ").into());
                }
            }
        }
        let mut extra = matches.clone();
        extra["limit"] = limit.into();
        report(&format!("{figure}.every_match"), n, &every, extra.clone());
        extra["lists_read_whole_mean"] = round(whole as f64 / queries.len() as f64).into();
        report(
            &format!("{figure}.frequent_words_skipped"),
            n,
            &skipping,
            extra,
        );
    }
    Ok(())
}

fn search(db: &Connection, n: u64, options: &Options, random: &mut Random) -> Result<()> {
    let ranked = format!(
        "SELECT {COLUMNS} FROM search JOIN messages m ON m.id = search.rowid \
         WHERE search MATCH ? ORDER BY rank LIMIT 50"
    );
    let unranked = format!(
        "SELECT {COLUMNS} FROM search JOIN messages m ON m.id = search.rowid \
         WHERE search MATCH ? LIMIT 50"
    );
    let matches = |query: &str| -> rusqlite::Result<u64> {
        db.query_row(
            "SELECT count(*) FROM search WHERE search MATCH ?",
            [query],
            |row| row.get(0),
        )
    };

    // One token that one message holds.
    report(
        "search.one_match",
        n,
        &sample(db, &ranked, 300, |_| {
            [quoted(&[&Message::rare_token(1 + random.below(n))])]
        })?,
        json!({"matches": 1}),
    );

    // The first three words of a stored subject, as a person would type.
    let mut subjects = vec![];
    for _ in 0..100 {
        let subject: String = db.query_row(
            "SELECT subject FROM messages WHERE id = ?",
            [1 + random.below(n)],
            |row| row.get(0),
        )?;
        let words = subject.split(' ').take(3).collect::<Vec<_>>();
        subjects.push(quoted(&words));
    }
    let mut counts = subjects
        .iter()
        .take(20)
        .map(|query| matches(query))
        .collect::<rusqlite::Result<Vec<_>>>()?;
    counts.sort_unstable();
    for (name, sql) in [
        ("search.subject_words.ranked", &ranked),
        ("search.subject_words.first_50_unranked", &unranked),
    ] {
        report(
            name,
            n,
            &sample(db, sql, subjects.len() - 1, |index| {
                [subjects[index].clone()]
            })?,
            json!({
                "matches_median": counts[counts.len() / 2],
                "matches_max": counts[counts.len() - 1],
            }),
        );
    }

    // Three of the most frequent words, which nearly every message holds.
    let generator = Generator::new(options.shape);
    let common = generator.common_words(0) + " " + &generator.common_words(17);
    let common = quoted(&common.split(' ').take(3).collect::<Vec<_>>());
    let held = matches(&common)?;
    for (name, sql) in [
        ("search.common_words.ranked", &ranked),
        ("search.common_words.first_50_unranked", &unranked),
    ] {
        report(
            name,
            n,
            &sample(db, sql, 10, |_| [common.clone()])?,
            json!({"matches": held}),
        );
    }

    // The same two searches for the 1,000 best rows.
    let ranked_1000 = ranked.replace("LIMIT 50", "LIMIT 1000");
    report(
        "search.subject_words.ranked_1000",
        n,
        &sample(db, &ranked_1000, 20, |index| [subjects[index].clone()])?,
        json!({}),
    );
    report(
        "search.common_words.ranked_1000",
        n,
        &sample(db, &ranked_1000, 5, |_| [common.clone()])?,
        json!({"matches": held}),
    );

    // The frequent words again, scoring only the newest matches. The window
    // is then the best of the rows scored and not the best of the matches.
    for scored in [1_000, 10_000] {
        let mut series = Series::default();
        for _ in 0..20 {
            let start = Instant::now();
            let mut scores: Vec<f64> = db
                .prepare_cached(
                    "SELECT bm25(search) FROM search WHERE search MATCH ? \
                     ORDER BY rowid DESC LIMIT ?",
                )?
                .query_map(params![common, scored], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            scores.sort_by(f64::total_cmp);
            scores.truncate(50);
            std::hint::black_box(&scores);
            series.ms.push(start.elapsed().as_secs_f64() * 1000.0);
        }
        report(
            "search.common_words.newest_scored",
            n,
            &series,
            // Fewer rows are scored where fewer match than the bound.
            json!({"matches": held, "bound": scored, "scored": held.min(scored as u64)}),
        );
    }

    // A search for any of its words, with and without the bound on the rows
    // it returns put to use.
    db.execute_batch(
        "CREATE VIRTUAL TABLE temp.search_vocabulary USING fts5vocab(main, search, row)",
    )?;
    let mut any = vec![];
    for query in subjects.iter().take(20) {
        let words = query
            .split(' ')
            .map(|word| word.trim_matches('"'))
            .collect::<Vec<_>>();
        any.push(ceilings(db, n, &words)?);
    }
    top(db, n, "search.any.subject_words", &any)?;
    let words = common
        .split(' ')
        .map(|word| word.trim_matches('"'))
        .collect::<Vec<_>>();
    let frequent = ceilings(db, n, &words)?;
    top(db, n, "search.any.common_words", &vec![frequent; 3])?;

    // A prefix that 1,000 tokens begin with, each in one message.
    let prefix = |random: &mut Random| {
        let token = Message::rare_token(1 + random.below(n));
        format!("\"{}\"*", &token[..token.len() - 3])
    };
    let example = prefix(random);
    report(
        "search.prefix.ranked",
        n,
        &sample(db, &ranked, 100, |_| [prefix(random)])?,
        json!({"matches": matches(&example)?}),
    );
    Ok(())
}

/// A source of messages that no stored message collides with.
struct Fresh {
    generator: Generator,
    next: u64,
    /// The stored conversations, which the generator's own numbers follow.
    conversations: u64,
}

impl Fresh {
    fn take(&mut self, count: usize) -> Vec<Message> {
        let mut batch = self.generator.by_ref().take(count).collect::<Vec<_>>();
        for message in &mut batch {
            // The generator numbers its messages and conversations from one,
            // as the store's generator did. The body ends in the token of
            // the generator's ordinal, which a stored message holds.
            let stored = Message::rare_token(message.ordinal);
            self.next += 1;
            if let Some(text) = message.body.strip_suffix(&stored) {
                message.body = format!("{text}{}", Message::rare_token(self.next));
            }
            message.conversation += self.conversations;
            message.ordinal = self.next;
            message.key = format!("new-{}", self.next);
            // Later than every stored message.
            message.sent_at += 10_000_000_000_000;
        }
        batch
    }
}

#[allow(clippy::too_many_arguments)]
fn rate(
    figure: &str,
    n: u64,
    db: &mut Connection,
    fresh: &mut Fresh,
    size: usize,
    rows: usize,
    upkeep: Upkeep,
    round_of_four: usize,
) -> Result<()> {
    let (mut seconds, mut text) = (0.0, 0u64);
    for _ in 0..rows / size {
        let batch = fresh.take(size);
        text += batch.iter().map(|m| m.text_bytes() as u64).sum::<u64>();
        let start = Instant::now();
        write(db, &batch, upkeep)?;
        seconds += start.elapsed().as_secs_f64();
    }
    emit(
        figure,
        n,
        json!({
            "round": round_of_four,
            "rows_per_transaction": size,
            "text_index": upkeep.text,
            "kept_relation": upkeep.conversations,
            "messages_per_s": (rows as f64 / seconds).round(),
            "text_mb_per_s": round(text as f64 / 1e6 / seconds),
            "ms_per_transaction": round(seconds * 1000.0 / (rows / size) as f64),
        }),
    );
    Ok(())
}

fn writes(options: &Options) -> Result<()> {
    let path = options.work.join("store.db");
    let mut db = open(&path)?;
    let n = meta(&db, "messages")?;
    let mut shape = options.shape;
    shape.seed += 1;
    let mut fresh = Fresh {
        generator: Generator::new(shape),
        next: db.query_row("SELECT max(id) FROM messages", [], |row| row.get(0))?,
        conversations: db.query_row("SELECT max(conversation) FROM messages", [], |row| {
            row.get(0)
        })?,
    };
    let mut random = Random(options.shape.seed ^ 0xFEED);

    // One message, durable, with its body, its text index entries, and its
    // conversation's kept row.
    let mut one = Series::default();
    for _ in 0..300 {
        let batch = fresh.take(1);
        let start = Instant::now();
        write(&mut db, &batch, FULL)?;
        one.ms.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    report("write.one_message", n, &one, json!({}));

    // A changed field, found by key. The first form changes a field that is
    // not searched. The text index removes a row's entries by the text as it
    // was (SEARCH-16), which is the third form: it reads the body, and it
    // leaves the token counts FTS5 keeps for the row complete. The second
    // form removes and writes the subject's entries alone, and leaves those
    // counts holding the subject alone.
    let mut header = Series::default();
    let mut changed = Series::default();
    let mut indexed = Series::default();
    for index in 0..900 {
        let key = format!("msg-{:07}", 1 + random.below(n));
        let subject = format!("changed subject {index}");
        let start = Instant::now();
        let tx = db.transaction()?;
        if index % 3 == 0 {
            // The snippet is not searched, so the text index stays the
            // index of the rows, and a later round removes a row's entries
            // by the subject that was indexed.
            tx.prepare_cached("UPDATE messages SET snippet = ? WHERE key = ?")?
                .execute(params![subject, key])?;
        } else {
            let (id, sender, was): (u64, String, String) = tx
                .prepare_cached("SELECT id, sender, subject FROM messages WHERE key = ?")?
                .query_row([&key], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
            tx.prepare_cached("UPDATE messages SET subject = ? WHERE id = ?")?
                .execute(params![subject, id])?;
            if index % 3 == 1 {
                tx.prepare_cached(
                    "INSERT INTO search (search, rowid, subject, body, sender) \
                     VALUES ('delete', ?, ?, NULL, NULL)",
                )?
                .execute(params![id, was])?;
                tx.prepare_cached("INSERT INTO search (rowid, subject) VALUES (?, ?)")?
                    .execute(params![id, subject])?;
            } else {
                let body: String = tx
                    .prepare_cached("SELECT body FROM bodies WHERE id = ?")?
                    .query_row([id], |row| row.get(0))?;
                tx.prepare_cached(
                    "INSERT INTO search (search, rowid, subject, body, sender) \
                     VALUES ('delete', ?, ?, ?, ?)",
                )?
                .execute(params![id, was, body, sender])?;
                tx.prepare_cached(
                    "INSERT INTO search (rowid, subject, body, sender) VALUES (?, ?, ?, ?)",
                )?
                .execute(params![id, subject, body, sender])?;
            }
        }
        tx.commit()?;
        let series = match index % 3 {
            0 => &mut header,
            1 => &mut changed,
            _ => &mut indexed,
        };
        series.ms.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    report("write.update_by_key.row_only", n, &header, json!({}));
    report(
        "write.update_by_key.with_text_index.changed_field",
        n,
        &changed,
        json!({}),
    );
    report(
        "write.update_by_key.with_text_index.every_field",
        n,
        &indexed,
        json!({}),
    );

    // The machine's load varies from second to second, so each comparison
    // runs in alternating rounds and every round is printed.
    for round_of_four in 1..=4 {
        for (size, rows) in [(1, 100), (10, 500), (100, 2_000), (1_000, 4_000)] {
            rate(
                "write.rate",
                n,
                &mut db,
                &mut fresh,
                size,
                rows,
                FULL,
                round_of_four,
            )?;
        }
    }
    // What each kept structure costs a bulk write.
    for round_of_four in 1..=4 {
        for (figure, text, conversations) in [
            ("write.rate.all_kept", true, true),
            ("write.rate.no_kept_relation", true, false),
            ("write.rate.no_text_index", false, true),
        ] {
            let upkeep = Upkeep {
                text,
                conversations,
            };
            rate(
                figure,
                n,
                &mut db,
                &mut fresh,
                100,
                2_000,
                upkeep,
                round_of_four,
            )?;
        }
    }

    // One event that carries 1,000 records, half of them already stored.
    let mut upsert = Series::default();
    for _ in 0..10 {
        let batch = fresh.take(500);
        let known = (0..500)
            .map(|_| format!("msg-{:07}", 1 + random.below(n)))
            .collect::<Vec<_>>();
        let start = Instant::now();
        let tx = db.transaction()?;
        for key in &known {
            let id: u64 = tx
                .prepare_cached("SELECT id FROM messages WHERE key = ?")?
                .query_row([key], |row| row.get(0))?;
            tx.prepare_cached("UPDATE messages SET snippet = ? WHERE id = ?")?
                .execute(params!["seen again", id])?;
        }
        for message in &batch {
            let found = tx
                .prepare_cached("SELECT id FROM messages WHERE key = ?")?
                .exists([&message.key])?;
            assert!(!found);
        }
        insert(&tx, &batch, FULL)?;
        tx.commit()?;
        upsert.ms.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    report(
        "write.upsert_1000_records",
        n,
        &upsert,
        json!({"already_stored": 500, "syncs": 1}),
    );

    // One text value of 1 MiB.
    let mut large = Series::default();
    let mut back = Series::default();
    for _ in 0..30 {
        let mut batch = fresh.take(1);
        let paragraph = batch[0].body.clone();
        while batch[0].body.len() < 1 << 20 {
            batch[0].body.push_str(&paragraph);
        }
        batch[0].body.truncate(1 << 20);
        let start = Instant::now();
        write(&mut db, &batch, FULL)?;
        large.ms.push(start.elapsed().as_secs_f64() * 1000.0);
        let start = Instant::now();
        let rows = run(
            &db,
            "SELECT body FROM bodies WHERE id = ?",
            [batch[0].ordinal],
        )?;
        back.ms.push(start.elapsed().as_secs_f64() * 1000.0);
        back.rows.push(rows);
    }
    report("write.one_text_of_1_mib", n, &large, json!({}));
    report("read.one_text_of_1_mib", n, &back, json!({}));
    Ok(())
}

pub fn main() -> Result<()> {
    let options = options()?;
    match options.mode.as_str() {
        "fill" => fill(&options),
        "read" => read(&options),
        "write" => writes(&options),
        _ => Err(USAGE.into()),
    }
}
