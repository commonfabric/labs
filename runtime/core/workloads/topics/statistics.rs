//! The statistics that a measurement reports for its samples.

use serde_json::{Value as Json, json};

/// Summarizes `samples`, which are in milliseconds. A percentile is the
/// smallest sample that at least that share of the samples does not exceed.
pub fn timing_statistics(samples: &[f64]) -> Json {
    let mut times = samples.to_vec();
    times.sort_by(f64::total_cmp);
    let count = times.len();
    let percentile = |percent: usize| times[(count * percent).div_ceil(100) - 1];
    json!({
        "samples": count,
        "min_ms": times[0],
        "mean_ms": times.iter().sum::<f64>() / count as f64,
        "median_ms": (times[(count - 1) / 2] + times[count / 2]) / 2.0,
        "p75_ms": percentile(75),
        "p95_ms": percentile(95),
        "p99_ms": percentile(99),
        "max_ms": times[count - 1],
    })
}
