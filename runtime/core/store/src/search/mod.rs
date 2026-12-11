//! Native two-field FTS5 index. Search reads only the caller-authorized classes.

#[allow(unsafe_code)]
mod fts5;

use commonfabric_core_oplib::{Fuel, search, tokenize};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet, BinaryHeap},
};

/// An indexed Topics row.
pub struct Document<'a> {
    pub key: &'a str,
    pub class: u32,
    pub position: i64,
    pub title: &'a str,
    pub body: &'a str,
}

#[derive(Debug, PartialEq)]
pub struct Hit {
    pub key: String,
    pub position: i64,
    pub score: f64,
}

impl Eq for Hit {}
impl PartialOrd for Hit {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Hit {
    fn cmp(&self, other: &Self) -> Ordering {
        compare_rank(self.score, self.position, &self.key, other)
    }
}

fn compare_rank(score: f64, position: i64, key: &str, other: &Hit) -> Ordering {
    other
        .score
        .total_cmp(&score)
        .then(other.position.cmp(&position))
        .then_with(|| key.cmp(&other.key))
}

/// Register the pinned tokenizer and FTS5 auxiliary function on this connection.
pub fn register(connection: &Connection) -> rusqlite::Result<()> {
    fts5::register(connection)
}

/// Install the index and require FTS5 secure deletion.
pub fn install(transaction: &Transaction<'_>) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE VIRTUAL TABLE IF NOT EXISTS row_topic_fts USING fts5(
           title, body, content='', contentless_delete=1, tokenize='cf_row_terms'
         );
         CREATE TABLE IF NOT EXISTS row_topic_fts_rows (
           id INTEGER PRIMARY KEY, key TEXT NOT NULL UNIQUE, class INTEGER NOT NULL,
           position INTEGER NOT NULL, title_words INTEGER NOT NULL, body_words INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS row_topic_fts_stats (
           class INTEGER PRIMARY KEY, rows INTEGER NOT NULL,
           title_words INTEGER NOT NULL, body_words INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS row_topic_fts_revisions (
           class INTEGER PRIMARY KEY, revision INTEGER NOT NULL
         );",
    )?;
    let secure: Option<i64> = transaction
        .query_row(
            "SELECT v FROM row_topic_fts_config WHERE k='secure-delete'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    if secure != Some(1) {
        transaction.execute(
            "INSERT INTO row_topic_fts(row_topic_fts, rank) VALUES('secure-delete', 1)",
            [],
        )?;
    }
    Ok(())
}

fn changed(transaction: &Transaction<'_>, class: u32) -> rusqlite::Result<()> {
    transaction.execute(
        "INSERT INTO row_topic_fts_revisions VALUES (?1,1)
         ON CONFLICT(class) DO UPDATE SET revision=revision+1",
        [class],
    )?;
    Ok(())
}

fn size(text: &str) -> rusqlite::Result<usize> {
    let mut fuel = Fuel::new(text.len() as u64);
    Ok(tokenize::utf8(text, &mut fuel)
        .map_err(|_| rusqlite::Error::InvalidQuery)?
        .len())
}

/// Apply a replacement in the same transaction as the durable source row.
pub fn put(transaction: &Transaction<'_>, document: Document<'_>) -> rusqlite::Result<()> {
    remove(transaction, document.key)?;
    let (title_words, body_words) = (size(document.title)?, size(document.body)?);
    let id: i64 = transaction.query_row(
        "INSERT INTO row_topic_fts_rows(key,class,position,title_words,body_words)
         VALUES (?1,?2,?3,?4,?5) RETURNING id",
        params![
            document.key,
            document.class,
            document.position,
            title_words,
            body_words
        ],
        |row| row.get(0),
    )?;
    transaction.execute(
        "INSERT INTO row_topic_fts(rowid,title,body) VALUES(?1,?2,?3)",
        params![
            id,
            format!("{:08x}|{}", document.class, document.title),
            format!("{:08x}|{}", document.class, document.body)
        ],
    )?;
    transaction.execute(
        "INSERT INTO row_topic_fts_stats VALUES (?1,1,?2,?3)
         ON CONFLICT(class) DO UPDATE SET rows=rows+1,
           title_words=title_words+excluded.title_words, body_words=body_words+excluded.body_words",
        params![document.class, title_words, body_words],
    )?;
    changed(transaction, document.class)
}

/// Delete index rows and statistics in the source row's transaction.
pub fn remove(transaction: &Transaction<'_>, key: &str) -> rusqlite::Result<()> {
    let row: Option<(i64, u32, usize, usize)> = transaction
        .query_row(
            "DELETE FROM row_topic_fts_rows WHERE key=?1 RETURNING id,class,title_words,body_words",
            [key],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()?;
    if let Some((id, class, title_words, body_words)) = row {
        transaction.execute("DELETE FROM row_topic_fts WHERE rowid=?1", [id])?;
        transaction.execute(
            "UPDATE row_topic_fts_stats SET rows=rows-1,
              title_words=title_words-?2,body_words=body_words-?3 WHERE class=?1",
            params![class, title_words, body_words],
        )?;
        changed(transaction, class)?;
    }
    Ok(())
}

#[derive(Clone)]
pub struct Query {
    terms: Vec<String>,
    prefix: Option<String>,
}

impl Query {
    /// Tokenize the literal query. Bounds put a limit on the FTS5 expression depth.
    pub fn new(input: &str, prefix: bool) -> rusqlite::Result<Self> {
        if input.len() > 2048 {
            return Err(rusqlite::Error::InvalidQuery);
        }
        let mut fuel = Fuel::new(input.len() as u64);
        let tokens = tokenize::utf8(input, &mut fuel).map_err(|_| rusqlite::Error::InvalidQuery)?;
        let prefix = prefix
            .then(|| tokens.last().map(|token| token.term.clone()))
            .flatten();
        let mut terms = Vec::new();
        for token in tokens {
            if !terms.contains(&token.term) {
                terms.push(token.term);
            }
            if terms.len() > 32 {
                return Err(rusqlite::Error::InvalidQuery);
            }
        }
        Ok(Self { terms, prefix })
    }

    fn phrase(&self, class: u32, term: &str) -> String {
        let qualified = format!("p{class:08x}_{}", term.replace('"', "\"\""));
        let prefix = if self.prefix.as_deref() == Some(term) {
            "*"
        } else {
            ""
        };
        format!("\"{qualified}\"{prefix}")
    }

    /// Materialize UTF-16 highlight spans for a hit. The input fields are already authorized.
    pub fn spans(&self, fields: [&str; 2]) -> rusqlite::Result<Vec<search::Span>> {
        let mut spans = Vec::new();
        for (field, text) in fields.into_iter().enumerate() {
            let mut fuel = Fuel::new(text.len() as u64);
            for token in
                tokenize::utf8(text, &mut fuel).map_err(|_| rusqlite::Error::InvalidQuery)?
            {
                if self.terms.iter().any(|term| {
                    if self.prefix.as_ref() == Some(term) {
                        token.term.starts_with(term)
                    } else {
                        token.term == *term
                    }
                }) {
                    spans.push(search::Span {
                        field,
                        start: token.start,
                        end: token.end,
                    });
                }
            }
        }
        Ok(spans)
    }
}

/// Compute the bounded top window using only explicitly authorized classes.
pub fn ranks(
    db: &Connection,
    allowed: &BTreeSet<u32>,
    query: &Query,
    any: bool,
    limit: usize,
) -> rusqlite::Result<Vec<Hit>> {
    if query.terms.is_empty() || allowed.is_empty() || limit == 0 {
        return Ok(Vec::new());
    }
    if limit > 200 {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let mut match_count =
        db.prepare_cached("SELECT count(*) FROM row_topic_fts WHERE row_topic_fts MATCH ?1")?;
    let mut stats = db.prepare_cached(
        "SELECT rows,title_words,body_words FROM row_topic_fts_stats WHERE class=?1",
    )?;
    let mut totals = [0_usize; 3];
    let mut term_docs = vec![0_usize; query.terms.len()];
    for class in allowed {
        if let Some(numbers) = stats
            .query_row([class], |row| {
                Ok([row.get::<_, usize>(0)?, row.get(1)?, row.get(2)?])
            })
            .optional()?
        {
            for (total, number) in totals.iter_mut().zip(numbers) {
                *total += number;
            }
        }
        for (term, count) in query.terms.iter().zip(&mut term_docs) {
            *count += match_count
                .query_row([query.phrase(*class, term)], |row| row.get::<_, usize>(0))?;
        }
    }
    if totals[0] == 0 {
        return Ok(Vec::new());
    }
    let average = [
        totals[1] as f64 / totals[0] as f64,
        totals[2] as f64 / totals[0] as f64,
    ];
    let idf = search::inverse_frequencies(totals[0], &term_docs)
        .map_err(|_| rusqlite::Error::InvalidQuery)?;
    let mut window = BinaryHeap::with_capacity(limit);
    let mut matches = db.prepare_cached(
        "SELECT docs.key,docs.position,docs.title_words,docs.body_words,
                cf_row_frequencies(row_topic_fts)
         FROM row_topic_fts JOIN row_topic_fts_rows AS docs ON docs.id=row_topic_fts.rowid
         WHERE row_topic_fts MATCH ?1 AND docs.class=?2",
    )?;
    let joiner = if any { " OR " } else { " AND " };
    for class in allowed {
        let pattern = query
            .terms
            .iter()
            .map(|term| query.phrase(*class, term))
            .collect::<Vec<_>>()
            .join(joiner);
        let mut matches = matches.query(params![pattern, class])?;
        while let Some(row) = matches.next()? {
            let lengths = [row.get(2)?, row.get(3)?];
            let bytes = row.get_ref(4)?.as_blob()?;
            if bytes.len() != query.terms.len() * 8 {
                return Err(rusqlite::Error::InvalidQuery);
            }
            let mut frequencies = [[0; 2]; 32];
            for (entry, counts) in bytes.chunks_exact(8).zip(&mut frequencies) {
                *counts = [
                    u32::from_le_bytes(entry[..4].try_into().unwrap()) as usize,
                    u32::from_le_bytes(entry[4..].try_into().unwrap()) as usize,
                ];
            }
            let score = search::bm25(
                &frequencies[..query.terms.len()],
                &lengths,
                &average,
                &[1.0, 1.0],
                &idf,
                &mut Fuel::new(64),
            )
            .map_err(|_| rusqlite::Error::InvalidQuery)?;
            let key = row.get_ref(0)?.as_str()?;
            let position = row.get(1)?;
            if window.len() < limit {
                window.push(Hit {
                    key: key.to_owned(),
                    position,
                    score,
                });
            } else if let Some(mut worst) = window.peek_mut()
                && compare_rank(score, position, key, &worst).is_lt()
            {
                *worst = Hit {
                    key: key.to_owned(),
                    position,
                    score,
                };
            }
        }
    }
    Ok(window.into_sorted_vec())
}

/// A maintained text window with a fixed authorization scope and query.
pub struct Window {
    query: Query,
    allowed: BTreeSet<u32>,
    any: bool,
    limit: usize,
    revision: Option<BTreeMap<u32, i64>>,
    rows: Vec<Hit>,
    discarded_output: bool,
}

impl Window {
    pub fn new(query: Query, allowed: BTreeSet<u32>, any: bool, limit: usize) -> Self {
        Self {
            query,
            allowed,
            any,
            limit,
            revision: None,
            rows: Vec::new(),
            discarded_output: false,
        }
    }

    /// Forget the prior output as soon as authorization changes.
    pub fn authorize(&mut self, allowed: BTreeSet<u32>) {
        if allowed != self.allowed {
            self.allowed = allowed;
            self.revision = None;
            self.discarded_output |= !self.rows.is_empty();
            self.rows.clear();
        }
    }

    /// Recompute only after a permitted class changes, using one committed snapshot.
    pub fn update(&mut self, db: &mut Connection) -> rusqlite::Result<bool> {
        let tx = db.transaction()?;
        let mut revisions = BTreeMap::new();
        {
            let mut select =
                tx.prepare_cached("SELECT revision FROM row_topic_fts_revisions WHERE class=?1")?;
            for class in &self.allowed {
                let revision = select
                    .query_row([class], |row| row.get(0))
                    .optional()?
                    .unwrap_or(0);
                revisions.insert(*class, revision);
            }
        }
        if self.revision.as_ref() == Some(&revisions) {
            return Ok(false);
        }
        let rows = ranks(&tx, &self.allowed, &self.query, self.any, self.limit)?;
        tx.commit()?;
        let changed = std::mem::take(&mut self.discarded_output) || rows != self.rows;
        self.rows = rows;
        self.revision = Some(revisions);
        Ok(changed)
    }

    pub fn rows(&self) -> &[Hit] {
        &self.rows
    }
}

#[cfg(test)]
mod tests;
