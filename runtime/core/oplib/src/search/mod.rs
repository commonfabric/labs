//! Ordered BM25 scoring and a reference-compatible text scan.

mod log;

use crate::{Fault, Fuel, text::Text, tokenize};

pub use super::search_types::*;

/// Whether this build consumes materialized text documents.
pub const LOCAL_SCAN: bool = true;

impl Options {
    /// Checks field weights once a query has both terms and documents.
    pub fn validate_weights(&self, fields: usize) -> Result<(), Fault> {
        if let Some(weights) = &self.weights
            && (weights.len() != fields || weights.iter().any(|w| !w.is_finite() || *w <= 0.0))
        {
            return Err(Fault::Range);
        }
        Ok(())
    }
}

/// Compute normalized-query IDF from viewer-readable document counts.
pub fn inverse_frequencies(rows: usize, documents: &[usize]) -> Result<Vec<f64>, Fault> {
    inverse_frequencies_with_fuel(rows, documents, &mut Fuel::new(u64::MAX))
}

/// Computes IDF with a budget for every document count and logarithm.
pub fn inverse_frequencies_with_fuel(
    rows: usize,
    documents: &[usize],
    fuel: &mut Fuel,
) -> Result<Vec<f64>, Fault> {
    fuel.charge((documents.len() as u64).max(1))?;
    documents
        .iter()
        .map(|count| {
            if *count > rows {
                return Err(Fault::Range);
            }
            let count = *count as f64;
            Ok(log::natural(
                1.0 + (rows as f64 - count + 0.5) / (count + 0.5),
            ))
        })
        .collect()
}

/// BM25 saturation parameter, also used by the maximum score bound.
pub const K1: f64 = 1.2;

/// Score one row in query term order and then field order.
pub fn bm25(
    frequencies: &[impl AsRef<[usize]>],
    lengths: &[usize],
    averages: &[f64],
    weights: &[f64],
    inverse: &[f64],
    fuel: &mut Fuel,
) -> Result<f64, Fault> {
    let fields = lengths.len();
    fuel.charge(
        (frequencies.len() as u64)
            .saturating_add(fields as u64)
            .max(1),
    )?;
    if averages.len() != fields
        || weights.len() != fields
        || inverse.len() != frequencies.len()
        || frequencies.iter().any(|term| term.as_ref().len() != fields)
        || weights
            .iter()
            .any(|weight| !weight.is_finite() || *weight <= 0.0)
    {
        return Err(Fault::Range);
    }
    fuel.charge((frequencies.len() as u64).saturating_mul(fields as u64))?;
    let (k1, b) = (K1, 0.75);
    let mut score = 0.0;
    for (term, inverse_frequency) in frequencies.iter().zip(inverse) {
        let mut weighted = 0.0;
        for (field, frequency) in term.as_ref().iter().enumerate() {
            if averages[field] != 0.0 {
                let frequency = *frequency as f64;
                weighted += weights[field] * frequency * (k1 + 1.0)
                    / (frequency + k1 * (1.0 - b + b * lengths[field] as f64 / averages[field]));
            }
        }
        score += inverse_frequency * weighted;
    }
    Ok(score)
}

/// Term occurrences by field for one document.
pub struct Frequencies {
    pub counts: Vec<Vec<usize>>,
    pub lengths: Vec<usize>,
    pub spans: Vec<Span>,
}

/// One exact or prefix term in normalized query order.
#[derive(PartialEq, Eq)]
pub struct Term {
    pub text: String,
    pub prefix: bool,
}

impl Term {
    /// Tests one normalized document token against this term.
    pub fn matches(&self, token: &str) -> bool {
        if self.prefix {
            token.starts_with(&self.text)
        } else {
            token == self.text
        }
    }
}

/// Largest normalized term that fits a part-qualified FTS5 query.
pub const MAX_TERM_BYTES: usize = 32_750;

/// Tokenizes and deduplicates exact terms, preserving the trailing prefix.
pub fn query_terms(query: &Text, prefix: bool, fuel: &mut Fuel) -> Result<Vec<Term>, Fault> {
    collect_terms(tokenize::tokenize(query, fuel)?, prefix, fuel)
}

fn collect_terms(
    query: Vec<tokenize::Token>,
    prefix: bool,
    fuel: &mut Fuel,
) -> Result<Vec<Term>, Fault> {
    let last = query.len().saturating_sub(1);
    let mut terms = Vec::new();
    for (index, token) in query.into_iter().enumerate() {
        let term = Term {
            text: token.term,
            prefix: prefix && index == last,
        };
        let mut seen = false;
        for existing in &terms {
            fuel.charge(term.text.len().max(1) as u64)?;
            if term == *existing {
                seen = true;
                break;
            }
        }
        if !seen {
            fuel.charge(1)?;
            terms.push(term);
        }
    }
    Ok(terms)
}

