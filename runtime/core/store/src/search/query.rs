//! Reads authorized posting lists and ranks their candidates in the core.

use std::{
    cmp::Ordering,
    collections::{BTreeSet, BinaryHeap},
};

use commonfabric_core_oplib::{
    Fault, Fuel,
    search::{self, SEARCH_RESULT_LIMIT, SEARCH_SCORE_LIMIT, Term},
    text::Text,
    tokenize,
};
use rusqlite::{Connection, OptionalExtension, params};

use crate::binding::{self, Snapshot};

use super::{
    Access, Cursor, Hit, Results, RowKey, RowMode, SearchError, Source, Window, Work, fts5,
};

impl Snapshot<'_> {
    /// Searches a union in this read snapshot. The original-text lookup runs
    /// only for hits in the final window and uses this same snapshot.
    pub fn search_text(
        &self,
        sources: &[Source<'_>],
        access: &mut Access<'_>,
        query: &Text,
        options: &search::Options,
        window: Window<'_>,
        mut fields: impl FnMut(&Self, usize, &RowKey) -> binding::Result<Vec<Text>>,
    ) -> Result<Results, SearchError> {
        self.rank_text(sources, access, query, options, window)?
            .spans(|source, key| fields(self, source, key))
    }

    /// Returns the ranked identities before an authored slice or a client
    /// cursor selects which hits need text for span reconstruction.
    pub fn rank_text(
        &self,
        sources: &[Source<'_>],
        access: &mut Access<'_>,
        query: &Text,
        options: &search::Options,
        window: Window<'_>,
    ) -> Result<Ranked, SearchError> {
        let query = Query {
            sources,
            partitions: false,
            query,
            options,
            window,
        };
        self.db().run(|db| Ok(query.rank(db, access)))?
    }

    /// Rank partitions of one collection together. Ties follow the row's
    /// position across all owners, including at the language result bound.
    pub fn rank_partitions(
        &self,
        sources: &[Source<'_>],
        access: &mut Access<'_>,
        query: &Text,
        options: &search::Options,
    ) -> Result<Ranked, SearchError> {
        let query = Query {
            sources,
            partitions: true,
            query,
            options,
            window: Window {
                limit: usize::MAX,
                offset: 0,
                after: None,
            },
        };
        self.db().run(|db| Ok(query.rank(db, access)))?
    }
}

struct Query<'a> {
    partitions: bool,
    sources: &'a [Source<'a>],
    query: &'a Text,
    options: &'a search::Options,
    window: Window<'a>,
}

pub struct Ranked {
    pub output: Results,
    terms: Vec<Term>,
    fields: usize,
}

impl Ranked {
    pub fn spans(
        mut self,
        mut fields: impl FnMut(usize, &RowKey) -> binding::Result<Vec<Text>>,
    ) -> Result<Results, SearchError> {
        for hit in &mut self.output.hits {
            let texts = fields(hit.cursor.source, &hit.cursor.row)?;
            if texts.len() != self.fields {
                return Err(binding::Error::Format("Text search field count changed").into());
            }
            self.output.work.documents_read += 1;
            for (field, text) in texts.iter().enumerate() {
                for token in tokenize::tokenize(text, &mut Fuel::new(u64::MAX))? {
                    if self.terms.iter().any(|term| term.matches(&token.term)) {
                        hit.spans.push(search::Span {
                            field,
                            start: token.start,
                            end: token.end,
                        });
                    }
                }
            }
        }
        Ok(self.output)
    }
}

