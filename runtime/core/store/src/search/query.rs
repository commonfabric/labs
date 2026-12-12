//! Reads authorized posting lists and ranks their candidates in the core.

use std::{
    cmp::Ordering,
    collections::{BTreeSet, BinaryHeap},
};

use commonfabric_core_oplib::{
    Fault, Fuel,
    search::{self, Term},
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
        let query = Query {
            sources,
            query,
            options,
            window,
        };
        let matches = self.db().run(|db| Ok(query.rank(db, access)))??;
        matches.spans(|source, key| fields(self, source, key))
    }
}

struct Query<'a> {
    sources: &'a [Source<'a>],
    query: &'a Text,
    options: &'a search::Options,
    window: Window<'a>,
}

struct Candidate {
    cursor: Cursor,
    lengths: Vec<usize>,
    frequencies: Vec<Vec<usize>>,
}

struct Ranked {
    output: Results,
    terms: Vec<Term>,
    fields: usize,
}

impl Ranked {
    fn spans(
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
        let terms = search::query_terms(self.query, self.options.prefix, &mut fuel)?;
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
            if source.index.format(db)? != Some(true) {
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
        let mut candidates = Vec::new();
        let mut counted_classes = BTreeSet::new();
        for (branch, source) in self.sources.iter().enumerate() {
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
                if !terms.is_empty() {
                    let part = PostingQuery {
                        terms: &terms,
                        part,
                        branch,
                        source,
                    };
                    part.read(db, &mut output.work, &mut documents, &mut candidates)?;
                }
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
            let keep = self.window.offset.saturating_add(self.window.limit);
            let mut heap = BinaryHeap::new();
            for mut candidate in candidates {
                if !self.options.any
                    && candidate
                        .frequencies
                        .iter()
                        .any(|term| term.iter().all(|&tf| tf == 0))
                {
                    continue;
                }
                candidate.cursor.score = search::bm25(
                    &candidate.frequencies,
                    &candidate.lengths,
                    &averages,
                    weights,
                    &inverse,
                    &mut fuel,
                )?;
                if self.window.limit == 0
                    || self.window.after.is_some_and(|anchor| {
                        compare(&candidate.cursor, anchor) != Ordering::Greater
                    })
                {
                    continue;
                }
                let candidate = RankedCursor(candidate.cursor);
                if heap.len() < keep {
                    heap.push(candidate);
                } else if let Some(mut worst) = heap.peek_mut()
                    && candidate < *worst
                {
                    *worst = candidate;
                }
            }
            output.hits = heap
                .into_sorted_vec()
                .into_iter()
                .skip(self.window.offset)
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

struct PostingQuery<'a> {
    terms: &'a [Term],
    part: i64,
    branch: usize,
    source: &'a Source<'a>,
}

impl PostingQuery<'_> {
    fn read(
        &self,
        db: &Connection,
        work: &mut Work,
        documents: &mut [usize],
        candidates: &mut Vec<Candidate>,
    ) -> Result<(), SearchError> {
        let table = self.source.index.table();
        let mut statement = db.prepare_cached(&format!(
            "SELECT m.position, r.relation, r.id, cf_term_counts({table})
             FROM {table}
             CROSS JOIN search_members AS m ON m.idx = ?1 AND m.n = {table}.rowid
             CROSS JOIN search_rows AS r ON r.n = {table}.rowid
             WHERE {table} MATCH ?2 AND m.part = ?3"
        ))?;
        let fields = self.source.index.fields;
        let expression = expression(self.part, self.terms)?;
        let mut rows = statement.query(params![self.source.index.id, expression, self.part])?;
        while let Some(row) = rows.next()? {
            let bytes = row.get_ref(3)?.as_blob().map_err(rusqlite::Error::from)?;
            if bytes.len() != (1 + self.terms.len()) * fields * 4 {
                return Err(binding::Error::Format("Invalid FTS5 term counts").into());
            }
            let mut matrix = bytes.chunks_exact(fields * 4).map(|values| {
                values
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|value| u32::from_le_bytes(*value) as usize)
                    .collect::<Vec<_>>()
            });
            let lengths = matrix.next().ok_or(Fault::Range)?;
            let frequencies = matrix.collect::<Vec<_>>();
            let position = u64::from_be_bytes(row.get(0)?);
            work.candidates_read += 1;
            for (document, counts) in documents.iter_mut().zip(&frequencies) {
                let hits = counts.iter().sum::<usize>();
                work.postings_read += hits;
                *document += usize::from(hits != 0);
            }
            candidates.push(Candidate {
                cursor: Cursor {
                    score: 0.0,
                    source: self.branch,
                    position,
                    row: RowKey {
                        relation: row.get(1)?,
                        id: row.get(2)?,
                    },
                },
                lengths,
                frequencies,
            });
        }
        Ok(())
    }
}

fn expression(part: i64, terms: &[Term]) -> Result<String, Fault> {
    let header = fts5::header(part);
    let mut expression = String::new();
    for term in terms {
        if term.text.len() > fts5::MAX_TERM_BYTES {
            return Err(Fault::Range);
        }
        if !expression.is_empty() {
            expression.push_str(" OR ");
        }
        expression.push('"');
        expression.push_str(&header);
        for character in term.text.chars() {
            if character == '"' {
                expression.push('"');
            }
            expression.push(character);
        }
        expression.push('"');
        if term.prefix {
            expression.push('*');
        }
    }
    Ok(expression)
}

fn compare(left: &Cursor, right: &Cursor) -> Ordering {
    right
        .score
        .total_cmp(&left.score)
        .then_with(|| left.source.cmp(&right.source))
        .then_with(|| left.position.cmp(&right.position))
        .then_with(|| left.row.cmp(&right.row))
}

struct RankedCursor(Cursor);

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
