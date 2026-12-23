//! Builds a space's trusted connector registry from operator configuration.
//! A binding names an existing send grant. Startup never issues a grant.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    net::IpAddr,
    path::{Path, PathBuf},
    time::Duration,
};

use crate::{
    HostResult,
    auth::{decode_hex, parse_did},
    connectors::{
        Connector, Delivery, Registry, Reply, SinkBinding,
        http::{HttpConfig, HttpConnector, HttpRequest},
        model::ModelConnector,
    },
};
use axum::http::{HeaderMap, HeaderValue, Method, Uri, header::AUTHORIZATION};
use commonfabric_core_exec::outbox::SinkSpec;
use commonfabric_core_ir::plan::{EffectId, PlanHash, SiteId};
use commonfabric_core_kernel::{Confidentiality, IntegrityAtom};
use commonfabric_core_store::events::PrincipalId;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Sink {
    sink_id: String,
    url: String,
    space: String,
    credential_file: PathBuf,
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

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum Protocol {
    Http {
        methods: Vec<String>,
        response_headers: Option<Vec<String>>,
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
    decode_hex(value).ok_or_else(|| "Expected a lowercase hex digest".into())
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

/// A credential authorizes one origin independently of the sink declaration.
/// The stock transport speaks HTTP to a local service or TLS proxy.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Credential {
    origin: String,
    bearer: String,
}

fn authorization(path: &Path, public: &Path, url: &Uri) -> HostResult<HeaderMap> {
    let path = path.canonicalize()?;
    if path.starts_with(public) || !path.is_file() {
        return Err("Connector credentials must be private files".into());
    }
    let credential: Credential =
        serde_json::from_slice(&fs::read(path)?).map_err(|_| "Invalid connector credential")?;
    let authority = url.authority().ok_or("Missing connector origin")?;
    if url.scheme_str() != Some("http")
        || !authority
            .host()
            .trim_matches(['[', ']'])
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
        || credential.origin != format!("http://{authority}")
        || credential.bearer.is_empty()
        || !credential.bearer.bytes().all(|b| b.is_ascii_graphic())
    {
        return Err("Unauthorized connector origin or invalid bearer token".into());
    }
    let mut value = HeaderValue::from_str(&format!("Bearer {}", credential.bearer))?;
    value.set_sensitive(true);
    let mut headers = HeaderMap::new();
    headers.insert(AUTHORIZATION, value);
    Ok(headers)
}

pub(super) fn registries(
    sinks: Vec<Sink>,
    base: &Path,
    public: &Path,
) -> HostResult<BTreeMap<[u8; 32], Registry>> {
    let mut spaces = BTreeMap::new();
    for sink in sinks {
        let space = parse_did(&sink.space)
            .ok_or("Invalid connector space DID")?
            .digest();
        let registry = spaces.entry(space).or_insert_with(Registry::default);
        let sink_id = digest(&sink.sink_id)?;
        if sink.bindings.is_empty() || (!sink.idempotent && sink.max_retries > 0) {
            return Err("Invalid sink bindings or retry policy".into());
        }
        let url = sink.url.parse()?;
        let headers = authorization(&base.join(sink.credential_file), public, &url)?;
        let config = HttpConfig {
            sink_id,
            url,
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
            Protocol::Http {
                methods,
                response_headers,
            } => {
                let methods = methods
                    .iter()
                    .map(|s| s.parse())
                    .collect::<Result<_, _>>()?;
                let mut http =
                    HttpConnector::new(config, methods).map_err(|_| "Invalid HTTP connector")?;
                if let Some(names) = response_headers {
                    http = http.with_response_headers(names).map_err(
                        |_| "A connector cannot return a cookie or an authentication header",
                    )?;
                }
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
                        response_headers: Default::default(),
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
    Ok(spaces)
}
