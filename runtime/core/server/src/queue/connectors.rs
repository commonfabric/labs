//! Builds a space's trusted connector registry from operator configuration.
//! A binding names an existing send grant. Startup never issues a grant.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use axum::http::{HeaderMap, HeaderName, Method};
use commonfabric_core_exec::outbox::SinkSpec;
use commonfabric_core_ir::plan::{EffectId, PlanHash, SiteId};
use commonfabric_core_kernel::{Confidentiality, IntegrityAtom};
use commonfabric_core_server::{
    HostResult,
    auth::{parse_did, space_digest},
    connectors::{
        Connector, Delivery, Registry, Reply, SinkBinding,
        http::{HttpConfig, HttpConnector, HttpRequest},
        model::ModelConnector,
    },
};
use commonfabric_core_store::events::PrincipalId;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Sink {
    sink_id: String,
    url: String,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    idempotency_header: Option<String>,
    timeout_ms: u64,
    max_response_bytes: usize,
    #[serde(default)]
    max_retries: u32,
    #[serde(default)]
    idempotent: bool,
    #[serde(default)]
    repeatable: bool,
    #[serde(default)]
    ceiling: Confidentiality,
    #[serde(default)]
    response_confidentiality: Confidentiality,
    #[serde(default)]
    integrity: Vec<IntegrityAtom>,
    connector: Protocol,
    bindings: Vec<Binding>,
}

impl Sink {
    pub(super) fn has_headers(&self) -> bool {
        !self.headers.is_empty()
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum Protocol {
    Http {
        methods: Vec<String>,
    },
    Post {
        path: String,
    },
    Model {
        default: String,
        allowed: BTreeSet<String>,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    plan_hash: String,
    effect: u32,
    name: String,
    site: String,
    grant: String,
    lifetime_ms: u64,
    demand_installer: Option<String>,
}

fn digest(value: &str) -> HostResult<[u8; 32]> {
    space_digest(value)
        .filter(|_| value.len() == 64)
        .ok_or_else(|| "Expected a lowercase hex digest".into())
}

impl Binding {
    fn resolve(self) -> HostResult<SinkBinding> {
        Ok(SinkBinding {
            plan: PlanHash(digest(&self.plan_hash)?),
            effect: EffectId(self.effect),
            name: self.name,
            site: SiteId(digest(&self.site)?),
            grant: digest(&self.grant)?,
            lifetime: Duration::from_millis(self.lifetime_ms),
            demand_installer: self
                .demand_installer
                .map(|did| {
                    parse_did(&did)
                        .map(|id| PrincipalId(id.digest()))
                        .ok_or("Invalid installer DID")
                })
                .transpose()?,
        })
    }
}

/// Sends raw effect payloads as bodies to one operator-selected HTTP path.
/// The HTTP connector owns validation, credentials and idempotency headers.
struct Post(HttpConnector, HttpRequest);

impl Connector for Post {
    fn sink_id(&self) -> [u8; 32] {
        self.0.sink_id()
    }
    fn accepts(&self, bytes: &[u8]) -> bool {
        self.0.accepts(&self.1.encode(bytes))
    }
    fn send(&mut self, delivery: Delivery<'_>) -> Reply {
        self.0.send(Delivery {
            bytes: &self.1.encode(delivery.bytes),
            ..delivery
        })
    }
    fn decodes(&self, bytes: &[u8]) -> bool {
        self.0.decodes(bytes)
    }
    fn complete_end_frame(&self) -> bool {
        self.0.complete_end_frame()
    }
}

pub(super) fn registry(sinks: Vec<Sink>) -> HostResult<Option<Registry>> {
    if sinks.is_empty() {
        return Ok(None);
    }
    let mut registry = Registry::default();
    for sink in sinks {
        let sink_id = digest(&sink.sink_id)?;
        if sink.bindings.is_empty() || (!sink.idempotent && sink.max_retries > 0) {
            return Err("Invalid sink bindings or retry policy".into());
        }
        let mut headers = HeaderMap::new();
        for (name, value) in sink.headers {
            if headers
                .insert(name.parse::<HeaderName>()?, value.parse()?)
                .is_some()
            {
                return Err("Duplicate connector header".into());
            }
        }
        let config = HttpConfig {
            sink_id,
            url: sink.url.parse()?,
            headers,
            idempotency_header: sink
                .idempotency_header
                .as_deref()
                .unwrap_or("idempotency-key")
                .parse()?,
            timeout: Duration::from_millis(sink.timeout_ms),
            max_response_bytes: sink.max_response_bytes,
        };
        let spec = SinkSpec {
            sink_id,
            ceiling: sink.ceiling,
            integrity: sink.integrity,
            response_confidentiality: sink.response_confidentiality,
            repeatable: sink.repeatable,
            idempotent: sink.idempotent,
            max_retries: sink.max_retries,
            max_response_bytes: sink.max_response_bytes,
        };
        let bindings = sink
            .bindings
            .into_iter()
            .map(Binding::resolve)
            .collect::<HostResult<_>>()?;
        match sink.connector {
            Protocol::Http { methods } => {
                let methods = methods
                    .iter()
                    .map(|s| s.parse())
                    .collect::<Result<_, _>>()?;
                let http =
                    HttpConnector::new(config, methods).map_err(|_| "Invalid HTTP connector")?;
                registry.register(spec, http, bindings)?;
            }
            Protocol::Post { path } => {
                let http = HttpConnector::new(config, vec![Method::POST])
                    .map_err(|_| "Invalid POST connector")?;
                let post = Post(
                    http,
                    HttpRequest {
                        headers: Default::default(),
                        method: "POST".into(),
                        path,
                    },
                );
                if !post.accepts(&[]) {
                    return Err("Invalid POST path".into());
                }
                registry.register(spec, post, bindings)?;
            }
            Protocol::Model { default, allowed } => {
                let model = ModelConnector::new(config, default, allowed)
                    .map_err(|_| "Invalid model connector")?;
                registry.register(spec, model, bindings)?;
            }
        }
    }
    Ok(Some(registry))
}
