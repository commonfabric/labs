//! One model at one gateway: the implementation of the loop's `Gateway`
//! for both adapters (AGENT-20, AGENT-21).
//!
//! A `send` makes one attempt. Whether the
//! request is sent again is the loop's decision, from the failure this
//! returns (AGENT-17).

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use harness_loop::{
    BoxFuture, ContextItem, Gateway, GatewayFailure, ModelRequest, ModelResponse, ModelSupport,
    NativeTool, Parts, Purpose,
};
use harness_records::{Attribution, CredentialBinding, WireFormat};
use serde_json::Value;

use crate::{
    chat,
    config::{Adapter, Entry, Format, ModelEntry},
    credentials::{Bound, Contents, CredentialError, CredentialFile, Locked, Stored, StoredSignIn},
    failure::{self, Stated},
    http::{self, Client, Header, HttpError},
    recording::{Exchange, SHOWN_RESPONSE_HEADERS, Tap},
    render,
    repeat::{Guard, Held as HeldParts},
    responses::{self, Dialect, FailedRead, Read, Sent, ServiceReport},
    secret::{Redactor, Secret},
    sign_in::{ORIGINATOR, SignIn, SignInError},
    sse::Events,
    usage::{self, Pricing},
};

/// What the harness reads of the process it runs in. The binary supplies
/// the process's own; a test supplies made-up values.
pub trait Environment: Send + Sync {
    /// The value of a variable of the environment.
    fn variable(&self, name: &str) -> Option<String>;

    /// The time now, in milliseconds since the epoch.
    fn now_ms(&self) -> u64;
}

/// The environment and the clock of the process.
#[derive(Clone, Copy, Debug, Default)]
pub struct ProcessEnvironment;

impl Environment for ProcessEnvironment {
    fn variable(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }

    fn now_ms(&self) -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as u64)
    }
}

/// The path of the request that asks a service to compact a context.
const COMPACTION_PATH: &str = "/v1/responses/compact";

/// How much of a refusal's body is read to say why the request failed.
const REFUSAL_BOUND: usize = 64 * 1024;

/// How long before a token expires it is renewed, in milliseconds.
const RENEWAL_MARGIN_MS: u64 = 60_000;

/// How long a renewed token is taken to last where the sign-in service
/// states no time, in milliseconds.
const UNSTATED_LIFETIME_MS: u64 = 3_600_000;

/// The access tokens that came from a renewal and that their gateway has
/// not accepted yet, by the name of the gateway's entry and the owner of
/// the sign-in. The gateways of one configuration share it, so it holds
/// across the attempts of a run whichever gateway object makes them.
///
/// A token a gateway refuses is renewed once. A token that came from a
/// renewal and is refused in its turn is not renewed again, so a gateway
/// that refuses every token ends the run and spends no more refresh tokens
/// (AGENT-17).
#[derive(Clone, Default)]
pub(crate) struct Unproven(Arc<Mutex<BTreeMap<(String, String), Secret>>>);

