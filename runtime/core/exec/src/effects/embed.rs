//! Embedding responses and standing demand from a vector index.

use commonfabric_core_ir::plan::Component;

use crate::Refusal;

#[cfg(not(target_arch = "wasm32"))]
pub use index::*;

/// Encodes one finite vector for storage as the answer of a service (SEARCH-6).
#[cfg(not(target_arch = "wasm32"))]
pub fn encode_embedding_components(
    dimension: usize,
    components: &[f32],
) -> Result<Vec<u8>, Refusal> {
    if dimension == 0 || components.len() != dimension || !components.iter().all(|v| v.is_finite())
    {
        return Err(Refusal::InvalidInput);
    }
    Ok(components
        .iter()
        .copied()
        .flat_map(f32::to_be_bytes)
        .collect())
}

/// A frame contains exactly one big-endian binary32 per bound dimension.
/// The binding supplies all metadata, including the length (SEARCH-6).
pub fn decode_embedding_components(
    dimension: usize,
    bytes: &[u8],
) -> Result<Vec<Component>, Refusal> {
    let (words, tail) = bytes.as_chunks::<4>();
    if dimension == 0 || words.len() != dimension || !tail.is_empty() {
        return Err(Refusal::InvalidInput);
    }
    words
        .iter()
        .map(|word| Component::new(f32::from_be_bytes(*word)).map_err(|_| Refusal::InvalidInput))
        .collect()
}

#[cfg(not(target_arch = "wasm32"))]
mod index {
    use std::collections::BTreeMap;

    use commonfabric_core_ir::{
        bundle::content_hash,
        identity::Id,
        plan::{Text, VectorOrigin},
    };
    use commonfabric_core_kernel::{Clearance, FactoredLabel};
    use commonfabric_core_oplib::Fuel;
    pub use commonfabric_core_oplib::vector::{Metric, Vector};
    use commonfabric_core_store::{
        LabelClassId,
        binding::{Error, Result},
        events::PrincipalId,
        labels::LabelStore,
        outbox::Outbox,
        sequencer::{BatchReport, QueuedEvent},
        vectors::{Entry, RowKey},
    };

    use super::decode_embedding_components;
    use crate::{
        Value,
        demand::Consumer,
        outbox::{
            Failure, OutboxCheck, OutboxResponse, SinkId, State,
            derived::{
                Asking, Binding, Demand, DerivedFailure, DerivedRequests, DerivedState, Site,
                embedding_parameters, request_digest,
            },
        },
        runtime::numeric,
    };

    /// The installed model and response shape for a repeatable sink.
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct EmbeddingBinding {
        pub sink_id: SinkId,
        pub model_id: [u8; 32],
        pub dimension: usize,
    }

    /// Identifies comparable vectors independently of the endpoint serving the model.
    pub fn embedding_origin(model_id: [u8; 32], dimension: usize) -> VectorOrigin {
        VectorOrigin::Model {
            digest: content_hash(&embedding_parameters(model_id, dimension)),
        }
    }

    impl EmbeddingBinding {
        /// Returns the origin stored with each result, including copies in row fields.
        pub fn origin(self) -> VectorOrigin {
            embedding_origin(self.model_id, self.dimension)
        }

        /// Returns the model-dependent part of the derived request key.
        pub fn parameters(self) -> Vec<u8> {
            embedding_parameters(self.model_id, self.dimension)
        }

        /// Identifies a request for the canonical text payload at this sink.
        pub fn digest(self, text: &[u8]) -> [u8; 32] {
            request_digest(self.sink_id, &self.parameters(), text)
        }
    }

    /// Stamps finite components with the origin of the binding used for demand.
    pub fn decode_embedding_response(
        binding: EmbeddingBinding,
        bytes: &[u8],
    ) -> std::result::Result<Value, Failure> {
        let components =
            decode_embedding_components(binding.dimension, bytes).map_err(|_| Failure::Decode)?;
        Ok(Value::Vector {
            origin: binding.origin(),
            components,
        })
    }

    /// Projects a stored or derived vector with its own origin into the search index.
    pub fn index_key(value: &Value) -> Result<Option<Vector>> {
        match value {
            Value::Undefined => Ok(None),
            Value::Vector { origin, components } => {
                numeric::vector(origin, components, &mut Fuel::new(u64::MAX))
                    .map(Some)
                    .map_err(|_| Error::Format("Invalid embedding vector"))
            }
            _ => Err(Error::Format("Expected a vector key")),
        }
    }

    /// Only a ready response supplies a key. Its label includes the request and sink.
    #[derive(Debug, Eq, PartialEq)]
    pub enum EmbeddingState {
        Pending,
        Ready {
            vector: Value,
            response_label: FactoredLabel,
        },
        Failed(DerivedFailure),
    }

    impl EmbeddingState {
        /// Returns the optional key of a nearest search (SEARCH-2).
        pub fn key(&self) -> Result<Option<Vector>> {
            match self {
                Self::Ready { vector, .. } => index_key(vector),
                Self::Pending | Self::Failed(_) => Ok(None),
            }
        }
    }

    /// A committed row projection. The authenticated class includes the row's
    /// existence and the control flow that selected its text.
    #[derive(Clone)]
    pub struct EmbeddingText {
        pub position: u64,
        pub existence: LabelClassId,
        pub class: LabelClassId,
        pub text: Text,
    }

    /// One maintained index over a derived request site (SEARCH-31).
    pub struct EmbeddingIndex {
        site: Site,
        binding: EmbeddingBinding,
        policy: Binding,
        rows: BTreeMap<Id, EmbeddingText>,
        rule: DerivedRequests,
    }