impl Query<'_> {
    fn rank(&self, db: &Connection, access: &mut Access<'_>) -> Result<Ranked, SearchError> {
        let mut fuel = Fuel::new(u64::MAX);
        let mut terms = search::query_terms(self.query, self.options.prefix, &mut fuel)?;
        // Longer document tokens have only a distinguishing prefix in FTS5.
        // An unrepresentable operand cannot contribute a posting list.
        if self.options.any {
            terms.retain(|term| term.text.len() <= search::MAX_TERM_BYTES);
        } else if terms
            .iter()
            .any(|term| term.text.len() > search::MAX_TERM_BYTES)
        {
            terms.clear();
        }
        let fields = self.sources.first().map_or(0, |source| source.index.fields);
        let mut output = Results {
            hits: Vec::new(),
            label: access.dictionary.public(),
            work: Work::default(),
            audit_required: access.mode == RowMode::Skip,
        };
        if self.sources.is_empty() {
            return Ok(Ranked {
                output,
                terms,
                fields,
            });
        }
        if self
            .sources
            .iter()
            .any(|source| source.index.fields != fields)
        {
            return Err(Fault::Range.into());
        }
        if !db.query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE name = 'search_formats')",
            [],
            |row| row.get::<_, bool>(0),
        )? {
            return Err(SearchError::NeedsRebuild);
        }
        for source in self.sources {
            source.index.validate()?;
            if source.index.format(db)? != Some(super::index::State::Ready) {
                return Err(SearchError::NeedsRebuild);
            }
            if access.mode == RowMode::Strict {
                check_strict(db, source, access)?;
            }
        }

        fts5::register(db)?;
        let mut totals = vec![0usize; fields];
        let mut documents = vec![0usize; terms.len()];
        let mut population = 0usize;
        let mut branches = Vec::<Branch>::new();
        let mut counted_classes = BTreeSet::new();
        for (branch, source) in self.sources.iter().enumerate() {
            let mut parts = Vec::new();
            for (class, label) in access.readable {
                let part = db
                    .prepare_cached(
                        "SELECT part FROM search_parts WHERE idx = ? AND conf = ? AND vals = ?",
                    )?
                    .query_row(params![source.index.id, class, source.equality], |row| {
                        row.get::<_, i64>(0)
                    })
                    .optional()?;
                let Some(part) = part else { continue };
                output.work.parts_read += 1;
                if counted_classes.insert(*class) {
                    output.label = if counted_classes.len() == 1 {
                        label.clone()
                    } else {
                        access.dictionary.join_ids(&output.label, label)?
                    };
                }

                let mut stats = db.prepare_cached(
                    "SELECT field, n_rows, n_tokens FROM search_stats WHERE part = ?",
                )?;
                let mut rows = stats.query([part])?;
                while let Some(row) = rows.next()? {
                    let field = row.get::<_, usize>(0)?;
                    let total = totals.get_mut(field).ok_or(Fault::Range)?;
                    *total = total.checked_add(row.get(2)?).ok_or(Fault::Range)?;
                    if field == 0 {
                        population = population.checked_add(row.get(1)?).ok_or(Fault::Range)?;
                    }
                }
                let mut counts = Vec::with_capacity(terms.len());
                for (i, term) in terms.iter().enumerate() {
                    let count = if term.prefix {
                        // Two completions of a prefix can occupy the same row.
                        db.prepare_cached(&format!(
                            "SELECT count(*) FROM {}(?)",
                            source.index.table()
                        ))?
                        .query_row([phrase(part, term)], |r| r.get(0))?
                    } else {
                        db.prepare_cached(
                            "SELECT df FROM search_term_stats WHERE part=? AND term=?",
                        )?
                        .query_row(params![part, term.text], |r| r.get(0))
                        .optional()?
                        .unwrap_or(0)
                    };
                    documents[i] = documents[i].checked_add(count).ok_or(Fault::Range)?;
                    counts.push(count);
                }
                parts.push(Part { id: part, counts });
            }
            if self.partitions && branch > 0 {
                // Select the newest candidates across all owners before
                // applying the per-collection scoring bound.
                if source.index != branches[0].source.index {
                    return Err(Fault::Range.into());
                }
                branches[0].parts.extend(parts);
            } else {
                branches.push(Branch {
                    branch,
                    source,
                    parts,
                });
            }
        }

        if population != 0 && !terms.is_empty() {
            let defaults = vec![1.0; fields];
            let weights = self.options.weights.as_deref().unwrap_or(&defaults);
            if weights.len() != fields || weights.iter().any(|w| !w.is_finite() || *w <= 0.0) {
                return Err(Fault::Range.into());
            }
            let averages = totals
                .iter()
                .map(|total| *total as f64 / population as f64)
                .collect::<Vec<_>>();
            let inverse = search::inverse_frequencies_with_fuel(population, &documents, &mut fuel)?;
            let mut ranking = Ranking {
                terms: &terms,
                averages: &averages,
                weights,
                inverse: &inverse,
                heap: BinaryHeap::new(),
                work: &mut output.work,
            };
            if self.window.limit > 0 && self.window.offset < SEARCH_RESULT_LIMIT {
                for branch in branches {
                    branch.search(db, self.options.any, &mut ranking)?;
                }
            }
            // Apply the language bound before either kind of pagination.
            output.hits = ranking
                .heap
                .into_sorted_vec()
                .into_iter()
                .filter(|hit| {
                    self.window
                        .after
                        .is_none_or(|anchor| compare(&hit.0, anchor).is_gt())
                })
                .skip(self.window.offset)
                .take(self.window.limit)
                .map(|RankedCursor(cursor)| Hit {
                    cursor,
                    spans: Vec::new(),
                })
                .collect();
        }
        Ok(Ranked {
            output,
            terms,
            fields,
        })
    }
}

