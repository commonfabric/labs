//! A repeatable embedding sink with a complete delivery record.

use commonfabric_core_exec::{
    effects::embed::{EmbeddingBinding, decode_embedding_response},
    outbox::{RequestId, SinkId},
};
use commonfabric_core_ir::{bundle::content_hash, plan::Text};
use commonfabric_core_server::connectors::{Connector, Delivery, Reply};

pub struct Record {
    pub binding: EmbeddingBinding,
    pub digest: [u8; 32],
    pub payload: Vec<u8>,
    pub idempotency_key: RequestId,
}

pub struct EmbeddingTestConnector {
    pub binding: EmbeddingBinding,
    pub received: Vec<Record>,
}

impl EmbeddingTestConnector {
    pub fn new(binding: EmbeddingBinding) -> Self {
        Self {
            binding,
            received: Vec::new(),
        }
    }

    // Expand the request digest in blocks. Half-integer coordinates ensure
    // that even a one-dimensional response has a nonzero norm.
    fn response(&self, digest: [u8; 32]) -> Vec<u8> {
        let mut values = Vec::with_capacity(self.binding.dimension);
        let mut block = digest;
        while values.len() < self.binding.dimension {
            let remaining = self.binding.dimension - values.len();
            values.extend(block.iter().take(remaining).map(|&v| f64::from(v) - 127.5));
            block = content_hash(&block);
        }
        let norm = values.iter().map(|v| v * v).sum::<f64>().sqrt();
        values
            .into_iter()
            .flat_map(|v| ((v / norm) as f32).to_be_bytes())
            .collect()
    }
}

impl Connector for EmbeddingTestConnector {
    fn sink_id(&self) -> SinkId {
        self.binding.sink_id
    }

    fn accepts(&self, bytes: &[u8]) -> bool {
        Text::from_index_key(bytes).is_ok()
    }

    fn send(&mut self, delivery: Delivery<'_>) -> Reply {
        let digest = self.binding.digest(delivery.bytes);
        self.received.push(Record {
            binding: self.binding,
            digest,
            payload: delivery.bytes.to_vec(),
            idempotency_key: delivery.idempotency_key,
        });
        Reply::Immediate(Ok(self.response(digest)))
    }

    fn decodes(&self, bytes: &[u8]) -> bool {
        decode_embedding_response(self.binding, bytes).is_ok()
    }
}
