//! Reads the services that the operator configured. Each has a name, and every
//! pattern in every space reaches it by that name.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    net::IpAddr,
    path::{Path, PathBuf},
    time::Duration,
};

use crate::{
    HostResult,
    connectors::{
        AGENTS, Connector, Delivery, Registry, Reply, answered_by,
        embed::Embed,
        http::{HttpConfig, HttpConnector, HttpRequest},
        model::ModelConnector,
        note_refusal, service_id,
    },
};
use axum::http::{
    HeaderMap, HeaderName, HeaderValue, Method, Uri,
    header::{AUTHORIZATION, CONTENT_TYPE},
};
use commonfabric_core_exec::outbox::{Recipient, SinkSpec};
use serde::Deserialize;

/// One entry of `services`. Its key is the name that a pattern states.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Service {
    kind: Kind,
    address: String,

    /// The file with the origin of the address and the token for it.
    credential_file: Option<PathBuf>,

    /// What each request has beside its own headers, for example to tell a
    /// gateway who calls. A secret does not belong here.
    #[serde(default)]
    headers: BTreeMap<String, String>,
    recipient: Option<Audience>,
    methods: Option<Vec<String>>,
    response_headers: Option<Vec<String>>,
    models: Option<Vec<String>>,
    model: Option<String>,
    dimension: Option<usize>,

    /// A header that repeats the name of the model, for a gateway that routes
    /// by it.
    model_header: Option<String>,
    idempotency_header: Option<String>,

    /// Whether a request costs money, so that it counts against the daily numbers
    /// of its space. Models and embeddings always count. The others default to false.
    paid: Option<bool>,

    /// Whether the service performs a request only once that arrives twice with
    /// the same key.
    idempotent: Option<bool>,
    #[serde(default)]
    limits: Limits,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Kind {
    /// Requests to the paths of one origin.
    Http,
    /// Each request is the body of a POST to one address.
    Post,
    /// Chat completions.
    Model,
    /// Vectors of one model and length.
    Embed,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Post => "post",
            Self::Model => "model",
            Self::Embed => "embed",
        }
    }
}

/// Who learns what the service receives.
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Audience {
    Deployment,
    Everyone,
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Limits {
    /// The time for one attempt.
    attempt_ms: u64,

    /// The time for a request, including the time that it waits in the server.
    request_ms: u64,
    max_response_bytes: usize,
    max_retries: u32,

    /// For each person, in a second.
    max_requests: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            attempt_ms: 60_000,
            request_ms: 60 * 60 * 1000,
            max_response_bytes: 256 * 1024,
            max_retries: 0,
            max_requests: 64,
        }
    }
}

/// Sends the body of a `fetch` to one address. Only the entry states the path.
/// The HTTP connector checks the request and adds the credential and the
/// idempotency key.
struct Post {
    http: HttpConnector,
    name: String,
    path: String,
}

impl Post {
    /// The error is a reason for the log.
    fn request(&self, bytes: &[u8]) -> Result<Vec<u8>, &'static str> {
        let request = HttpRequest::decode(bytes);
        let (mut head, body) = request.ok_or("it takes web requests, and this is another one")?;
        if head.method != "POST" || head.path != "/" {
            return Err("it takes only the method POST and the path \"/\"");
        }
        head.path.clone_from(&self.path);
        Ok(head.encode(body))
    }
}

impl Connector for Post {
    fn sink_id(&self) -> [u8; 32] {
        self.http.sink_id()
    }
    fn accepts(&self, bytes: &[u8]) -> bool {
        self.request(bytes)
            .inspect_err(|reason| note_refusal(&self.name, reason))
            .is_ok_and(|bytes| self.http.accepts(&bytes))
    }
    fn send(&mut self, delivery: Delivery<'_>) -> Reply {
        let bytes = self.request(delivery.bytes).unwrap_or_default();
        self.http.send(Delivery {
            bytes: &bytes,
            ..delivery
        })
    }
    fn decodes(&self, bytes: &[u8]) -> bool {
        self.http.decodes(bytes)
    }
    fn complete_end_frame(&self) -> bool {
        self.http.complete_end_frame()
    }
}

/// A credential authorizes one origin, whatever the entry says.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Credential {
    origin: String,
    bearer: String,
}

/// Requests leave this machine only over TLS.
fn is_private(url: &Uri) -> bool {
    let loopback = || {
        let host = url.host()?.trim_matches(['[', ']']);
        Some(host.parse::<IpAddr>().ok()?.is_loopback())
    };
    url.scheme_str() == Some("https")
        || (url.scheme_str() == Some("http") && loopback().unwrap_or(false))
}