impl Unproven {
    fn tokens(&self) -> std::sync::MutexGuard<'_, BTreeMap<(String, String), Secret>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The sign-in a gateway sends requests with, and what renewing it needs.
#[derive(Clone)]
pub(crate) struct Held {
    pub(crate) file: CredentialFile,
    pub(crate) owner: String,
    /// The name of the gateway's entry, which the file keeps the sign-in
    /// under.
    pub(crate) gateway: String,
    /// The origin of the gateway, which the stored sign-in is bound to.
    pub(crate) origin: String,
    /// The account the sign-in belonged to when the gateway was selected.
    /// A session does not move to another account (AGENT-22, AH-INV-5).
    pub(crate) account: Secret,
    pub(crate) service: SignIn,
    pub(crate) environment: Arc<dyn Environment>,
    pub(crate) unproven: Unproven,
}

fn unusable(file: &CredentialFile, error: &CredentialError) -> GatewayFailure {
    failure::fails(
        "The credential file could not be used.",
        Some(format!("The file {} {error}.", file.path().display())),
    )
}

impl Held {
    /// The stored sign-in, where it is still the one the gateway was
    /// selected with and may be sent to this gateway.
    fn stored<'a>(&self, contents: &'a Contents) -> Result<&'a StoredSignIn, GatewayFailure> {
        let refused = |message: &str| failure::fails(message, None);
        let Some(bound) = contents.get(&self.owner, &self.gateway) else {
            return Err(refused(
                "The credential file no longer holds the sign-in of the session's owner.",
            ));
        };
        let Stored::SignIn(stored) = &bound.stored else {
            return Err(refused(
                "The credential of the session's owner is no longer a sign-in.",
            ));
        };
        if bound.origin != self.origin || stored.issuer != self.service.issuer() {
            return Err(refused(
                "The stored sign-in is for another address than the gateway's.",
            ));
        }
        if stored.account != self.account {
            return Err(refused(
                "The stored sign-in belongs to another account than the one the session was \
                 opened with.",
            ));
        }
        if stored.sign_in_again {
            return Err(refused(
                "The sign-in is no longer accepted. A person has to sign in again.",
            ));
        }
        Ok(stored)
    }

    fn store(&self, locked: &mut Locked<'_>, stored: StoredSignIn) -> Result<(), GatewayFailure> {
        locked.contents.set(
            &self.owner,
            &self.gateway,
            Bound {
                origin: self.origin.clone(),
                stored: Stored::SignIn(stored),
            },
        );
        locked.write().map_err(|error| unusable(&self.file, &error))
    }

    /// Renews the tokens of the sign-in under the file's lock, unless
    /// another process renewed them since `seen` was read.
    async fn renew_now(self, seen: Secret, wait: u64) -> Result<StoredSignIn, GatewayFailure> {
        let mut locked = self
            .file
            .lock()
            .await
            .map_err(|error| unusable(&self.file, &error))?;
        let stored = self.stored(&locked.contents)?.clone();
        if stored.access_token != seen {
            // Another attempt or another process renewed the sign-in
            // meanwhile, and its token is as new as one made here.
            self.renewed(&stored.access_token);
            return Ok(stored);
        }
        let tokens = match self.service.refresh(&stored.refresh_token).await {
            Ok(tokens) => tokens,
            Err(error) if error.sign_in_again() => {
                let mut ended = stored;
                ended.sign_in_again = true;
                self.store(&mut locked, ended)?;
                return Err(failure::fails(
                    "The sign-in is no longer accepted. A person has to sign in again.",
                    Some(error.to_string()),
                ));
            }
            Err(error) => {
                let again = match &error {
                    SignInError::Unreachable => true,
                    SignInError::Refused { status, .. } => failure::status_is_retried(*status),
                    _ => false,
                };
                let detail = Some(error.to_string());
                let message = "The sign-in could not be renewed.";
                return Err(if again {
                    failure::retried(message, detail, wait)
                } else {
                    failure::fails(message, detail)
                });
            }
        };
        // Tokens of another account are not stored and not sent: a renewal
        // does not move a session to another account (AGENT-22).
        if tokens
            .account
            .as_ref()
            .is_some_and(|account| *account != stored.account)
        {
            return Err(failure::fails(
                "The sign-in service renewed the sign-in for another account, and the tokens \
                 were not kept.",
                None,
            ));
        }
        let renewed = StoredSignIn {
            access_token: tokens.access_token,
            refresh_token: tokens.refresh_token.unwrap_or(stored.refresh_token),
            expires_at_ms: self
                .environment
                .now_ms()
                .saturating_add(tokens.expires_in_ms.unwrap_or(UNSTATED_LIFETIME_MS)),
            ..stored
        };
        self.store(&mut locked, renewed.clone())?;
        self.renewed(&renewed.access_token);
        Ok(renewed)
    }

    fn key(&self) -> (String, String) {
        (self.gateway.clone(), self.owner.clone())
    }

    /// Notes that `token` came from a renewal.
    fn renewed(&self, token: &Secret) {
        self.unproven.tokens().insert(self.key(), token.clone());
    }

    /// Notes that the gateway took a request with `token`: it responded
    /// with something other than a refusal of the credential.
    fn accepted(&self, token: &Secret) {
        let mut tokens = self.unproven.tokens();
        if tokens.get(&self.key()) == Some(token) {
            tokens.remove(&self.key());
        }
    }

    /// The failure of an attempt whose token the gateway refused with a
    /// status of 401. The sign-in is renewed, and the request may be sent
    /// once more, as one of the run's attempts. A token that itself came
    /// from a renewal is not renewed again, and its refusal fails the run
    /// (AGENT-17). The renewal is of the same account or it is refused
    /// (AGENT-22).
    async fn refused(&self, sent: &Secret, refusal: GatewayFailure, wait: u64) -> GatewayFailure {
        let detail = refusal.detail.clone().unwrap_or_default();
        if self.unproven.tokens().get(&self.key()) == Some(sent) {
            return GatewayFailure {
                detail: Some(
                    format!(
                        "{detail} The token came from a renewal of the sign-in, so the sign-in \
                         was not renewed again."
                    )
                    .into(),
                ),
                ..refusal
            };
        }
        match self.renew(sent, wait).await {
            Ok(_) => GatewayFailure {
                message: "The model gateway refused the token of the sign-in, and the sign-in \
                          was renewed."
                    .into(),
                // The renewed token is there, so nothing is waited for.
                retry_after_ms: Some(0),
                ..refusal
            },
            Err(renewal) => GatewayFailure {
                detail: Some(
                    format!(
                        "{detail} After the refusal: {}",
                        renewal.detail.as_deref().unwrap_or(&renewal.message)
                    )
                    .into(),
                ),
                class: refusal.class,
                usage: refusal.usage,
                ..renewal
            },
        }
    }

    /// Renews the tokens in a task of its own. A renewal spends the refresh
    /// token, so one that has started runs to its end and stores the new
    /// tokens even when the run that needed them is canceled meanwhile.
    async fn renew(&self, seen: &Secret, wait: u64) -> Result<StoredSignIn, GatewayFailure> {
        tokio::spawn(self.clone().renew_now(seen.clone(), wait))
            .await
            .unwrap_or_else(|_| {
                Err(failure::fails(
                    "The sign-in could not be renewed.",
                    Some("The renewal was stopped before it ended.".into()),
                ))
            })
    }

    /// The tokens to send a request with, renewed where they are about to
    /// expire.
    async fn tokens(&self, wait: u64) -> Result<StoredSignIn, GatewayFailure> {
        let contents = self
            .file
            .read()
            .map_err(|error| unusable(&self.file, &error))?;
        let stored = self.stored(&contents)?.clone();
        let renew_at = stored.expires_at_ms.saturating_sub(RENEWAL_MARGIN_MS);
        if self.environment.now_ms() < renew_at {
            return Ok(stored);
        }
        self.renew(&stored.access_token, wait).await
    }
}

