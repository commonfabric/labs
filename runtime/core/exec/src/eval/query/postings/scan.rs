//! Scores retired text sites from the authorized projection at the pinned snapshot.

use super::*;
use commonfabric_core_oplib::search::{self as ranking, SEARCH_RESULT_LIMIT, SEARCH_SCORE_LIMIT};
use std::collections::BinaryHeap;

impl Read<'_, '_> {
    /// A strict scan observes every contributor, including nonmatches.
    /// Only entry numbers and identities cross the scoring cutoff.
    pub(super) fn scan_search(
        &mut self,
        source: &Postings,
        site: &Site,
        terms: &[ranking::Term],
        options: &Options,
    ) -> Result<fts::Results, Refusal> {
        let world = self.evaluator.world;
        let rows = || {
            world
                .rows
                .range(RowKey::start(site.relation)..)
                .take_while(|(key, _)| key.relation == site.relation)
        };
        let mut totals = vec![0usize; site.fields.len()];
        let mut documents = vec![0usize; terms.len()];
        let mut population = 0usize;
        if let Some(trace) = &mut self.counts.observations {
            trace.scans.insert(site.relation);
        }
        for (key, row) in rows() {
            if !self.evaluator.in_scope(key) {
                continue;
            }
            self.counts.rows_scanned += 1;
            self.charge(1)?;
            self.scan_row(key, row, true)?;
            let doc = self.search_document(site, key, terms, false)?;
            population += 1;
            for (total, length) in totals.iter_mut().zip(doc.lengths) {
                *total += length;
            }
            for (df, counts) in documents.iter_mut().zip(doc.counts) {
                *df += usize::from(counts.iter().any(|&n| n > 0));
            }
        }
        let mut results = fts::Results {
            hits: vec![],
            label: self.observation.clone(),
            work: Default::default(),
            audit_required: false,
        };
        if population == 0 || documents.iter().all(|&df| df == 0) {
            return Ok(results);
        }
        let averages = totals
            .into_iter()
            .map(|n| n as f64 / population as f64)
            .collect::<Vec<_>>();
        let inverse =
            ranking::inverse_frequencies_with_fuel(population, &documents, &mut self.fuel)
                .map_err(search::fault)?;
        let defaults = vec![1.; site.fields.len()];
        let weights = options.weights.as_deref().unwrap_or(&defaults);
        let mut winners = BinaryHeap::new();
        let mut score =
            |key: &RowKey, doc: ranking::Frequencies, fuel: &mut Fuel| -> Result<(), Refusal> {
                let score = ranking::bm25(
                    &doc.counts,
                    &doc.lengths,
                    &averages,
                    weights,
                    &inverse,
                    fuel,
                )
                .map_err(search::fault)?;
                winners.push(fts::RankedCursor(fts::Cursor {
                    score,
                    source: 0,
                    position: world.row_order.get(key).map_or(u64::MAX, |p| p.0),
                    row: fts::RowKey {
                        relation: site.relation.0,
                        id: key.id.as_bytes().to_vec(),
                    },
                }));
                if winners.len() > SEARCH_RESULT_LIMIT {
                    winners.pop();
                }
                Ok(())
            };
        // SEARCH-46 scores rare-word matches independently of the newest
        // common-only matches. Retain no document text in either heap.
        let mut recent = BTreeSet::new();
        for (key, _) in rows() {
            if !self.evaluator.in_scope(key) {
                continue;
            }
            let doc = self.search_document(site, key, terms, false)?;
            let present = |tf: &Vec<usize>| tf.iter().any(|&n| n > 0);
            if options.any {
                if !doc.counts.iter().any(present) {
                    continue;
                }
                if doc
                    .counts
                    .iter()
                    .zip(&documents)
                    .any(|(tf, &df)| df <= SEARCH_SCORE_LIMIT && present(tf))
                {
                    score(key, doc, &mut self.fuel)?;
                    continue;
                }
            } else if !doc.counts.iter().all(present) {
                continue;
            }
            // A partial backfill assigns the remaining numbers in ID order.
            let number = source
                .snapshot
                .text_number(site.relation.0, key.id.as_bytes())
                .map_err(|_| Refusal::Missing)?
                .unwrap_or(u64::MAX);
            recent.insert((number, key.id));
            if recent.len() > SEARCH_SCORE_LIMIT {
                recent.pop_first();
            }
        }
        for (_, id) in recent {
            let key = RowKey {
                relation: site.relation,
                id,
            };
            let doc = self.search_document(site, &key, terms, false)?;
            score(&key, doc, &mut self.fuel)?;
        }
        for fts::RankedCursor(cursor) in winners.into_sorted_vec() {
            results.hits.push(fts::Hit {
                cursor,
                spans: vec![],
            });
        }
        Ok(results)
    }

    pub(super) fn search_document(
        &mut self,
        site: &Site,
        key: &RowKey,
        terms: &[ranking::Term],
        spans: bool,
    ) -> Result<ranking::Frequencies, Refusal> {
        let world = self.evaluator.world;
        let row = &world.rows[key];
        let relation = &self.evaluator.plan.relations[&site.relation];
        let mut fields = Vec::with_capacity(site.fields.len());
        for &field in &site.fields {
            let value = cfc::project_field(
                world,
                (site.relation, field),
                &relation.fields[&field].ty,
                row.fields.get(&field),
                self.labels,
            )?;
            self.value(&value)?;
            let Value::Text(t) = &*value.value else {
                return Err(Refusal::InvalidInput);
            };
            fields.push(t.clone());
        }
        self.charge(terms.len().saturating_mul(fields.len()))?;
        ranking::analyze(&fields, terms, spans, &mut self.fuel).map_err(search::fault)
    }
}
