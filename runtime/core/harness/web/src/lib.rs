//! Anonymous, bounded web reads. The loop checks the open-internet
//! destination and stamps the returned bytes by origin (TOOL-27 to TOOL-29).

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

mod http;
mod network;

use fluent_uri::{Uri, UriRef};
use harness_loop::{BoxFuture, Call, Canceled, Fault, Opening, Provider};
use harness_records::{
    Boundary, CallId, Class, Content, DescribedTool, Destination, Digest, Disposition, EffectClass,
    Health, IngestSource, ModelView, ProviderEntry, ProviderSource, RunsIn, SourceRead, Span,
    StatedOrigin, Timestamp, ToolDescriptor, ToolEffect, ToolName, ToolOutcome, TrustKind,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

/// Resolves an absolute DNS name for a host that pins the returned socket.
/// Refuses the entire set if any answer is private or on a local interface.
pub async fn public_address(host: &str, port: u16) -> Option<std::net::SocketAddr> {
    network::checked(&network::Internet, host, port).await.ok()
}

/// Where a provider's configured address may lead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// HTTPS to a host whose every address is on the open internet.
    Internet,
    /// HTTP to `127.0.0.1`, for a service on this machine.
    Loopback,
}

impl Reach {
    /// Whether `url` has the scheme and, on this machine, the host that a
    /// request of this reach may use. The request checks the address again.
    pub fn admits(self, url: &str) -> bool {
        match self {
            Self::Internet => url.starts_with("https://"),
            Self::Loopback => {
                url.starts_with("http://127.0.0.1:") || url.starts_with("http://127.0.0.1/")
            }
        }
    }
}

/// Why a provider's own request has no response.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadError {
    /// The address, or what it resolved to, may not be dialed.
    Blocked,
    /// The response is larger than the caller's bound.
    Size,
    /// No usable response arrived.
    Unreachable,
}

/// One anonymous GET of an address that a provider's settings name. It sends
/// no credential, follows no redirect and returns the status, with the body
/// where the status is 200.
/// The caller bounds the time by dropping the future.
pub async fn read(
    url: &str,
    accept: &'static str,
    max: usize,
    reach: Reach,
) -> Result<(u16, Vec<u8>), ReadError> {
    if !reach.admits(url) {
        return Err(ReadError::Blocked);
    }
    match reach {
        Reach::Internet => http::read(&network::Internet, url, accept, max).await,
        Reach::Loopback => http::read(&network::Loopback, url, accept, max).await,
    }
    .map_err(|error| match error {
        Error::Blocked => ReadError::Blocked,
        Error::Size => ReadError::Size,
        _ => ReadError::Unreachable,
    })
}

const MAX_BYTES: usize = 1_000_000;
const MAX_MS: u64 = 60_000;
const REDIRECTS: usize = 5;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Input {
    url: String,
    max_bytes: Option<usize>,
    timeout_ms: Option<u64>,
}

#[derive(Debug)]
enum Error {
    Blocked,
    Type,
    Size,
    Redirect,
    Network,
    Timeout,
    Canceled,
}

impl Error {
    fn outcome(self) -> ToolOutcome {
        let class = match self {
            Self::Network => Class::fault(),
            Self::Timeout => Class::timeout(),
            Self::Canceled => Class::interrupted(),
            _ => {
                return ToolOutcome::of(Disposition::Refused {
                    class: Class::new(match self {
                        Self::Type => "content-type",
                        Self::Size => "size",
                        Self::Redirect => "redirect",
                        _ => "blocked-url",
                    })
                    .unwrap(),
                });
            }
        };
        ToolOutcome::of(Disposition::Failed {
            class,
            correctable: false,
        })
    }
}

async fn fetch(
    network: &impl network::Network,
    url: String,
    max: usize,
) -> Result<ToolOutcome, Error> {
    let mut current = url.clone();
    for hop in 0..=REDIRECTS {
        match http::get(network, &current, max).await? {
            http::Reply::Redirect(location) => {
                if hop == REDIRECTS {
                    return Err(Error::Redirect);
                }
                let base = Uri::parse(current.as_str()).map_err(|_| Error::Blocked)?;
                let next = UriRef::parse(location.as_str())
                    .map_err(|_| Error::Blocked)?
                    .resolve_against(&base)
                    .map_err(|_| Error::Blocked)?;
                current = next.to_string();
            }
            http::Reply::Body {
                status,
                media,
                text,
            } => {
                let digest = Digest::of(text.as_bytes());
                let page = SourceRead::page(current.clone(), digest.clone());
                let origin = StatedOrigin {
                    origin: IngestSource::UrlFetch {
                        url,
                        final_url: current,
                    },
                    authenticated: None,
                    received_at: OffsetDateTime::now_utc()
                        .format(&Rfc3339)
                        .map_err(|_| Error::Network)?,
                    value_digest: digest,
                };
                let mut outcome = ToolOutcome::of(if (200..300).contains(&status) {
                    Disposition::Ok
                } else {
                    Disposition::Failed {
                        class: Class::new("http").unwrap(),
                        correctable: (400..500).contains(&status),
                    }
                });
                outcome.sources = vec![page];
                outcome.origin = Some(origin);
                outcome.raw = Some(Content::Inline(
                    json!({"status":status,"media":media,"text":text}),
                ));
                outcome.view = Some(ModelView {
                    text: vec![Span::Text(text)],
                    fields: Some(json!({"status":status,"media":media})),
                    ..Default::default()
                });
                return Ok(outcome);
            }
        }
    }
    Err(Error::Redirect)
}

fn fault(message: &str) -> Fault {
    Fault {
        boundary: Boundary::Configuration,
        class: Class::configuration(),
        message: message.into(),
        detail: None,
    }
}

