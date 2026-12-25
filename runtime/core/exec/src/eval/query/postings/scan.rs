//! Scores text searches from the authorized projection at the pinned snapshot.

use super::*;
use commonfabric_core_oplib::search::{self as ranking, SEARCH_RESULT_LIMIT, SEARCH_SCORE_LIMIT};
use std::collections::BinaryHeap;

struct Candidate<'a> {
    key: &'a RowKey,
    counts: Box<[(usize, Vec<usize>)]>,
    lengths: Vec<usize>,
    spans: Vec<ranking::Span>,
}

impl Candidate<'_> {
    fn bytes(&self) -> usize {
        size_of::<Self>()
            + size_of_val(&*self.counts)
            + size_of_val(self.lengths.as_slice()) * (1 + self.counts.len())
            + self.spans.capacity() * size_of::<ranking::Span>()
    }
}

// SEARCH-46 gives each rare term up to 10,000 matches and all common
// terms together one more window. Each row belongs to exactly one group.
#[derive(Default)]
struct Candidates<'a> {
    rare: BTreeMap<usize, Vec<Candidate<'a>>>,
    recent: BTreeMap<(u64, &'a RowKey), Candidate<'a>>,
    bytes: usize,
}

impl<'a> Candidates<'a> {
    fn place(
        &mut self,
        source: &Postings,
        row: Candidate<'a>,
        documents: &[usize],
        start: usize,
    ) -> Result<(), Refusal> {
        if let Some(&(term, _)) = row.counts[start..]
            .iter()
            .find(|(term, _)| documents[*term] <= SEARCH_SCORE_LIMIT)
        {
            self.rare.entry(term).or_default().push(row);
        } else {
            // A partial backfill assigns the remaining numbers in ID order.
            let number = source
                .snapshot
                .text_number(row.key.relation.0, row.key.id.as_bytes())
                .map_err(|_| {
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Missing
                })?
                .unwrap_or(u64::MAX);
            self.recent.insert((number, row.key), row);
            if self.recent.len() > SEARCH_SCORE_LIMIT {
                let (_, evicted) = self.recent.pop_first().unwrap();
                self.bytes -= evicted.bytes();
            }
        }
        Ok(())
    }
}