/// The credential a gateway sends requests with.
pub(crate) enum Credential {
    None,
    Key(Secret),
    SignIn(Box<Held>),
}

/// One model at one gateway.
pub(crate) struct ModelGateway {
    pub(crate) entry: Arc<Entry>,
    pub(crate) model_name: String,
    pub(crate) model: ModelEntry,
    pub(crate) client: Client,
    pub(crate) credential: Credential,
    pub(crate) binding: CredentialBinding,
    pub(crate) tap: Option<Arc<dyn Tap>>,
}

/// How a response is read.
enum Reading {
    Responses(Dialect),
    Chat,
    /// As the compaction of a request that held these messages.
    Compaction(Vec<Sent>),
}

impl Reading {
    /// Codex can omit the media type of a successful event stream.
    fn streamed(&self, status: u16, content_type: Option<&str>) -> bool {
        match content_type {
            Some(kind) => http::is_event_stream(kind),
            None => (200..300).contains(&status) && matches!(self, Self::Responses(Dialect::Codex)),
        }
    }
}

/// The request of an attempt, as it is written to the gateway.
struct Outgoing<'a> {
    path: &'a str,
    headers: &'a [Header],
    body: Vec<u8>,
    /// How its response is read.
    reading: Reading,
}

/// The reader of a stream of either format.
enum Reader {
    Responses(responses::Stream),
    Chat(chat::Stream),
}

impl Reader {
    fn event(&mut self, data: &str, parts: &dyn Parts, wait: u64) -> Result<(), FailedRead> {
        match self {
            Self::Responses(stream) => stream.event(data, parts, wait),
            Self::Chat(stream) => stream.event(data, parts, wait),
        }
    }

    fn ended(&self) -> bool {
        match self {
            Self::Responses(stream) => stream.ended(),
            Self::Chat(stream) => stream.ended(),
        }
    }

    fn finish(self, model: &str, wait: u64) -> Result<Read, FailedRead> {
        match self {
            Self::Responses(stream) => stream.finish(model, wait),
            Self::Chat(stream) => stream.finish(model, wait),
        }
    }
}

/// An attempt that failed, with what the response reported before it did.
struct Failed {
    failure: GatewayFailure,
    reported: Box<ServiceReport>,
    status: Option<u16>,
}

