//! Sends one text to the deployment's embeddings endpoint. Only the finite
//! components of a single vector enter the response row (SEARCH-30 to 33).

use std::sync::Arc;

use axum::http::{Request, header::CONTENT_TYPE};
use commonfabric_core_exec::{
    effects::embed::{EmbeddingBinding, decode_embedding_components},
    outbox::{Failure, SinkId},
};
use commonfabric_core_ir::bundle::content_hash;
use serde::Deserialize;

use super::{
    Connector, Delivery, Reply,
    http::{Endpoint, ExchangeFailure, HttpConfig, Response},
};

pub(crate) struct Embed {
    endpoint: Arc<Endpoint>,
    model: String,
    dimension: usize,
}

impl Embed {
    pub(crate) fn new(
        config: HttpConfig,
        model: String,
        dimension: usize,
    ) -> Result<Self, Failure> {
        // Budget the JSON envelope and one 0.0 plus a separator per
        // component. The HTTP reader also bounds longer numbers and metadata.
        const ENVELOPE: usize = br#"{"data":[{"embedding":[]}]}"#.len() - 1;
        let available = config.max_response_bytes.saturating_sub(ENVELOPE);
        if model.trim().is_empty()
            || dimension == 0
            || dimension > available / 4
            || config.headers.contains_key(CONTENT_TYPE)
        {
            return Err(Failure::Destination);
        }
        Ok(Self {
            endpoint: Endpoint::new(config)?,
            model,
            dimension,
        })
    }

    pub(crate) fn binding(&self) -> EmbeddingBinding {
        EmbeddingBinding {
            sink_id: self.sink_id(),
            model_id: content_hash(self.model.as_bytes()),
            dimension: self.dimension,
        }
    }

    fn request(&self, text: &[u8]) -> Option<Request<Vec<u8>>> {
        let input = std::str::from_utf8(text).ok()?;
        let body = serde_json::json!({
            "input": input, "model": self.model, "dimensions": self.dimension,
        });
        Request::post(self.endpoint.config.url.path())
            .header(CONTENT_TYPE, "application/json")
            .body(serde_json::to_vec(&body).ok()?)
            .ok()
    }
}

impl Connector for Embed {
    fn sink_id(&self) -> SinkId {
        self.endpoint.config.sink_id
    }

    fn accepts(&self, bytes: &[u8]) -> bool {
        std::str::from_utf8(bytes).is_ok()
    }

    fn send(&mut self, delivery: Delivery<'_>) -> Reply {
        let request = self.request(delivery.bytes);
        let dimension = self.dimension;
        self.endpoint.send(delivery, request, move |response| {
            answer(response, dimension)
        })
    }

    fn decodes(&self, bytes: &[u8]) -> bool {
        self.endpoint.valid(bytes) && decode_embedding_components(self.dimension, bytes).is_ok()
    }

    fn complete_end_frame(&self) -> bool {
        true
    }
}

#[derive(Deserialize)]
struct Answer {
    data: [Item; 1],
}

#[derive(Deserialize)]
struct Item {
    embedding: Vec<f32>,
}

async fn answer(mut response: Response, dimension: usize) -> Result<Vec<u8>, ExchangeFailure> {
    super::model::check_status(response.status)?;
    let mut bytes = Vec::new();
    while let Some(part) = response.read().await? {
        bytes.extend(part);
    }
    decode(&bytes, dimension)
}

fn decode(bytes: &[u8], dimension: usize) -> Result<Vec<u8>, ExchangeFailure> {
    let Answer { data: [item] } =
        serde_json::from_slice(bytes).map_err(|_| ExchangeFailure::DecodeError)?;
    if item.embedding.len() != dimension || !item.embedding.iter().all(|v| v.is_finite()) {
        return Err(ExchangeFailure::DecodeError);
    }
    Ok(item
        .embedding
        .into_iter()
        .flat_map(f32::to_be_bytes)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_exactly_one_finite_vector_of_the_bound_length() {
        let reply = br#"{"data":[{"index":0,"embedding":[1.5,-2]}]}"#;
        let Ok(value) = decode(reply, 2) else {
            panic!("valid embedding was refused")
        };
        assert_eq!(
            value,
            [1.5f32.to_be_bytes(), (-2f32).to_be_bytes()].concat()
        );
        assert!(decode(reply, 1).is_err());
        for invalid in [
            r#"{"data":[]}"#,
            r#"{"data":[{"embedding":[1]},{"embedding":[2]}]}"#,
            r#"{"data":[{"embedding":[1e100]}]}"#,
            r#"{"data":[{"embedding":["one"]}]}"#,
        ] {
            assert!(decode(invalid.as_bytes(), 1).is_err());
        }
    }
}
