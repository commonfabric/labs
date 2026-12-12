//! Deterministic binary64 distance over finite, typed binary32 components.

use crate::{Fault, Fuel};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Metric {
    Cosine,
    Euclidean,
}

/// The source is `numbers` or the model digest. Length completes the origin.
#[derive(Clone, Debug, PartialEq)]
pub struct Vector {
    source: String,
    components: Vec<f32>,
}

impl Vector {
    /// Round once to binary32 and refuse overflow or a nonfinite input.
    pub fn new(source: &str, values: &[f64], fuel: &mut Fuel) -> Result<Self, Fault> {
        let work = (values.len() as u64).saturating_add(source.len() as u64);
        fuel.charge(work.max(1))?;
        let components = values
            .iter()
            .map(|value| {
                let rounded = *value as f32;
                rounded.is_finite().then_some(rounded).ok_or(Fault::Range)
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            source: source.into(),
            components,
        })
    }

    /// Returns whether this key can participate in any search at this site.
    pub fn searchable(&self, metric: Metric) -> bool {
        metric == Metric::Euclidean || self.components.iter().any(|&value| value != 0.0)
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn components(&self) -> &[f32] {
        &self.components
    }
}

// SEARCH-23 fixes both the accumulation order and the reduction tree.
// Each product and addition rounds separately, including in optimized builds.
fn sum(values: impl Iterator<Item = f64>) -> f64 {
    let mut lanes = [0.0; 8];
    for (index, value) in values.enumerate() {
        lanes[index % 8] += value;
    }
    combine(lanes)
}

fn combine(lanes: [f64; 8]) -> f64 {
    let [a, b, c, d, e, f, g, h] = lanes;
    ((a + b) + (c + d)) + ((e + f) + (g + h))
}

/// Prepared target reuses its norm when scanning a class of vectors.
pub struct Prepared<'a> {
    target: &'a Vector,
    metric: Metric,
    target_norm: f64,
}

impl<'a> Prepared<'a> {
    pub fn new(target: &'a Vector, metric: Metric, fuel: &mut Fuel) -> Result<Self, Fault> {
        let target_norm = match metric {
            Metric::Euclidean => {
                fuel.charge(1)?;
                0.0
            }
            Metric::Cosine => {
                fuel.charge((target.components.len() as u64).max(1))?;
                libm::sqrt(sum(target
                    .components
                    .iter()
                    .map(|value| f64::from(*value) * f64::from(*value))))
            }
        };
        Ok(Self {
            target,
            metric,
            target_norm,
        })
    }

    /// Return no distance for unlike sources, incompatible lengths or zero cosine norms.
    pub fn distance(
        &self,
        source: &str,
        components: impl ExactSizeIterator<Item = f32>,
        fuel: &mut Fuel,
    ) -> Result<Option<f64>, Fault> {
        fuel.charge(source.len().min(self.target.source.len()).max(1) as u64)?;
        if source != self.target.source || components.len() != self.target.components.len() {
            return Ok(None);
        }
        let lanes = components.len() as u64;
        let paired = components.zip(self.target.components.iter().copied());
        match self.metric {
            Metric::Euclidean => {
                fuel.charge(lanes.max(1))?;
                // Even usize::MAX squared binary32 differences fit in binary64.
                // A nonfinite input propagates through the nonnegative sum,
                // so one check after the reduction covers the whole row.
                let distance = libm::sqrt(sum(paired.map(|(row, target)| {
                    let delta = f64::from(row) - f64::from(target);
                    delta * delta
                })));
                if !distance.is_finite() {
                    Err(Fault::Range)
                } else {
                    Ok(Some(distance))
                }
            }
            Metric::Cosine if self.target_norm == 0.0 => {
                fuel.charge(1)?;
                Ok(None)
            }
            Metric::Cosine => {
                fuel.charge(lanes.saturating_mul(2))?;
                let mut squared = [0.0; 8];
                let mut products = [0.0; 8];
                for (index, (row, target)) in paired.enumerate() {
                    let row = f64::from(row);
                    squared[index % 8] += row * row;
                    products[index % 8] += row * f64::from(target);
                }
                let norm = libm::sqrt(combine(squared));
                if !norm.is_finite() {
                    return Err(Fault::Range);
                }
                if norm == 0.0 {
                    return Ok(None);
                }
                Ok(Some(1.0 - combine(products) / (norm * self.target_norm)))
            }
        }
    }
}