impl From<FailedRead> for Failed {
    fn from(failed: FailedRead) -> Self {
        Self {
            failure: failed.failure,
            reported: failed.reported,
            status: None,
        }
    }
}

impl From<GatewayFailure> for Failed {
    fn from(failure: GatewayFailure) -> Self {
        Self {
            failure,
            reported: Box::default(),
            status: None,
        }
    }
}

fn stated(field: &Option<harness_records::AttributionField>) -> Option<&str> {
    field.as_ref().map(|field| field.value.as_str())
}

/// The fields of the attribution with the header each is sent in, in the
/// order they are sent.
fn attribution_fields(
    attribution: &Attribution,
) -> [(&'static str, &'static str, Option<&str>); 8] {
    let of = attribution;
    [
        ("principal", "x-cf-harness-principal", stated(&of.principal)),
        ("invoker", "x-cf-harness-invoker", stated(&of.invoker)),
        ("session", "x-cf-harness-session", stated(&of.session)),
        ("service", "x-cf-harness-service", stated(&of.service)),
        ("agent", "x-cf-harness-agent", stated(&of.agent)),
        ("command", "x-cf-harness-command", stated(&of.command)),
        ("ci", "x-cf-harness-ci", stated(&of.ci)),
        ("dispatch", "x-cf-harness-dispatch", stated(&of.dispatch)),
    ]
}

/// The headers that carry a session's attribution: one for each field the
/// session states, and a `user-agent` that repeats them for a gateway that
/// keeps only that header (AGENT-24). They are built from the request, so
/// two sessions of one process each send their own.
fn attribution_headers(attribution: &Attribution) -> Vec<Header> {
    let mut headers = Vec::new();
    let mut summary = Vec::new();
    for (name, header, value) in attribution_fields(attribution) {
        let Some(value) = value else {
            continue;
        };
        headers.push(Header::plain(header, value));
        // The session's identifier is cut in the summary, which a gateway
        // may show where the whole identifier does not belong.
        let shown = if name == "session" {
            &value[..value.len().min(8)]
        } else {
            value
        };
        summary.push(format!("{name}={shown}"));
    }
    let agent = if summary.is_empty() {
        ORIGINATOR.to_owned()
    } else {
        format!("{ORIGINATOR} ({})", summary.join("; "))
    };
    headers.push(Header::plain("user-agent", agent));
    headers
}

/// An identifier for one request, in the form of a version 4 UUID.
fn request_id() -> Option<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).ok()?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    Some(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}

/// The wait before the next attempt where the gateway states none: the
/// entry's delay, doubled for each attempt after the first.
fn backoff(delay: u64, number: u32) -> u64 {
    delay.saturating_mul(1u64 << (number.saturating_sub(1)).min(16))
}

fn transport(error: HttpError, wait: u64, bound: u64, idle: Duration) -> GatewayFailure {
    match error {
        HttpError::Request => failure::fails("The model request could not be written.", None),
        HttpError::Connect(detail) => failure::retried(
            "The model gateway could not be reached.",
            Some(detail),
            wait,
        ),
        HttpError::Idle => failure::retried(
            format!(
                "The model gateway sent nothing for {} milliseconds.",
                idle.as_millis()
            ),
            None,
            wait,
        ),
        HttpError::Broken(detail) => failure::cut_short(detail, wait),
        HttpError::TooLarge => failure::fails(
            format!("The model gateway's response is larger than the bound of {bound} bytes."),
            None,
        ),
    }
}

/// The failure of a request the gateway responded to with a status that is not
/// a success (AGENT-17).
fn refusal(status: u16, reply: &crate::http::Reply, body: &[u8], wait: u64) -> Failed {
    let payload: Option<Value> = serde_json::from_slice(body).ok();
    let mut detail = format!("The gateway returned the status {status}");
    let request = ["x-request-id", "request-id"]
        .into_iter()
        .find_map(|name| reply.header(name))
        .filter(|id| id.len() <= 128 && id.bytes().all(|byte| byte.is_ascii_graphic()));
    if let Some(request) = request {
        detail.push_str(&format!(" to the request `{request}`"));
    }
    detail.push('.');
    let stated = payload.as_ref().and_then(Stated::of);
    if let Some(stated) = &stated {
        detail.push_str(&format!(" The model service stated: {}", stated.describe()));
    }
    let detail = Some(detail);
    let failure = match status {
        401 | 403 => failure::credential_refused(detail),
        // The wait this refusal states can be most of a day.
        429 if stated.is_some_and(|stated| stated.code.as_deref() == Some("token_ceiling")) => {
            failure::fails("The model gateway's token ceiling is reached.", detail)
        }
        _ if failure::status_is_retried(status) => failure::retried(
            format!("The model gateway returned the status {status}."),
            detail,
            failure::retry_after(&reply.headers).unwrap_or(wait),
        ),
        300..=399 => failure::fails(
            "The model gateway returned a redirect, and the harness follows none.",
            detail,
        ),
        _ => failure::fails(
            format!("The model gateway refused the request with the status {status}."),
            detail,
        ),
    };
    Failed {
        failure,
        reported: Box::new(ServiceReport {
            model: payload.as_ref().and_then(responses::reported_model),
            usage: payload.and_then(|payload| payload.get("usage").cloned()),
        }),
        status: Some(status),
    }
}