fn check_strict(
    db: &Connection,
    source: &Source<'_>,
    access: &Access<'_>,
) -> Result<(), SearchError> {
    let mut statement = db.prepare_cached(
        "SELECT conf FROM search_presence WHERE idx = ? AND vals = ? AND existence = ?",
    )?;
    for existence in access.known_existence {
        let mut rows = statement.query(params![source.index.id, source.equality, existence])?;
        while let Some(row) = rows.next()? {
            if !access.readable.contains_key(&row.get(0)?) {
                return Err(SearchError::Withheld);
            }
        }
    }
    Ok(())
}

struct Part {
    id: i64,
    counts: Vec<usize>,
}

struct Branch<'a> {
    branch: usize,
    source: &'a Source<'a>,
    parts: Vec<Part>,
}

struct Ranking<'a> {
    terms: &'a [Term],
    averages: &'a [f64],
    weights: &'a [f64],
    inverse: &'a [f64],
    heap: BinaryHeap<RankedCursor>,
    work: &'a mut Work,
}

impl Branch<'_> {
    /// Selects candidates separately per union input, with IDF and lengths
    /// shared by the entire readable population.
    fn search(&self, db: &Connection, any: bool, ranking: &mut Ranking) -> Result<(), SearchError> {
        let counts: Vec<usize> = (0..ranking.terms.len())
            .map(|i| self.parts.iter().map(|p| p.counts[i]).sum())
            .collect();
        let mut order: Vec<_> = (0..counts.len()).collect();
        order.sort_by_key(|&i| counts[i]);
        if !any {
            return self.stream(db, ranking, &order, Mode::All);
        }
        let mut remaining = vec![true; counts.len()];
        for &i in &order {
            if counts[i] > SEARCH_SCORE_LIMIT {
                // Only the newest common-only matches are eligible. Choosing
                // these independently per word would change that set.
                return self.stream(db, ranking, &order, Mode::Common(&remaining));
            }
            if counts[i] != 0 {
                self.stream(db, ranking, &order, Mode::Rare(i, &remaining))?;
            }
            remaining[i] = false;
            if ranking.can_prune(&remaining) {
                break;
            }
        }
        Ok(())
    }

    /// FTS5 intersects AND operands by advancing lagging posting cursors.
    /// Merge the descending lists across classes before counting matches.
    fn stream(
        &self,
        db: &Connection,
        ranking: &mut Ranking,
        order: &[usize],
        mode: Mode,
    ) -> Result<(), SearchError> {
        let table = self.source.index.table();
        let sql = format!(
            "SELECT {table}.rowid, m.position, r.relation, r.id, cf_term_counts({table})
             FROM {table}
             CROSS JOIN search_members AS m ON m.idx = ?1 AND m.n = {table}.rowid
             CROSS JOIN search_rows AS r ON r.n = {table}.rowid
             WHERE {table} MATCH ?2 AND m.part = ?3 ORDER BY {table}.rowid DESC"
        );
        let mut statements = Vec::new();
        for part in &self.parts {
            let Some(expr) = mode.expression(part, ranking.terms, order) else {
                continue;
            };
            let mut stmt = db.prepare_cached(&sql)?;
            stmt.raw_bind_parameter(1, self.source.index.id)?;
            stmt.raw_bind_parameter(2, expr)?;
            stmt.raw_bind_parameter(3, part.id)?;
            statements.push(stmt);
        }
        let mut streams: Vec<_> = statements
            .iter_mut()
            .map(|s| {
                s.raw_query().mapped(|r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        u64::from_be_bytes(r.get(1)?),
                        RowKey {
                            relation: r.get(2)?,
                            id: r.get(3)?,
                        },
                        r.get::<_, Vec<u8>>(4)?,
                    ))
                })
            })
            .collect();
        let mut heads = BinaryHeap::new();
        for (i, stream) in streams.iter_mut().enumerate() {
            if let Some((n, position, key, bytes)) = stream.next().transpose()? {
                heads.push((n, i, position, key, bytes));
            }
        }
        let mut scored = 0;
        while let Some((_, i, position, key, bytes)) = heads.pop() {
            let stream = &mut streams[i];
            let cursor = Cursor {
                score: 0.0,
                source: self.branch,
                position,
                row: key,
            };
            if ranking.score(cursor, &bytes, order, &mode)? {
                scored += 1;
                if scored == SEARCH_SCORE_LIMIT {
                    break;
                }
            }
            if let Some((n, position, key, bytes)) = stream.next().transpose()? {
                heads.push((n, i, position, key, bytes));
            }
        }
        Ok(())
    }
}