    impl EmbeddingIndex {
        /// Installs the demand of an index. Writes count for the person who
        /// sent the event, or for the visitors together, even without a subscription.
        pub fn new(site: Site, binding: EmbeddingBinding, policy: Binding) -> Result<Self> {
            if binding.dimension == 0
                || binding.sink_id != policy.sink_id
                || binding.parameters() != policy.parameters
            {
                return Err(Error::Format("Invalid embedding index binding"));
            }
            Ok(Self {
                rule: DerivedRequests::new(site.clone(), policy.clone()),
                site,
                binding,
                policy,
                rows: BTreeMap::new(),
            })
        }

        fn demand(&self, id: Id) -> Demand {
            Demand {
                consumer: Consumer::Rule(self.site.handler.into()),
                row: *id.as_bytes(),
            }
        }

        /// Applies text changes and removals, then fires once for the entire
        /// batch. An empty batch advances debounce and freshness timers.
        pub fn write(
            &mut self,
            changes: impl IntoIterator<Item = (Id, Option<EmbeddingText>)>,
            outbox: &mut Outbox,
            check: &OutboxCheck<'_>,
            event: QueuedEvent,
        ) -> Result<BatchReport> {
            let now = event
                .admitted_at_ms
                .try_into()
                .map_err(|_| Error::Format("Negative request time"))?;
            let person = PrincipalId(event.principal);
            let store = outbox.store();
            let roles = crate::roles::SpaceRoles::new(store.members());
            // A standalone index has no space genesis. Its counts belong to
            // the instance of the index alone.
            let space = store
                .space_genesis()?
                .map_or(self.site.instance, |g| g.space_id);
            let asking = Asking {
                person,
                payer: roles.payer(space, person),
            };
            for (id, change) in changes {
                let demand = self.demand(id);
                if let Some(row) = change {
                    self.rule.demand(
                        demand,
                        asking,
                        row.class,
                        row.text.index_key().to_vec(),
                        now,
                    );
                    self.rows.insert(id, row);
                } else {
                    self.rule.release(demand);
                    self.rows.remove(&id);
                }
            }
            self.rule.fire(outbox, check, event)
        }

        /// Reprojects all current rows against the replacement model. The
        /// durable relation retains results under their original digests.
        pub fn rebind(
            &mut self,
            binding: EmbeddingBinding,
            outbox: &mut Outbox,
            check: &OutboxCheck<'_>,
            event: QueuedEvent,
        ) -> Result<BatchReport> {
            if binding == self.binding {
                return self.rule.fire(outbox, check, event);
            }
            let mut policy = self.policy.clone();
            policy.parameters = binding.parameters();
            let mut next = Self::new(self.site.clone(), binding, policy)?;
            let previous = outbox.ready()?;
            let changes = self.rows.iter().map(|(&id, row)| (id, Some(row.clone())));
            let report = next.write(changes, outbox, check, event)?;
            if report.accepted != 1 {
                return Ok(report);
            }
            *self = next;
            // Delivery carries only text. Retire unreserved work for this
            // receiver before dispatch can route it to the replacement model.
            for id in previous {
                if let Some(request) = outbox.request(id)?
                    && request.sink_id == binding.sink_id
                    && request.binding.instance == self.site.instance
                    && request.binding.handler == self.site.receiver
                    && request.state == State::Pending
                    && request.attempt == 0
                {
                    outbox.settle(&request, OutboxResponse::Error(Failure::Canceled))?;
                }
            }
            Ok(report)
        }

        /// Settles the response row named by the logged internal event.
        pub fn receive(&self, outbox: &mut Outbox, event: QueuedEvent) -> Result<BatchReport> {
            self.rule.receive(outbox, event)
        }

        /// Projects one current key into the store's vector index. Even an
        /// undefined key contributes its request class to strict membership.
        pub fn entry(
            &self,
            relation: u32,
            id: Id,
            outbox: &Outbox,
            classes: &LabelStore,
            clearance: &Clearance,
            now_ms: u64,
        ) -> Result<Option<Entry>> {
            let Some(state) = self.read(id, outbox, clearance, now_ms)? else {
                return Ok(None);
            };
            let row = &self.rows[&id];
            let class = match &state {
                EmbeddingState::Ready { response_label, .. } => classes
                    .find_class(response_label)
                    .ok_or(Error::Format("Missing embedding response class"))?,
                _ => row.class,
            };
            Ok(Some(Entry {
                row: RowKey {
                    relation,
                    id: id.as_bytes().to_vec(),
                },
                position: row.position,
                existence: row.existence,
                contribution: class,
                key_label: class,
                equality: vec![],
                key: state.key()?,
            }))
        }

        /// Reads only the current digest through the derived rule's label checks.
        pub fn read(
            &self,
            id: Id,
            outbox: &Outbox,
            clearance: &Clearance,
            now_ms: u64,
        ) -> Result<Option<EmbeddingState>> {
            let Some(row) = self.rows.get(&id) else {
                return Ok(None);
            };
            let state = self
                .rule
                .read(outbox, self.demand(id), row.class, clearance, now_ms)?;
            Ok(state.map(|state| match state {
                DerivedState::Pending { .. } => EmbeddingState::Pending,
                DerivedState::Failed { failure, .. } => EmbeddingState::Failed(failure),
                DerivedState::Ready {
                    payload_bytes,
                    response_label,
                    ..
                } => match decode_embedding_response(self.binding, &payload_bytes) {
                    Ok(vector) => EmbeddingState::Ready {
                        vector,
                        response_label,
                    },
                    Err(error) => EmbeddingState::Failed(DerivedFailure::Sink(error)),
                },
            }))
        }
    }
}