fn validate<S>(entry: &ProviderEntry<S>) -> Result<(), Fault> {
    if !matches!(&entry.source,ProviderSource::BuiltIn{provider,settings} if provider=="web" && settings.is_empty())
        || entry.trust != TrustKind::LabeledByOrigin
        || entry.destination != Some(Destination::OpenInternet {})
    {
        return Err(fault(
            "Web requires origin labeling, the open internet destination and no settings.",
        ));
    }
    Ok(())
}

/// The session's web provider. Search belongs to the model gateway.
pub struct Web {
    active: Mutex<Option<BTreeMap<CallId, Canceled>>>,
}

struct Flight<'a>(&'a Web, &'a CallId);

impl Drop for Flight<'_> {
    fn drop(&mut self) {
        if let Some(active) = self.0.active.lock().unwrap().as_mut() {
            active.remove(self.1);
        }
    }
}

impl Web {
    /// Validates the profile before the loop makes any call.
    pub fn new(entry: &ProviderEntry) -> Result<Self, Fault> {
        validate(entry)?;
        Ok(Self {
            active: Default::default(),
        })
    }

    async fn run(
        &self,
        network: &impl network::Network,
        id: &CallId,
        deadline: Timestamp,
        canceled: &Canceled,
        input: &Value,
    ) -> ToolOutcome {
        let Ok(input) = serde_json::from_value::<Input>(input.clone()) else {
            return Error::Blocked.outcome();
        };
        let max = input.max_bytes.unwrap_or(200_000);
        let ms = input.timeout_ms.unwrap_or(15_000);
        if !(1..=MAX_BYTES).contains(&max) || !(1..=MAX_MS).contains(&ms) {
            return Error::Size.outcome();
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let remaining = Duration::from_millis(deadline.0)
            .saturating_sub(now)
            .min(Duration::from_millis(ms));
        if remaining.is_zero() {
            return Error::Timeout.outcome();
        }
        let stop = Canceled::new();
        {
            let mut state = self.active.lock().unwrap();
            let Some(active) = state.as_mut() else {
                return Error::Canceled.outcome();
            };
            active.insert(id.clone(), stop.clone());
        }
        let _flight = Flight(self, id);
        tokio::select! {
            biased;
            () = canceled.canceled() => Error::Canceled.outcome(),
            () = stop.canceled() => Error::Canceled.outcome(),
            result = tokio::time::timeout(remaining, fetch(network, input.url, max)) =>
                result.unwrap_or(Err(Error::Timeout)).unwrap_or_else(Error::outcome),
        }
    }
}

impl Provider for Web {
    fn open<'a>(
        &'a self,
        opening: Opening<'a>,
    ) -> BoxFuture<'a, Result<Vec<DescribedTool>, Fault>> {
        Box::pin(async move {
            validate(opening.entry)?;
            *self.active.lock().unwrap() = Some(BTreeMap::new());
            Ok(opening.entry.tools.iter()
                .filter(|name| name.as_str() == "web_fetch")
                .map(|name| ToolDescriptor {
                    name: name.clone(),
                    title: "Fetch a web page".into(),
                    description: "Read public HTTP or HTTPS text as quoted material. Supply no credentials.".into(),
                    input_schema: json!({
                        "type": "object", "additionalProperties": false, "required": ["url"],
                        "properties": {
                            "url": {"type":"string","minLength":1,"maxLength":8192},
                            "maxBytes": {"type":"integer","minimum":1,"maximum":MAX_BYTES},
                            "timeoutMs": {"type":"integer","minimum":1,"maximum":MAX_MS}
                        }
                    }),
                    effect: ToolEffect::Read,
                    concurrent: true,
                    runs_in: RunsIn::Process,
                    repeatable_for_ms: None,
                    owes: vec![],
                    references: vec![],
                    view_bytes: Some(MAX_BYTES as u64 + 1024),
                }.into()).collect())
        })
    }

    fn health(&self) -> BoxFuture<'_, Health> {
        Box::pin(async {
            Health {
                reachable: self.active.lock().unwrap().is_some(),
                detail: None,
            }
        })
    }

    fn authority(&self) -> Option<String> {
        Some("Anonymous HTTP and HTTPS GET on the open internet.".into())
    }

    fn effect_of(&self, _: &ToolName, _: &Value) -> EffectClass {
        EffectClass::Read
    }

    fn invoke<'a>(&'a self, call: Call<'a>) -> BoxFuture<'a, Result<ToolOutcome, Fault>> {
        Box::pin(async move {
            if call.tool.as_str() != "web_fetch" {
                return Ok(ToolOutcome::of(Disposition::Refused {
                    class: Class::unsupported(),
                }));
            }
            Ok(self
                .run(
                    &network::Internet,
                    &call.context.call,
                    call.context.deadline,
                    call.canceled,
                    call.input,
                )
                .await)
        })
    }

    fn outcome<'a>(&'a self, _: Call<'a>) -> BoxFuture<'a, Result<Option<ToolOutcome>, Fault>> {
        Box::pin(async { Ok(None) })
    }

    fn settled<'a>(&'a self, _: Call<'a>) -> BoxFuture<'a, Result<ToolOutcome, Fault>> {
        Box::pin(async { Err(fault("Web calls never return pending.")) })
    }

    fn cancel<'a>(&'a self, id: &'a CallId) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if let Some(stop) = self
                .active
                .lock()
                .unwrap()
                .as_ref()
                .and_then(|calls| calls.get(id))
            {
                stop.cancel()
            }
        })
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {
            if let Some(active) = self.active.lock().unwrap().take() {
                for stop in active.values() {
                    stop.cancel()
                }
            }
        })
    }
}

#[cfg(test)]
mod tests;