enum Mode<'a> {
    All,
    Rare(usize, &'a [bool]),
    Common(&'a [bool]),
}

impl Mode<'_> {
    fn expression(&self, part: &Part, terms: &[Term], order: &[usize]) -> Option<String> {
        match self {
            Self::All if part.counts.contains(&0) => return None,
            Self::Rare(i, _) if part.counts[*i] == 0 => return None,
            Self::Common(remaining)
                if !part
                    .counts
                    .iter()
                    .zip(*remaining)
                    .any(|(&df, &keep)| df > 0 && keep) =>
            {
                return None;
            }
            _ => {}
        }
        let words = order
            .iter()
            .map(|&i| phrase(part.id, &terms[i]))
            .collect::<Vec<_>>();
        Some(match self {
            Self::All => words.join(" AND "),
            // The leading conjunct drives the seek. The OR supplies every
            // word's frequencies at that row, including the driver itself.
            Self::Rare(i, _) => format!(
                "{} AND ({})",
                phrase(part.id, &terms[*i]),
                words.join(" OR ")
            ),
            Self::Common(_) => words.join(" OR "),
        })
    }
}

impl Ranking<'_> {
    /// Adds upper bounds in query order, just as BM25 adds contributions.
    /// Equality is insufficient because an earlier input wins a score tie.
    fn can_prune(&self, remaining: &[bool]) -> bool {
        if self.heap.len() < SEARCH_RESULT_LIMIT {
            return false;
        }
        // The scorer multiplies by tf before dividing. Its intermediate
        // product must be representable for the real-valued bound to hold.
        let saturation = search::K1 + 1.0;
        if self
            .weights
            .iter()
            .any(|w| !w.is_normal() || !(w * f64::from(u32::MAX) * saturation).is_finite())
        {
            return false;
        }
        let fields = self.weights.iter().map(|w| w * saturation).sum::<f64>();
        let bound: f64 = self
            .inverse
            .iter()
            .zip(remaining)
            .filter(|(_, keep)| **keep)
            .map(|(idf, _)| idf * fields)
            .sum();
        self.heap.peek().is_some_and(|worst| worst.0.score > bound)
    }

    fn score(
        &mut self,
        cursor: Cursor,
        bytes: &[u8],
        order: &[usize],
        mode: &Mode,
    ) -> Result<bool, SearchError> {
        let fields = self.weights.len();
        let skip = usize::from(matches!(mode, Mode::Rare(..)));
        if bytes.len() != (1 + order.len() + skip) * fields * 4 {
            return Err(binding::Error::Format("Invalid FTS5 term counts").into());
        }
        let values: Vec<_> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|value| u32::from_le_bytes(*value) as usize)
            .collect();
        let mut matrix = values.chunks_exact(fields);
        let lengths = matrix.next().ok_or(Fault::Range)?;
        let mut frequencies = vec![&[][..]; order.len()];
        for (&term, counts) in order.iter().zip(matrix.skip(skip)) {
            frequencies[term] = counts;
        }
        self.work.candidates_read += 1;
        self.work.postings_read += frequencies.iter().flat_map(|tf| tf.iter()).sum::<usize>();
        // A match belongs to its first rare word, independent of age.
        if let Mode::Rare(_, remaining) | Mode::Common(remaining) = mode
            && frequencies
                .iter()
                .zip(*remaining)
                .any(|(tf, keep)| !keep && tf.iter().any(|&n| n > 0))
        {
            return Ok(false);
        }
        self.work.rows_scored += 1;
        let score = search::bm25(
            &frequencies,
            lengths,
            self.averages,
            self.weights,
            self.inverse,
            &mut Fuel::new(u64::MAX),
        )?;
        let candidate = RankedCursor(Cursor { score, ..cursor });
        if self.heap.len() < SEARCH_RESULT_LIMIT {
            self.heap.push(candidate);
        } else if let Some(mut worst) = self.heap.peek_mut()
            && candidate < *worst
        {
            *worst = candidate;
        }
        Ok(true)
    }
}

fn phrase(part: i64, term: &Term) -> String {
    format!(
        "\"{}{}\"{}",
        fts5::header(part),
        term.text.replace('"', "\"\""),
        if term.prefix { "*" } else { "" }
    )
}

fn compare(left: &Cursor, right: &Cursor) -> Ordering {
    right
        .score
        .total_cmp(&left.score)
        .then_with(|| left.source.cmp(&right.source))
        .then_with(|| left.position.cmp(&right.position))
        .then_with(|| left.row.cmp(&right.row))
}

/// Orders the bounded winner heap by score, occurrence and identity.
pub struct RankedCursor(pub Cursor);

impl Eq for RankedCursor {}

impl PartialEq for RankedCursor {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Ord for RankedCursor {
    fn cmp(&self, other: &Self) -> Ordering {
        compare(&self.0, &other.0)
    }
}

impl PartialOrd for RankedCursor {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