fn authorization(path: &Path, public: &Path, url: &Uri) -> HostResult<HeaderMap> {
    let path = path
        .canonicalize()
        .map_err(|error| format!("The credential file {}: {error}", path.display()))?;
    if path.starts_with(public) || !path.is_file() {
        return Err("A credential must be in a file that the server does not publish".into());
    }
    let credential: Credential =
        serde_json::from_slice(&fs::read(path)?).map_err(|_| "The credential file is invalid")?;
    let origin = url
        .scheme_str()
        .zip(url.authority())
        .map(|(scheme, authority)| format!("{scheme}://{authority}"));
    if origin != Some(credential.origin) {
        return Err("The credential is for another origin than the address".into());
    }
    if credential.bearer.is_empty()
        || !credential
            .bearer
            .bytes()
            .all(|b| b.is_ascii_graphic() && !matches!(b, b'"' | b'\\'))
    {
        return Err("The bearer token of the credential is invalid".into());
    }
    let mut value = HeaderValue::from_str(&format!("Bearer {}", credential.bearer))?;
    value.set_sensitive(true);
    Ok([(AUTHORIZATION, value)].into_iter().collect())
}

/// Adds the `given` headers to those of the credential.
fn add_headers(headers: &mut HeaderMap, given: BTreeMap<String, String>) -> HostResult<()> {
    for (name, value) in given {
        let header = name.parse::<HeaderName>().ok();
        let value = value.parse::<HeaderValue>().ok();
        let (Some(header), Some(value)) = (header, value) else {
            return Err(format!("The header {name:?} in \"headers\" is invalid").into());
        };
        let secret = [
            "authentic",
            "authoriz",
            "cookie",
            "key",
            "password",
            "secret",
            "token",
        ];
        let mut words = header.as_str().split(['-', '_']);
        if secret.iter().any(|part| header.as_str().contains(part))
            || words.any(|word| word == "auth")
        {
            return Err(format!(
                "The header {name:?} is for a secret, which belongs in \"credential_file\""
            )
            .into());
        }
        if header == CONTENT_TYPE || headers.insert(header, value).is_some() {
            return Err(format!("The header {name:?} in \"headers\" is set twice").into());
        }
    }
    Ok(())
}

impl Service {
    /// Refuses a field that has no meaning for this kind.
    fn check_fields(&self) -> HostResult<()> {
        let http = self.kind == Kind::Http;
        let model = self.kind == Kind::Model;
        let embed = self.kind == Kind::Embed;
        for (field, given, allowed) in [
            ("methods", self.methods.is_some(), http),
            ("response_headers", self.response_headers.is_some(), http),
            ("model", self.model.is_some(), embed),
            ("dimension", self.dimension.is_some(), embed),
            ("models", self.models.is_some(), model),
            ("model_header", self.model_header.is_some(), model),
            ("idempotent", self.idempotent.is_some(), !model && !embed),
        ] {
            if given && !allowed {
                let kind = self.kind.name();
                return Err(format!("The kind {kind:?} has no field {field:?}").into());
            }
        }
        Ok(())
    }

    fn recipient(&self) -> HostResult<Recipient> {
        match (self.recipient, self.kind) {
            (Some(Audience::Everyone), _) => Ok(Recipient::Everyone),
            (Some(Audience::Deployment), _) | (None, Kind::Model | Kind::Embed) => {
                Ok(Recipient::Service)
            }
            (None, _) => Err(
                "The field \"recipient\" is missing. Write \"deployment\" if only \
                 the service learns what it receives, and \"everyone\" if others can see it or \
                 read it back later"
                    .into(),
            ),
        }
    }