/// Return no distance for unlike types, different dimensionality, or zero cosine norms.
pub fn distance(
    left: &Vector,
    right: &Vector,
    metric: Metric,
    fuel: &mut Fuel,
) -> Result<Option<f64>, Fault> {
    Prepared::new(right, metric, fuel)?.distance(
        left.source(),
        left.components.iter().copied(),
        fuel,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn construction_rejects_nonfinite_and_binary32_overflow() {
        for n in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, f64::MAX] {
            assert_eq!(
                Vector::new("numbers", &[n], &mut Fuel::new(100)),
                Err(Fault::Range)
            );
        }
    }

    #[test]
    fn scans_reject_nonfinite_stored_components() {
        let mut fuel = Fuel::new(u64::MAX);
        let target = Vector::new("numbers", &[1.; 9], &mut fuel).unwrap();
        for metric in [Metric::Cosine, Metric::Euclidean] {
            let prepared = Prepared::new(&target, metric, &mut fuel).unwrap();
            for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                let mut row = [1.; 9];
                row[8] = invalid;
                assert_eq!(
                    prepared.distance("numbers", row.into_iter(), &mut fuel),
                    Err(Fault::Range)
                );
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    #[ignore = "runs the pattern-language TypeScript reference with Deno"]
    fn search_23_matches_typescript_distance_bits() {
        let script = r#"
            import { nearest, toVector } from "./base/pattern-language/src/search.ts";
            const values = (n, seed) => Array.from({length:n}, (_,i) =>
                (((i*71+seed*13)%101)-50) * 2 ** (((i+seed)%23)-12) / 7);
            const bits = new DataView(new ArrayBuffer(8));
            for (const n of [0,1,7,8,9,17,31,768,769]) {
                for (const metric of ["cosine","euclidean"]) {
                    for (let seed=0; seed<37; seed++) {
                        const [hit] = nearest([toVector(values(n,seed))], x=>x,
                            toVector(values(n,5)), {metric});
                        if (!hit) console.log("-");
                        else {
                            bits.setFloat64(0,hit.distance);
                            console.log(bits.getBigUint64(0).toString(16));
                        }
                    }
                }
            }
        "#;
        let reference = std::process::Command::new("deno")
            .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../.."))
            .args(["eval", "--no-config", script])
            .output()
            .unwrap();
        assert!(
            reference.status.success(),
            "{}",
            String::from_utf8_lossy(&reference.stderr)
        );
        let output = String::from_utf8(reference.stdout).unwrap();
        let mut lines = output.lines();
        let mut fuel = Fuel::new(u64::MAX);
        for n in [0, 1, 7, 8, 9, 17, 31, 768, 769] {
            let vector = |seed: i32| {
                let values = (0..n)
                    .map(|i| {
                        f64::from((i * 71 + seed * 13) % 101 - 50) * 2f64.powi((i + seed) % 23 - 12)
                            / 7.0
                    })
                    .collect::<Vec<_>>();
                Vector::new("numbers", &values, &mut Fuel::new(1000)).unwrap()
            };
            for metric in [Metric::Cosine, Metric::Euclidean] {
                for seed in 0..37 {
                    let d = distance(&vector(seed), &vector(5), metric, &mut fuel).unwrap();
                    let bits = d.map_or_else(|| "-".to_string(), |v| format!("{:x}", v.to_bits()));
                    assert_eq!(bits, lines.next().unwrap(), "{metric:?} n={n} seed={seed}");
                }
            }
        }
        assert_eq!(lines.next(), None);
    }
}