impl ModelGateway {
    fn format(&self) -> WireFormat {
        self.entry.config.format
    }

    fn pricing(&self) -> Pricing<'_> {
        Pricing {
            table: self.entry.config.prices.as_ref(),
            cache_counters: self.entry.config.cache_counters,
        }
    }

    fn streams(&self) -> bool {
        self.format() == WireFormat::CodexResponses || self.entry.config.stream.unwrap_or(true)
    }

    /// The headers of a request, the secrets of the attempt, and those of
    /// them its response may not repeat: each but the account, which is an
    /// identifier and lets nobody in.
    async fn headers(
        &self,
        request: &ModelRequest<'_>,
        stream: bool,
        affinity: &str,
        wait: u64,
    ) -> Result<(Vec<Header>, Vec<Secret>, Guard), GatewayFailure> {
        let mut headers = vec![
            Header::plain("content-type", "application/json"),
            Header::plain(
                "accept",
                if stream {
                    "text/event-stream"
                } else {
                    "application/json"
                },
            ),
        ];
        let mut secrets = Vec::new();
        let mut guard = Guard::new([]);
        match &self.credential {
            Credential::None => {}
            Credential::Key(key) => {
                headers.push(Header::secret(
                    "authorization",
                    format!("Bearer {}", key.expose()),
                ));
                secrets.push(key.clone());
                guard = Guard::new([key.clone()]);
            }
            Credential::SignIn(held) => {
                let tokens = held.tokens(wait).await?;
                headers.push(Header::secret(
                    "authorization",
                    format!("Bearer {}", tokens.access_token.expose()),
                ));
                headers.push(Header::secret(
                    "chatgpt-account-id",
                    tokens.account.expose(),
                ));
                guard = Guard::new([tokens.access_token.clone(), tokens.refresh_token.clone()]);
                secrets.extend([tokens.access_token, tokens.account, tokens.refresh_token]);
            }
        }
        if self.entry.config.adapter == Adapter::Codex {
            headers.push(Header::plain("originator", ORIGINATOR));
            headers.push(Header::plain("openai-beta", "responses=experimental"));
            headers.push(Header::plain("session-id", affinity));
            if let Some(id) = request_id() {
                headers.push(Header::plain("x-client-request-id", id));
            }
        }
        // Only an entry that says so sends the session's attribution
        // (AGENT-24).
        if self.entry.config.attribution {
            headers.extend(attribution_headers(request.attribution));
        } else {
            headers.push(Header::plain("user-agent", ORIGINATOR));
        }
        Ok((headers, secrets, guard))
    }

    async fn read(
        &self,
        reply: &mut crate::http::Reply,
        reading: Reading,
        parts: &HeldParts<'_>,
        wait: u64,
        idle: Duration,
        seen: &mut Exchange,
    ) -> Result<Read, Failed> {
        let bounds = &self.entry.config.bounds;
        let bound = bounds.response_bytes;
        let transport = |error| transport(error, wait, bound, idle);
        let model = self.model_name.as_str();
        if !seen.streamed {
            let body = reply
                .collect(bound, || parts.arrived())
                .await
                .map_err(transport)?;
            if self.tap.is_some() {
                seen.response_body.clone_from(&body);
            }
            let response: Value = serde_json::from_slice(&body)
                .map_err(|_| failure::unreadable("the response's body is not JSON"))?;
            return Ok(match reading {
                Reading::Responses(dialect) => {
                    responses::read_whole(&response, dialect, model, wait)
                }
                Reading::Chat => chat::read_whole(&response, model, wait),
                Reading::Compaction(sent) => {
                    responses::read_compaction(&response, model, &sent, wait)
                }
            }?);
        }
        let mut reader = match reading {
            Reading::Responses(dialect) => Reader::Responses(responses::Stream::new(dialect)),
            Reading::Chat => Reader::Chat(chat::Stream::default()),
            Reading::Compaction(_) => {
                return Err(failure::unreadable("the compaction arrived as a stream").into());
            }
        };
        let mut events = Events::default();
        let mut size = 0u64;
        'body: while let Some(chunk) = reply.chunk().await.map_err(transport)? {
            if size == 0 && !chunk.is_empty() {
                parts.arrived();
            }
            size += chunk.len() as u64;
            if size > bound {
                return Err(transport(HttpError::TooLarge).into());
            }
            if self.tap.is_some() {
                seen.response_body.extend_from_slice(&chunk);
            }
            events.push(&chunk);
            while let Some(data) = events.next() {
                let event = reader.event(&data, parts, wait);
                // The followers are shown nothing more, and nothing more
                // is received.
                if parts.repeated() {
                    return Err(failure::credential_repeated().into());
                }
                event?;
                if reader.ended() {
                    reply.finish_stream().await;
                    break 'body;
                }
            }
        }
        if !reader.ended() && events.incomplete() {
            return Err(failure::cut_short("the stream ended inside an event", wait).into());
        }
        Ok(reader.finish(model, wait)?)
    }

    async fn exchange(
        &self,
        outgoing: Outgoing<'_>,
        parts: &dyn Parts,
        wait: u64,
        redactor: &Redactor,
        guard: &Guard,
    ) -> Result<Read, Failed> {
        let bounds = &self.entry.config.bounds;
        let Outgoing {
            path,
            headers,
            body,
            reading,
        } = outgoing;
        let mut seen = Exchange {
            path: path.to_owned(),
            request_headers: headers
                .iter()
                .filter(|header| !header.secret)
                .map(|header| (header.name.to_owned(), header.value.clone()))
                .collect(),
            request_body: if self.tap.is_some() {
                body.clone()
            } else {
                Vec::new()
            },
            status: None,
            response_headers: Vec::new(),
            response_body: Vec::new(),
            streamed: false,
            repeats_secret: false,
            secrets: Redactor::default(),
        };
        let request_streamed = !matches!(reading, Reading::Compaction(_)) && self.streams();
        let request_idle = Duration::from_millis(bounds.idle_ms_for(request_streamed));
        let result = async {
            let mut reply = self
                .client
                .send_with_idle(
                    &self.entry.target,
                    "POST",
                    path,
                    headers,
                    body,
                    request_idle,
                )
                .await
                .map_err(|error| transport(error, wait, bounds.response_bytes, request_idle))?;
            seen.status = Some(reply.status);
            seen.streamed = reading.streamed(reply.status, reply.header("content-type"));
            let body_idle = Duration::from_millis(bounds.idle_ms_for(seen.streamed));
            reply.set_idle(body_idle);
            seen.response_headers = SHOWN_RESPONSE_HEADERS
                .iter()
                .filter_map(|name| Some(((*name).to_owned(), reply.header(name)?.to_owned())))
                .collect();
            if !(200..300).contains(&reply.status) {
                let body = reply.excerpt(REFUSAL_BOUND).await;
                let failed = refusal(reply.status, &reply, &body, wait);
                seen.response_body = body;
                return Err(failed);
            }
            let parts = HeldParts::new(guard, parts);
            let status = Some(reply.status);
            let read = self
                .read(&mut reply, reading, &parts, wait, body_idle, &mut seen)
                .await
                .map_err(|failed| Failed { status, ..failed })?;
            if guard.repeated(&read) {
                return Err(Failed {
                    failure: failure::credential_repeated(),
                    // What the attempt used is counted. The name of the
                    // model is the response's text.
                    reported: Box::new(ServiceReport {
                        usage: read.usage,
                        model: None,
                    }),
                    status,
                });
            }
            parts.release();
            Ok(read)
        }
        .await;
        if let Some(tap) = &self.tap {
            seen.redact(redactor);
            tap.exchange(&seen);
        }
        result
    }

    async fn attempt(
        &self,
        request: ModelRequest<'_>,
        parts: &dyn Parts,
        wait: u64,
        redactor: &mut Redactor,
    ) -> Result<ModelResponse, GatewayFailure> {
        if request.model.gateway != self.entry.name || request.model.model != self.model_name {
            return Err(failure::fails(
                "The request names another model than the one its gateway was selected for.",
                None,
            ));
        }
        let format = self.format();
        let compaction = request.purpose == Purpose::Summary && self.model.compaction;
        let stream = !compaction && self.streams();
        let affinity = responses::affinity_override(request.model)
            .map_err(|problem| {
                failure::fails(
                    format!("The request cannot be sent because {problem}."),
                    None,
                )
            })?
            .map_or_else(
                || render::affinity_key(request.session),
                render::affinity_key_str,
            );
        // Leave room for the envelope so a large prompt need not be
        // copied again as the serializer writes the closing fields.
        let context_bytes: usize = request
            .context
            .iter()
            .map(|item| match item {
                ContextItem::Prompt { text, .. } | ContextItem::Summary { text } => text.len(),
                ContextItem::Model { text, .. } => text.as_ref().map_or(0, String::len),
                ContextItem::Outcome { outcome, .. } => {
                    outcome.view.as_ref().map_or(0, |v| v.text.len())
                }
            })
            .sum();
        let mut encoded = Vec::with_capacity(context_bytes + 4096);
        let (path, reading) = match (format, compaction) {
            (_, true) => {
                let (body, sent) = responses::compaction_body(&request)?;
                render::encode(&body, &mut encoded);
                (COMPACTION_PATH, Reading::Compaction(sent))
            }
            (WireFormat::Responses | WireFormat::CodexResponses, _) => {
                let dialect = if format == WireFormat::Responses {
                    Dialect::Gateway
                } else {
                    Dialect::Codex
                };
                responses::body(
                    &request,
                    dialect,
                    &self.model,
                    stream,
                    &affinity,
                    &mut encoded,
                )?;
                (format.path(), Reading::Responses(dialect))
            }
            (WireFormat::ChatCompletions, _) => {
                render::encode(&chat::body(&request, &self.model, stream)?, &mut encoded);
                (format.path(), Reading::Chat)
            }
        };
        let (headers, secrets, guard) = self.headers(&request, stream, &affinity, wait).await?;
        let sent = secrets.first().cloned();
        *redactor = Redactor::new(secrets);
        let pricing = self.pricing();
        let reported = |usage: Option<&Value>, observed: Option<&str>| {
            usage::read(format, usage, &self.model_name, observed, pricing)
        };
        match self
            .exchange(
                Outgoing {
                    path,
                    headers: &headers,
                    body: encoded,
                    reading,
                },
                parts,
                wait,
                redactor,
                &guard,
            )
            .await
        {
            Ok(read) => {
                if let (Credential::SignIn(held), Some(sent)) = (&self.credential, &sent) {
                    held.accepted(sent);
                }
                let model = read.reported_model;
                let reported = reported(read.usage.as_ref(), model.as_deref());
                Ok(ModelResponse {
                    text: read.text,
                    calls: read.calls,
                    continuation: read.continuation,
                    model,
                    native_evidence: read.evidence,
                    // The usage of a compaction is the cost of making it,
                    // and says nothing of the size of what replaced the
                    // context.
                    context_tokens: reported
                        .as_ref()
                        .filter(|_| !compaction)
                        .and_then(|reported| reported.context_tokens),
                    usage: reported.map(|reported| reported.usage),
                })
            }
            Err(failed) => {
                let mut failure = failed.failure;
                let service = failed.reported;
                failure.detail = failure
                    .detail
                    .map(|detail| failure::bounded(&redactor.redact(&detail)).into());
                // The name is written to the usage record, which holds no
                // credential a service repeats (RUN-21).
                let model = service.model.map(|model| redactor.redact(&model));
                failure.usage = reported(service.usage.as_ref(), model.as_deref())
                    .map(|reported| Box::new(reported.usage));
                if let (Credential::SignIn(held), Some(sent)) = (&self.credential, &sent) {
                    match failed.status {
                        Some(401) => failure = held.refused(sent, failure, wait).await,
                        // A status of 403 says the account may not do
                        // this, which no renewal changes. No status says
                        // nothing of the token.
                        Some(403) | None => {}
                        Some(_) => held.accepted(sent),
                    }
                }
                Err(failure)
            }
        }
    }
}

