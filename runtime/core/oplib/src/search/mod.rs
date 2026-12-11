//! Ordered BM25 scoring and a reference-compatible text scan.

mod log;

use crate::{Fault, Fuel, text::Text, tokenize};

#[derive(Default)]
pub struct Options {
    pub weights: Option<Vec<f64>>,
    pub any: bool,
    pub prefix: bool,
}

pub struct Span {
    pub field: usize,
    pub start: usize,
    pub end: usize,
}

pub struct Hit {
    pub position: usize,
    pub score: f64,
    pub spans: Vec<Span>,
}

/// Compute normalized-query IDF from viewer-readable document counts.
pub fn inverse_frequencies(rows: usize, documents: &[usize]) -> Result<Vec<f64>, Fault> {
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
    let (k1, b) = (1.2, 0.75);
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

struct Frequencies {
    counts: Vec<Vec<usize>>,
    lengths: Vec<usize>,
    spans: Vec<Span>,
}

/// Scan visible rows in input order. The caller supplies only authorized rows.
pub fn search_text(
    rows: &[Vec<Text>],
    query: &Text,
    options: &Options,
    fuel: &mut Fuel,
) -> Result<Vec<Hit>, Fault> {
    let query = tokenize::tokenize(query, fuel)?;
    if query.is_empty() || rows.is_empty() {
        return Ok(Vec::new());
    }
    let prefix = options.prefix.then(|| query.last().unwrap().term.as_str());
    let mut terms = Vec::new();
    for token in &query {
        if !terms.contains(&token.term.as_str()) {
            terms.push(token.term.as_str());
        }
    }
    let fields = rows[0].len();
    let defaults = vec![1.0; fields];
    let weights = options.weights.as_deref().unwrap_or(&defaults);
    if weights.len() != fields
        || weights
            .iter()
            .any(|weight| !weight.is_finite() || *weight <= 0.0)
        || rows
            .iter()
            .any(|fields_in_row| fields_in_row.len() != fields)
    {
        return Err(Fault::Range);
    }

    let mut totals = vec![0; fields];
    let mut documents = vec![0; terms.len()];
    let mut analyzed = Vec::with_capacity(rows.len());
    for row in rows {
        let mut counts = vec![vec![0; fields]; terms.len()];
        let mut lengths = Vec::with_capacity(fields);
        let mut spans = Vec::new();
        for (field, text) in row.iter().enumerate() {
            let tokens = tokenize::tokenize(text, fuel)?;
            let count = tokens.len();
            lengths.push(count);
            totals[field] += count;
            fuel.charge((terms.len() as u64).saturating_mul(count as u64))?;
            for token in tokens {
                let mut matched = false;
                for (index, term) in terms.iter().enumerate() {
                    let found = if Some(*term) == prefix {
                        token.term.starts_with(term)
                    } else {
                        token.term == *term
                    };
                    if found {
                        counts[index][field] += 1;
                        matched = true;
                    }
                }
                if matched {
                    spans.push(Span {
                        field,
                        start: token.start,
                        end: token.end,
                    });
                }
            }
        }
        for (document, term) in documents.iter_mut().zip(&counts) {
            *document += usize::from(term.iter().any(|count| *count > 0));
        }
        analyzed.push(Frequencies {
            counts,
            lengths,
            spans,
        });
    }
    let averages = totals
        .iter()
        .map(|total| *total as f64 / rows.len() as f64)
        .collect::<Vec<_>>();
    let inverse = inverse_frequencies(rows.len(), &documents)?;
    let mut hits = Vec::new();
    for (position, row) in analyzed.into_iter().enumerate() {
        if row.spans.is_empty()
            || (!options.any
                && row
                    .counts
                    .iter()
                    .any(|term| term.iter().all(|value| *value == 0)))
        {
            continue;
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
            spans: row.spans,
        });
    }
    hits.sort_by(|left, right| {
        right
            .score
            .total_cmp(&left.score)
            .then(left.position.cmp(&right.position))
    });
    Ok(hits)
}