    fn register(
        self,
        name: &str,
        base: &Path,
        public: &Path,
        registry: &mut Registry,
    ) -> HostResult<()> {
        self.check_fields()?;
        let recipient = self.recipient()?;
        let address: Uri = self
            .address
            .parse()
            .map_err(|_| "The address is not a URL")?;
        if !is_private(&address) {
            return Err(
                "The address must use https, or http with an address of this machine \
                 such as 127.0.0.1"
                    .into(),
            );
        }
        let mut headers = match &self.credential_file {
            Some(file) => authorization(&base.join(file), public, &address)?,
            None => HeaderMap::new(),
        };
        add_headers(&mut headers, self.headers)?;
        let methods = self.methods.unwrap_or_else(|| vec!["GET".into()]);
        let methods = methods
            .iter()
            .map(|method| method.parse())
            .collect::<Result<Vec<Method>, _>>()
            .map_err(|_| "A name in \"methods\" is not an HTTP method")?;
        let response_headers = self.response_headers;
        let lower = response_headers.as_ref().map(|names| {
            let lower = names.iter().map(|name| name.to_ascii_lowercase());
            lower.collect::<BTreeSet<_>>()
        });
        // A page can only read, and reading twice is the same as reading once.
        let (repeatable, idempotent) = match self.kind {
            Kind::Model | Kind::Embed => (true, true),
            Kind::Post => (false, false),
            Kind::Http => (
                methods.contains(&Method::GET),
                methods.iter().all(Method::is_safe),
            ),
        };
        let idempotent = idempotent || self.idempotent == Some(true);
        let limits = self.limits;
        if !idempotent && limits.max_retries > 0 {
            return Err(
                "Only a service that is \"idempotent\" can have a limit \"max_retries\"".into(),
            );
        }
        if limits.max_requests == 0 {
            return Err("The limit \"max_requests\" must not be 0".into());
        }
        // An unsent request of another model must never reach this one.
        let sink_id = if self.kind == Kind::Embed {
            let model = self.model.as_ref().ok_or("Missing embedding model")?;
            let dimension = self.dimension.ok_or("Missing embedding dimension")?;
            service_id(name, &format!("embed/{dimension}/{model}"), None)
        } else {
            service_id(name, self.kind.name(), lower.as_ref())
        };
        let spec = SinkSpec {
            sink_id,
            integrity: vec![answered_by(name)],
            repeatable,
            idempotent,
            max_retries: limits.max_retries,
            max_requests: limits.max_requests,
            max_response_bytes: limits.max_response_bytes,
            recipient,
        };
        let path = address
            .path_and_query()
            .map_or("/", |target| target.as_str())
            .to_owned();
        let url = match self.kind {
            Kind::Post => {
                let mut origin = address.into_parts();
                origin.path_and_query = Some("/".parse()?);
                Uri::from_parts(origin)?
            }
            _ => address,
        };
        let config = HttpConfig {
            name: name.into(),
            sink_id,
            url,
            headers,
            idempotency_header: self
                .idempotency_header
                .as_deref()
                .unwrap_or("idempotency-key")
                .parse()
                .map_err(|_| "The field \"idempotency_header\" is not the name of a header")?,
            timeout: Duration::from_millis(limits.attempt_ms),
            max_response_bytes: limits.max_response_bytes,
        };
        if matches!(self.kind, Kind::Model | Kind::Embed) || self.paid == Some(true) {
            registry.set_paid(sink_id);
        }
        let lifetime = Duration::from_millis(limits.request_ms);
        match self.kind {
            Kind::Http => {
                let mut http = HttpConnector::new(config, methods).map_err(|_| {
                    "The address must be an origin such as \"https://example.org/\", and the \
                     limits must not be 0"
                })?;
                if let Some(names) = response_headers {
                    http = http.with_response_headers(names)?;
                }
                registry.register(name, lifetime, spec, http)
            }
            Kind::Post => {
                let http = HttpConnector::new(config, vec![Method::POST])
                    .map_err(|_| "The address or a limit is invalid")?;
                let post = Post {
                    http,
                    name: name.into(),
                    path,
                };
                let request = HttpRequest {
                    headers: Default::default(),
                    method: "POST".into(),
                    path: "/".into(),
                    response_headers: Default::default(),
                };
                if !post.accepts(&request.encode(&[])) {
                    return Err("The path of the address is invalid".into());
                }
                registry.register(name, lifetime, spec, post)
            }
            Kind::Embed => {
                let embed = Embed::new(config, self.model.unwrap(), self.dimension.unwrap())
                    .map_err(|_| "Invalid embedding model, dimension, address or limit")?;
                let binding = embed.binding();
                registry.register(name, lifetime, spec, embed)?;
                registry.embeddings.insert(sink_id, binding);
                Ok(())
            }
            Kind::Model => {
                let header = self.model_header.as_deref().map(str::parse).transpose();
                let header =
                    header.map_err(|_| "The field \"model_header\" is not the name of a header")?;
                let model = ModelConnector::new(config, self.models.unwrap_or_default(), header)
                    .map_err(|_| {
                        "\"models\" needs at least one name, or a name, the address or a limit \
                             is invalid"
                    })?;
                registry.register(name, lifetime, spec, model)
            }
        }
    }
}