impl Gateway for ModelGateway {
    fn support(&self) -> ModelSupport {
        let config = &self.entry.config;
        let controls: &[&str] = match config.format {
            WireFormat::Responses | WireFormat::CodexResponses => &responses::CONTROLS,
            WireFormat::ChatCompletions => &chat::CONTROLS,
        };
        ModelSupport {
            adapter: config.adapter.name().into(),
            format: config.format,
            context_tokens: self.model.context_tokens,
            native_tools: self
                .model
                .native_tools
                .iter()
                .map(|(name, tool)| NativeTool {
                    name: name.clone(),
                    destination: tool.destination.clone(),
                })
                .collect(),
            controls: controls.iter().map(|name| (*name).to_owned()).collect(),
            compacts: self.model.compaction,
            service: config.service.clone(),
            credential: self.binding.clone(),
        }
    }

    fn send<'a>(
        &'a self,
        request: ModelRequest<'a>,
        parts: &'a dyn Parts,
    ) -> BoxFuture<'a, Result<ModelResponse, GatewayFailure>> {
        Box::pin(async move {
            let wait = backoff(
                self.entry.config.bounds.retry_delay_ms,
                request.number.get(),
            );
            let mut redactor = Redactor::default();
            let result = tokio::select! {
                biased;
                // Leaving this branch drops the attempt and with it the
                // connection, so nothing more is received or paid for
                // (AGENT-18).
                () = request.canceled.canceled() => Err(GatewayFailure::canceled()),
                result = self.attempt(request, parts, wait, &mut redactor) => result,
            };
            result.map_err(|mut failure| {
                failure.message = redactor.redact(&failure.message);
                failure.detail = failure.detail.map(|detail| redactor.redact(&detail).into());
                failure
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use harness_records::{AttributionField, AttributionSource, AttributionValue};

    use super::*;

    #[test]
    fn only_codex_defaults_to_events_without_a_media_type() {
        let codex = Reading::Responses(Dialect::Codex);
        assert!(codex.streamed(200, None));
        assert!(codex.streamed(201, None));
        for kind in ["text/plain", "application/problem+json", ""] {
            assert!(!codex.streamed(201, Some(kind)), "{kind:?}");
        }
        assert!(!codex.streamed(429, None));
        assert!(codex.streamed(200, Some("Text/Event-Stream; charset=utf-8")));
        assert!(!codex.streamed(200, Some("Application/JSON; charset=utf-8")));
        for reading in [
            Reading::Responses(Dialect::Gateway),
            Reading::Chat,
            Reading::Compaction(vec![]),
        ] {
            assert!(!reading.streamed(200, None));
            assert!(reading.streamed(200, Some("text/event-stream")));
        }
    }

    fn field(value: &str) -> Option<AttributionField> {
        Some(AttributionField {
            value: AttributionValue::new(value).unwrap(),
            source: AttributionSource::Caller,
        })
    }

    #[test]
    fn each_stated_field_of_the_attribution_is_a_header() {
        let attribution = Attribution {
            principal: field("did:key:alice"),
            session: field("session-0123456789"),
            ci: field("run-7"),
            ..Attribution::default()
        };
        let headers: Vec<(&str, String)> = attribution_headers(&attribution)
            .into_iter()
            .map(|header| (header.name, header.value))
            .collect();
        assert_eq!(
            headers,
            [
                ("x-cf-harness-principal", "did:key:alice".to_owned()),
                ("x-cf-harness-session", "session-0123456789".to_owned()),
                ("x-cf-harness-ci", "run-7".to_owned()),
                (
                    "user-agent",
                    "cf-harness (principal=did:key:alice; session=session-; ci=run-7)".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn a_session_with_no_attribution_sends_only_the_harness_name() {
        let headers = attribution_headers(&Attribution::default());
        assert_eq!(headers.len(), 1);
        assert_eq!(headers[0].value, "cf-harness");
    }

    #[test]
    fn the_wait_doubles_for_each_attempt_after_the_first() {
        assert_eq!(backoff(1000, 1), 1000);
        assert_eq!(backoff(1000, 2), 2000);
        assert_eq!(backoff(1000, 3), 4000);
        assert_eq!(backoff(0, 9), 0);
        assert_eq!(backoff(u64::MAX, 40), u64::MAX);
    }

    #[test]
    fn a_request_identifier_has_the_form_of_a_uuid() {
        let id = request_id().unwrap();
        assert_eq!(id.len(), 36);
        assert_eq!(id.as_bytes()[14], b'4');
        assert_ne!(id, request_id().unwrap());
    }
}
