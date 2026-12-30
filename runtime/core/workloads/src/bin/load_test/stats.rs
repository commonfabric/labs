//! Joins writer receipts and subscriber deltas by space and delivery order.
use commonfabric_core_client::Id;
use serde_json::{Value, json};
use std::{collections::HashMap, time::Instant};

fn ms(seconds: f64) -> f64 {
    (seconds * 1e6).round() / 1000.
}

pub fn distribution(mut samples: Vec<f64>) -> Value {
    samples.sort_unstable_by(f64::total_cmp);
    let n = samples.len();
    if n == 0 {
        return json!({"n":0});
    }
    let p = |pct: usize| ms(samples[(n * pct).div_ceil(100) - 1]);
    json!({
        "n": n, "min": ms(samples[0]), "mean": ms(samples.iter().sum::<f64>() / n as f64),
        "p50": p(50), "p75": p(75), "p95": p(95), "p99": p(99), "max": p(100)
    })
}

#[derive(Default)]
pub struct Observations {
    pub user: usize,
    pub pending: HashMap<Id, Instant>,
    pub commits: Vec<(u64, Instant, Instant)>,
    pub deltas: Vec<Instant>,
    pub refusals: usize,
    pub frames: Vec<Instant>,
    pub lateness: Vec<f64>,
    pub error: Option<String>,
}

pub fn summarize(
    rows: &[Observations],
    rooms: usize,
    users: usize,
    end: Instant,
    seconds: f64,
) -> Value {
    let mut writes = HashMap::new();
    let mut commit = vec![];
    let mut latency = vec![];
    let mut frames = 0;
    let mut refusals = 0;
    let mut outstanding = 0;
    let mut timely = 0;
    let mut unmatched = 0;
    let mut late = vec![];
    let mut errors = vec![];
    let mut expected = 0;
    for row in rows {
        let room = row.user % rooms;
        refusals += row.refusals;
        outstanding += row.pending.len();
        late.extend_from_slice(&row.lateness);
        frames += row.frames.iter().filter(|&&t| t <= end).count();
        if let Some(e) = &row.error {
            errors.push(e);
        }
        for &(position, start, ack) in &row.commits {
            if writes.insert((room, position), (row.user, start)).is_some() {
                unmatched += 1;
            }
            commit.push((ack - start).as_secs_f64());
            timely += usize::from(ack <= end);
            expected += (users - 1 - room) / rooms;
        }
    }
    let mut peers = 0;
    for row in rows {
        for (index, &at) in row.deltas.iter().enumerate() {
            let position = index as u64;
            match writes.get(&(row.user % rooms, position)) {
                Some(&(sender, start)) if sender != row.user && at >= start => {
                    latency.push((at - start).as_secs_f64());
                    peers += usize::from(at <= end);
                }
                Some(&(sender, _)) if sender == row.user => (),
                _ => unmatched += 1,
            }
        }
    }
    json!({
        "commit_ms": distribution(commit), "peer_ms": distribution(latency),
        "scheduled_lag_ms": distribution(late),
        "commits_in_window": timely, "commits_s": timely as f64 / seconds,
        "frames_s": frames as f64 / seconds, "peer_s": peers as f64 / seconds,
        "expected_peers": expected, "unmatched": unmatched,
        "refusals": refusals, "pending": outstanding, "errors": errors.len(),
        "disconnects": errors.iter().filter(|e| e.contains("Disconnected")
            || e.contains("reset") || e.contains("closed")).count(),
        "first_error": errors.first()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nearest_rank_preserves_tails_and_empty_samples() {
        assert_eq!(distribution(vec![])["n"], 0);
        let d = distribution((1..=100).rev().map(|x| x as f64 / 1000.).collect());
        assert_eq!(
            (d["p50"].as_f64(), d["p95"].as_f64(), d["p99"].as_f64()),
            (Some(50.), Some(95.), Some(99.))
        );
        assert_eq!(
            (d["min"].as_f64(), d["mean"].as_f64(), d["p75"].as_f64()),
            (Some(1.), Some(50.5), Some(75.))
        );
    }
    #[test]
    fn peer_delivery_can_precede_receipt_and_excludes_self() {
        let start = Instant::now();
        let end = start + std::time::Duration::from_secs(1);
        let rows = [
            Observations {
                commits: vec![(0, start, end)],
                deltas: vec![end],
                ..Default::default()
            },
            Observations {
                user: 1,
                deltas: vec![start],
                ..Default::default()
            },
        ];
        let s = summarize(&rows, 1, 2, end, 1.);
        assert_eq!(s["peer_ms"]["n"], 1);
        assert_eq!(s["peer_ms"]["p95"], 0.);
        assert_eq!(s["expected_peers"], 1);
    }
}