/// Makes the registry of the deployment. An error names the entry.
pub(super) fn registry(
    services: BTreeMap<String, Service>,
    base: &Path,
    public: &Path,
) -> HostResult<Registry> {
    let mut registry = Registry::default();
    for (name, service) in services {
        if name == AGENTS {
            return Err(format!(
                "The name {AGENTS:?} is reserved for the requests of `agent`, which take no entry"
            )
            .into());
        }
        service
            .register(&name, base, public, &mut registry)
            .map_err(|error| format!("The service {name:?} in \"services\": {error}"))?;
    }
    Ok(registry)
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_ir::plan::Text;
    use serde_json::{Value, json};

    fn load(services: Value) -> HostResult<Registry> {
        let dir = tempfile::tempdir()?;
        let base = dir.path().canonicalize()?;
        let credential = json!({ "origin": "https://models.example", "bearer": "TOKEN" });
        fs::write(base.join("model.json"), credential.to_string())?;
        let services = serde_json::from_value(services)?;
        registry(services, &base, &base.join("public"))
    }

    fn refused(entry: Value, reason: &str) {
        let error = load(json!({ "one": entry })).err().expect("a refusal");
        let error = error.to_string();
        assert!(error.contains(reason), "{error}");
    }

    #[test]
    fn a_model_always_counts_against_the_daily_limit() {
        let registry = load(json!({
            "model": { "kind": "model", "address": "https://models.example/v1/chat/completions",
                "credential_file": "model.json", "models": ["small"], "paid": false },
        }))
        .unwrap();
        let model = registry.service(&Text::from("model")).unwrap();
        assert_eq!(registry.daily(&model.spec.sink_id, false), Some(5_000));
    }

    #[test]
    fn an_entry_needs_only_its_kind_its_address_and_who_receives() {
        let registry = load(json!({
            "model": { "kind": "model", "address": "https://models.example/v1/chat/completions",
                "credential_file": "model.json", "models": ["small", "large"] },
            "http": { "kind": "http", "address": "http://127.0.0.1:9", "recipient": "everyone" },
            "mixed": { "kind": "http", "address": "http://[::1]:9/", "recipient": "deployment",
                "methods": ["GET", "POST"] },
            "hook": { "kind": "post", "address": "https://hooks.example/new",
                "recipient": "deployment", "idempotent": true, "limits": { "max_retries": 2 } },
        }))
        .unwrap();
        let service = |name: &str| registry.service(&Text::from(name)).unwrap();
        let kinds = ["model", "http", "mixed", "hook"].map(|name| {
            let spec = service(name).spec;
            (spec.repeatable, spec.idempotent, spec.recipient)
        });
        assert_eq!(
            kinds,
            [
                (true, true, Recipient::Service),
                (true, true, Recipient::Everyone),
                (true, false, Recipient::Service),
                (false, true, Recipient::Service),
            ]
        );
        assert_eq!(service("model").lifetime, Duration::from_secs(3600));
        assert_eq!(service("hook").spec.max_retries, 2);
        assert_eq!(service("http").spec.max_response_bytes, 256 * 1024);
        assert_eq!(service("http").spec.integrity, [answered_by("http")]);
        assert!(registry.service(&Text::from("other")).is_none());
    }

    /// Waiting requests go to a new address, and answered ones stay answered.
    #[test]
    fn the_name_and_the_kind_identify_a_service() {
        let id = |name: &str, entry: Value| {
            let registry = load(json!({ name: entry })).unwrap();
            registry.service(&Text::from(name)).unwrap().spec.sink_id
        };
        let http = |port: u16| {
            let address = format!("http://127.0.0.1:{port}/");
            json!({ "kind": "http", "address": address, "recipient": "deployment" })
        };
        let embed = |model: &str, dimension: usize| json!({ "kind": "embed", "address": "http://127.0.0.1:1/v1/embeddings", "model": model, "dimension": dimension });
        let encoder = id("one", embed("small", 3));
        assert_ne!(encoder, id("one", embed("large", 3)));
        assert_ne!(encoder, id("one", embed("small", 4)));
        let first = id("one", http(1));
        assert_eq!(first, id("one", http(2)));
        assert_ne!(first, id("two", http(1)));
        let mut post = http(1);
        post["kind"] = json!("post");
        assert_ne!(first, id("one", post));
        let mut headers = http(1);
        for names in [json!([]), json!(["ETag"])] {
            headers["response_headers"] = names;
            assert_ne!(first, id("one", headers.clone()));
        }
    }

    /// A pattern writes `fetch({ sink: "hook", method: "POST", url: "/", body })`.
    #[test]
    fn a_post_service_takes_only_the_body_and_the_headers_of_a_request() {
        let config = HttpConfig {
            name: "hook".into(),
            sink_id: [1; 32],
            url: Uri::from_static("https://hooks.example/"),
            headers: Default::default(),
            idempotency_header: HeaderName::from_static("idempotency-key"),
            timeout: Duration::from_secs(1),
            max_response_bytes: 1,
        };
        let post = Post {
            http: HttpConnector::new(config, vec![Method::POST]).unwrap(),
            name: "hook".into(),
            path: "/new?room=1".into(),
        };
        let request = |method: &str, path: &str| HttpRequest {
            headers: [("content-type".into(), "text/plain".into())].into(),
            method: method.into(),
            path: path.into(),
            response_headers: Default::default(),
        };
        let sent = post.request(&request("POST", "/").encode(b"Hello"));
        assert_eq!(
            sent.unwrap(),
            request("POST", "/new?room=1").encode(b"Hello")
        );
        assert!(post.accepts(&request("POST", "/").encode(b"Hello")));
        for other in [
            request("GET", "/").encode(&[]),
            request("POST", "/other").encode(&[]),
            b"Hello".to_vec(),
        ] {
            assert!(!post.accepts(&other));
        }
    }

    #[test]
    fn a_wrong_entry_names_itself_and_the_reason() {
        let http = |field: &str, value: Value| {
            let mut entry = json!({
                "kind": "http", "address": "https://example.org/", "recipient": "deployment",
            });
            entry[field] = value;
            entry
        };
        refused(http("recipient", Value::Null), "\"recipient\" is missing");
        refused(http("recipient", Value::Null), "The service \"one\"");
        refused(
            http("address", json!("http://example.org/")),
            "must use https",
        );
        refused(
            http("address", json!("http://localhost/")),
            "must use https",
        );
        refused(
            http("address", json!("https://example.org/path")),
            "must be an origin",
        );
        refused(http("models", json!(["a"])), "has no field \"models\"");
        refused(
            http("credential_file", json!("model.json")),
            "another origin",
        );
        refused(http("credential_file", json!("none.json")), "none.json");
        for (headers, reason) in [
            (
                json!({ "X-Api-Key": "one" }),
                "belongs in \"credential_file\"",
            ),
            (
                json!({ "X-Password": "one" }),
                "belongs in \"credential_file\"",
            ),
            (
                json!({ "X-Authentication": "one" }),
                "belongs in \"credential_file\"",
            ),
            (json!({ "X-Auth": "one" }), "belongs in \"credential_file\""),
            (json!({ "content-type": "text/plain" }), "is set twice"),
            (json!({ "X-Caller": "a", "x-caller": "b" }), "is set twice"),
            (json!({ "x caller": "a" }), "is invalid"),
            (json!({ "x-caller": "a\nb" }), "is invalid"),
        ] {
            refused(http("headers", headers), reason);
        }
        refused(http("methods", json!(["TRACE"])), "must be an origin");
        refused(http("limits", json!({ "attempt_ms": 0 })), "must not be 0");
        let none = json!({ "max_requests": 0 });
        refused(http("limits", none), "\"max_requests\" must not be 0");
        refused(
            http("limits", json!({ "request_ms": 0 })),
            "no valid time limit",
        );
        refused(
            http("limits", json!({ "max_response_bytes": 0 })),
            "must not be 0",
        );
        refused(
            json!({ "kind": "post", "address": "https://example.org/", "recipient": "deployment",
                "limits": { "max_retries": 1 } }),
            "\"idempotent\"",
        );
        refused(
            json!({ "kind": "model", "address": "https://example.org/" }),
            "\"models\" needs at least one name",
        );
        refused(
            json!({ "kind": "model", "address": "https://example.org/",
                "models": ["a", "b\nc"], "model_header": "x-model" }),
            "\"models\" needs at least one name",
        );
        // The binary components alone fit in eight bytes, the HTTP reply cannot.
        refused(
            json!({ "kind": "embed", "address": "https://example.org/",
                "model": "tiny", "dimension": 2, "limits": { "max_response_bytes": 8 } }),
            "Invalid embedding",
        );
        for (model, dimension, error) in [
            (None, Some(3), "Missing embedding model"),
            (Some("tiny"), None, "Missing embedding dimension"),
            (Some(" "), Some(3), "Invalid embedding"),
            (Some("tiny"), Some(0), "Invalid embedding"),
        ] {
            refused(
                json!({"kind": "embed", "address": "https://example.org/", "model": model, "dimension": dimension}),
                error,
            );
        }
        let error = load(json!({ AGENTS: http("limits", json!({})) }))
            .err()
            .unwrap();
        assert!(error.to_string().contains("which take no entry"));
    }
}