impl Read<'_, '_> {
    /// A strict scan observes every contributor, including nonmatches.
    /// Only matching rows retain frequencies for scoring once totals are known.
    pub(super) fn scan_search(
        &mut self,
        source: &Postings,
        site: &Site,
        parts: &[(FunctionId, Datum)],
        terms: &[ranking::Term],
        options: &Options,
        spans: bool,
    ) -> Result<fts::Results, Refusal> {
        let world = self.evaluator.world;
        let rows = world
            .rows
            .range(RowKey::start(site.relation)..)
            .take_while(|(key, _)| key.relation == site.relation);
        let mut candidates = Candidates::default();
        let mut totals = vec![0usize; site.index.fields];
        let mut documents = vec![0usize; terms.len()];
        let mut population = 0usize;
        if let Some(trace) = &mut self.counts.observations {
            trace.scans.insert(site.relation);
        }
        for (key, row) in rows {
            if !self.evaluator.in_scope(key) {
                continue;
            }
            self.counts.rows_scanned += 1;
            self.charge(1)?;
            let item = self.scan_row(key, row, true)?;
            let Some(fields) = self.row_texts(site, &item, parts)? else {
                continue;
            };
            self.charge(terms.len().saturating_mul(fields.len()))?;
            let doc =
                ranking::analyze(&fields, terms, spans, &mut self.fuel).map_err(search::fault)?;
            population += 1;
            for (total, length) in totals.iter_mut().zip(&doc.lengths) {
                *total += length;
            }
            let counts = doc
                .counts
                .into_iter()
                .enumerate()
                .filter(|(_, counts)| counts.iter().any(|&n| n > 0))
                .collect::<Box<[_]>>();
            for &(term, _) in &counts {
                documents[term] += 1;
                // A term can become common only once. Move its rows to
                // their next rare term or the shared recency window.
                if documents[term] == SEARCH_SCORE_LIMIT + 1
                    && let Some(rows) = candidates.rare.remove(&term)
                {
                    for row in rows {
                        let start = row.counts.partition_point(|&(i, _)| i <= term);
                        candidates.place(source, row, &documents, start)?;
                    }
                }
            }
            if counts.is_empty() || (!options.any && counts.len() != terms.len()) {
                continue;
            }
            let row = Candidate {
                key,
                counts,
                lengths: doc.lengths,
                spans: doc.spans,
            };
            candidates.bytes += row.bytes();
            let start = if options.any { 0 } else { row.counts.len() };
            candidates.place(source, row, &documents, start)?;
            if candidates.bytes > MAX_VALUE_BYTES {
                return Err(self.bound(Limit::ValueBytes, MAX_VALUE_BYTES as u64));
            }
        }
        let mut results = fts::Results {
            hits: vec![],
            label: self.observation.clone(),
            work: Default::default(),
            audit_required: false,
        };
        if population == 0 || terms.is_empty() {
            return Ok(results);
        }
        options
            .validate_weights(site.index.fields)
            .map_err(search::fault)?;
        let mut matches: Vec<_> = candidates
            .rare
            .into_values()
            .flatten()
            .chain(candidates.recent.into_values())
            .collect();
        if matches.is_empty() {
            return Ok(results);
        }
        let averages = totals
            .into_iter()
            .map(|n| n as f64 / population as f64)
            .collect::<Vec<_>>();
        let inverse =
            ranking::inverse_frequencies_with_fuel(population, &documents, &mut self.fuel)
                .map_err(search::fault)?;
        let defaults = vec![1.; site.index.fields];
        let weights = options.weights.as_deref().unwrap_or(&defaults);
        let mut winners = BinaryHeap::new();
        let zeros = vec![0; site.index.fields];
        let mut frequencies = vec![zeros.as_slice(); terms.len()];
        for (index, doc) in matches.iter().enumerate() {
            let key = doc.key;
            frequencies.fill(&zeros);
            for (term, counts) in &doc.counts {
                frequencies[*term] = counts;
            }
            let score = ranking::bm25(
                &frequencies,
                &doc.lengths,
                &averages,
                weights,
                &inverse,
                &mut self.fuel,
            )
            .map_err(search::fault)?;
            winners.push((
                fts::RankedCursor(fts::Cursor {
                    score,
                    source: 0,
                    position: world.row_order.get(key).map_or(u64::MAX, |p| p.0),
                    row: fts::RowKey {
                        relation: site.relation.0,
                        id: key.id.as_bytes().to_vec(),
                    },
                }),
                index,
            ));
            if winners.len() > SEARCH_RESULT_LIMIT {
                winners.pop();
            }
        }
        for (fts::RankedCursor(cursor), index) in winners.into_sorted_vec() {
            results.hits.push(fts::Hit {
                cursor,
                spans: std::mem::take(&mut matches[index].spans),
            });
        }
        Ok(results)
    }

    /// The searched texts of a row, unless the filter leaves the row out.
    pub(super) fn row_texts(
        &mut self,
        site: &Site,
        item: &OutputRow,
        parts: &[(FunctionId, Datum)],
    ) -> Result<Option<Vec<Text>>, Refusal> {
        let functions = match &site.texts {
            Texts::Functions(functions) => functions,
            Texts::Columns(columns) => return self.column_texts(site, item.id, columns).map(Some),
        };
        if let Some(filter) = functions.filter
            && !self.predicate(filter, item)?
        {
            return Ok(None);
        }
        if !self.matches_parts(item, parts)? {
            return Ok(None);
        }
        let texts = self.unary(functions.key, &item.record)?;
        self.value(&texts)?;
        if let Some(project) = functions.project {
            self.unary(project, &item.record)?;
        }
        document::search_texts(&texts.value, site.index.fields).map(Some)
    }

    fn column_texts(
        &mut self,
        site: &Site,
        id: Id,
        columns: &[FieldId],
    ) -> Result<Vec<Text>, Refusal> {
        let world = self.evaluator.world;
        let relation = site.relation;
        let row = &world.rows[&RowKey { relation, id }];
        let definition = &self.evaluator.plan.relations[&relation];
        let mut fields = Vec::with_capacity(columns.len());
        for &field in columns {
            let value = cfc::project_field(
                world,
                (relation, field),
                &definition.fields[&field].ty,
                row.fields.get(&field),
                self.labels,
            )?;
            self.value(&value)?;
            let Value::Text(t) = &*value.value else {
                return Err({
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::InvalidInput
                });
            };
            fields.push(t.clone());
        }
        Ok(fields)
    }
}
