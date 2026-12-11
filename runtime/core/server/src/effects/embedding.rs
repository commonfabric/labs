//! Fixed local embedding request identity and response decoding.

use commonfabric_core_oplib::{Fuel, vector::Vector};
use commonfabric_core_store::effects::Outcome;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub(crate) const SINK: &str = "loopback-embedding/v1";
pub(crate) const MAX_DIMENSION: usize = 32;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Profile {
    pub(crate) model: String,
    pub(crate) dimension: usize,
}

impl Profile {
    pub(super) fn valid(&self) -> bool {
        !self.model.is_empty()
            && self.model.len() <= 64
            && self
                .model
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
            && (1..=MAX_DIMENSION).contains(&self.dimension)
    }

    pub(crate) fn vector(&self, components: &[f64]) -> Option<Vector> {
        if self.dimension != components.len()
            || components
                .iter()
                .any(|v| !v.is_finite() || !(*v as f32).is_finite())
        {
            return None;
        }
        Vector::new(&self.model, components, &mut Fuel::new(128)).ok()
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    pub(crate) profile: Profile,
    pub(crate) text: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    embedding: Response,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Response {
    pub(crate) profile: Profile,
    pub(crate) vector: Vec<f64>,
}

pub(super) fn wire(key: &str, payload: &str) -> serde_json::Result<(Value, Profile)> {
    let request: Request = serde_json::from_str(payload)?;
    Ok((
        json!({"key":key,"text":request.text,"response":"embedding",
               "model":request.profile.model,"dimension":request.profile.dimension}),
        request.profile,
    ))
}

pub(super) fn decode(frame: &[u8], profile: &Profile) -> Option<Outcome> {
    let Envelope { embedding } = serde_json::from_slice(frame).ok()?;
    if embedding.profile != *profile {
        return None;
    }
    profile.vector(&embedding.vector)?;
    let Value::Object(value) = serde_json::to_value(embedding).ok()? else {
        return None;
    };
    Some(Outcome::Record(value))
}