/// Tokenizes one document. A streaming scan needs spans only for winners.
pub fn analyze(
    row: &[Text],
    terms: &[Term],
    spans_needed: bool,
    fuel: &mut Fuel,
) -> Result<Frequencies, Fault> {
    let fields = row.len();
    if terms.len().saturating_mul(fields.max(1)) > crate::collections::MAX_VALUE_BYTES / 32 {
        return Err(Fault::Range);
    }
    let mut counts = vec![vec![0; fields]; terms.len()];
    let mut lengths = Vec::with_capacity(fields);
    let mut spans = Vec::new();
    for (field, text) in row.iter().enumerate() {
        let tokens = tokenize::tokenize(text, fuel)?;
        let count = tokens.len();
        lengths.push(count);
        for token in tokens {
            let mut matched = false;
            for (index, term) in terms.iter().enumerate() {
                fuel.charge((term.text.len() as u64).saturating_mul(2).max(1))?;
                if term.matches(&token.term) {
                    counts[index][field] += 1;
                    matched = true;
                }
            }
            if matched && spans_needed {
                fuel.charge(3)?;
                spans.push(Span {
                    field,
                    start: token.start,
                    end: token.end,
                });
            }
        }
    }
    Ok(Frequencies {
        counts,
        lengths,
        spans,
    })
}

/// Scan visible rows in input order. The caller supplies only authorized rows.
pub fn search_text(
    rows: &[Vec<Text>],
    query: &Text,
    options: &Options,
    fuel: &mut Fuel,
) -> Result<Vec<Hit>, Fault> {
    search_numbered(rows, query, options, &[], fuel)
}

/// Scores a materialized collection with its index entry numbers. An
/// unnumbered array enters in input order. Ties always use input order.
pub fn search_numbered(
    rows: &[Vec<Text>],
    query: &Text,
    options: &Options,
    numbers: &[u64],
    fuel: &mut Fuel,
) -> Result<Vec<Hit>, Fault> {
    if !numbers.is_empty() && numbers.len() != rows.len() {
        return Err(Fault::Range);
    }
    let query = tokenize::tokenize(query, fuel)?;
    if query.is_empty() || rows.is_empty() {
        return Ok(Vec::new());
    }
    let terms = collect_terms(query, options.prefix, fuel)?;
    let fields = rows[0].len();
    let field_work = (fields as u64).saturating_add(rows.len() as u64).max(1);
    fuel.charge(field_work)?;
    let defaults = vec![1.0; fields];
    let weights = options.weights.as_deref().unwrap_or(&defaults);
    options.validate_weights(fields)?;
    if rows
        .iter()
        .any(|fields_in_row| fields_in_row.len() != fields)
    {
        return Err(Fault::Range);
    }

    // Reserve all per-row matrices before allocating any of them. Even an
    // empty field list needs one vector per term.
    let counts_per_row = terms.len().checked_mul(fields.max(1)).ok_or(Fault::Range)?;
    let counts_work = rows
        .len()
        .checked_mul(counts_per_row)
        .filter(|&size| size <= crate::collections::MAX_VALUE_BYTES / 32)
        .ok_or(Fault::Range)?;
    fuel.charge(counts_work as u64)?;
    let mut totals = vec![0; fields];
    let mut documents = vec![0; terms.len()];
    let mut analyzed = Vec::with_capacity(rows.len());
    for row in rows {
        let item = analyze(row, &terms, true, fuel)?;
        for (total, length) in totals.iter_mut().zip(&item.lengths) {
            *total += length;
        }
        for (document, term) in documents.iter_mut().zip(&item.counts) {
            *document += usize::from(term.iter().any(|count| *count > 0));
        }
        analyzed.push(item);
    }
    let averages = totals
        .iter()
        .map(|total| *total as f64 / rows.len() as f64)
        .collect::<Vec<_>>();
    let inverse = inverse_frequencies_with_fuel(rows.len(), &documents, fuel)?;
    let mut hits = Vec::new();
    let mut order: Vec<_> = (0..rows.len()).rev().collect();
    if !numbers.is_empty() {
        order.sort_unstable_by_key(|&i| std::cmp::Reverse(numbers[i]));
    }
    let mut recent = 0;
    for position in order {
        let row = &mut analyzed[position];
        if row.spans.is_empty()
            || (!options.any
                && row
                    .counts
                    .iter()
                    .any(|term| term.iter().all(|value| *value == 0)))
        {
            continue;
        }
        if !options.any
            || !row
                .counts
                .iter()
                .zip(&documents)
                .any(|(counts, &df)| df <= SEARCH_SCORE_LIMIT && counts.iter().any(|&tf| tf > 0))
        {
            if recent == SEARCH_SCORE_LIMIT {
                continue;
            }
            recent += 1;
        }
        let score = bm25(
            &row.counts,
            &row.lengths,
            &averages,
            weights,
            &inverse,
            fuel,
        )?;
        hits.push(Hit {
            position,
            score,
            spans: std::mem::take(&mut row.spans),
        });
    }
    let comparisons = hits.len() as u64 * u64::from(hits.len().next_power_of_two().ilog2());
    fuel.charge(comparisons)?;
    hits.sort_by(|left, right| {
        right
            .score
            .total_cmp(&left.score)
            .then(left.position.cmp(&right.position))
    });
    hits.truncate(SEARCH_RESULT_LIMIT);
    Ok(hits)
}
