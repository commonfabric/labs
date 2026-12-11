//! Deterministic binary64 distance over finite, typed binary32 components.

use crate::{Fault, Fuel};

#[derive(Clone, Copy)]
pub enum Metric {
    Cosine,
    Euclidean,
}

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

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn components(&self) -> &[f32] {
        &self.components
    }
}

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
                let mut invalid = false;
                let distance = libm::sqrt(sum(paired.map(|(row, target)| {
                    invalid |= !row.is_finite();
                    let delta = f64::from(row) - f64::from(target);
                    delta * delta
                })));
                if invalid {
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
                    if !row.is_finite() {
                        return Err(Fault::Range);
                    }
                    let row = f64::from(row);
                    squared[index % 8] += row * row;
                    products[index % 8] += row * f64::from(target);
                }
                let norm = libm::sqrt(combine(squared));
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
