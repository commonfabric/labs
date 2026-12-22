//! Anonymous, bounded web reads. The loop checks the open-internet
//! destination and stamps the returned bytes by origin (TOOL-27 to TOOL-29).

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

mod http;
mod network;

use fluent_uri::{Uri, UriRef};
use harness_loop::{BoxFuture, Call, Canceled, Fault, Files, Opening, Provider};
use harness_records::{
    Attachment, Boundary, CallId, Class, Content, DescribedTool, Destination, Digest, Disposition,
    EffectClass, FILE_KIND, Health, IngestSource, ModelView, ProviderEntry, ProviderSource,
    Referent, RunsIn, Span, StatedOrigin, Timestamp, ToolDescriptor, ToolEffect, ToolName,
    ToolOutcome, TrustKind,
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

const MAX_BYTES: usize = 1_000_000;
/// The largest picture a fetch saves.
const MAX_PICTURE_BYTES: usize = 20_000_000;
const MAX_MS: u64 = 60_000;
const REDIRECTS: usize = 5;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Input {
    url: String,
    max_bytes: Option<usize>,
    timeout_ms: Option<u64>,
}

/// The tool that saves a picture, which writes a file of the session and so
/// is a change (§18.3.4).
const SAVE_PICTURE: &str = "web_save_picture";

#[derive(Debug)]
enum Error {
    Blocked,
    Type,
    Size,
    Redirect,
    Network,
    Timeout,
    Canceled,
    Saving(Fault),
}

impl Error {
    fn outcome(self) -> Result<ToolOutcome, Fault> {
        let class = match self {
            Self::Saving(fault) => return Err(fault),
            Self::Network => Class::fault(),
            Self::Timeout => Class::timeout(),
            Self::Canceled => Class::interrupted(),
            _ => {
                return Ok(ToolOutcome::of(Disposition::Refused {
                    class: Class::new(match self {
                        Self::Type => "content-type",
                        Self::Size => "size",
                        Self::Redirect => "redirect",
                        _ => "blocked-url",
                    })
                    .unwrap(),
                }));
            }
        };
        Ok(ToolOutcome::of(Disposition::Failed {
            class,
            correctable: false,
        }))
    }
}

/// Fetches `url`, following redirects. Where `pictures` is given, a
/// successful reply must be a picture, which is saved there as a file of the
/// session; the model is shown it and given a handle to the file (§18.3.4).
async fn fetch(
    network: &impl network::Network,
    url: String,
    max: usize,
    pictures: Option<&dyn Files>,
) -> Result<ToolOutcome, Error> {
    let want = match pictures {
        Some(_) => http::Want::Picture,
        None => http::Want::Text,
    };
    let mut current = url.clone();
    // Every address the fetch was sent to after the first, the last being
    // the one that answers.
    let mut followed: Vec<String> = Vec::new();
    for hop in 0..=REDIRECTS {
        // The request that answers is sent after this, so the time is within
        // the fetch.
        let received_at = OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .map_err(|_| Error::Network)?;
        let (mut outcome, value_digest) = match http::get(network, &current, max, want).await? {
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
                followed.push(current.clone());
                continue;
            }
            http::Reply::Failed { status, bytes } => {
                let mut outcome = ToolOutcome::of(failed(status));
                outcome.view = Some(ModelView {
                    fields: Some(json!({"status":status})),
                    ..Default::default()
                });
                (outcome, Digest::of(&bytes))
            }
            http::Reply::Body {
                status,
                media,
                text,
            } => {
                let mut outcome = ToolOutcome::of(if (200..300).contains(&status) {
                    Disposition::Ok
                } else {
                    failed(status)
                });
                let digest = Digest::of(text.as_bytes());
                outcome.raw = Some(Content::Inline(
                    json!({"status":status,"media":media,"text":text}),
                ));
                outcome.view = Some(ModelView {
                    text: vec![Span::Text(text)],
                    fields: Some(json!({"status":status,"media":media})),
                    ..Default::default()
                });
                (outcome, digest)
            }
            http::Reply::Picture { media, bytes } => {
                let files = pictures.ok_or(Error::Type)?;
                let file = files
                    .put(bytes, Some(media.into()))
                    .await
                    .map_err(Error::Saving)?;
                let mut outcome = ToolOutcome::of(Disposition::Ok);
                outcome.referents = vec![Referent {
                    identity: file.digest.as_str().into(),
                    kind: FILE_KIND.into(),
                    space: None,
                    label: None,
                    shape: media.into(),
                }];
                outcome.view = Some(ModelView {
                    text: vec![
                        Span::Text("Saved the picture as ".into()),
                        Span::Referent(0),
                        Span::Text(".".into()),
                    ],
                    attachments: vec![Attachment {
                        digest: file.digest.clone(),
                        media_type: media.into(),
                        bytes: file.bytes,
                    }],
                    ..Default::default()
                });
                let digest = file.digest.clone();
                outcome.raw = Some(Content::File(file));
                (outcome, digest)
            }
        };
        outcome.origin = Some(StatedOrigin {
            origin: IngestSource::UrlFetch {
                url,
                redirects: followed
                    .split_last()
                    .map(|(_, r)| r.to_vec())
                    .unwrap_or_default(),
                // No cookie, credential, body or signature, and every hop to
                // a public address (TOOL-27).
                anonymous: true,
                final_url: current,
            },
            authenticated: None,
            received_at,
            value_digest,
        });
        return Ok(outcome);
    }
    Err(Error::Redirect)
}

/// The failure of a reply with `status`, which is not a success.
fn failed(status: u16) -> Disposition {
    Disposition::Failed {
        class: Class::new("http").unwrap(),
        correctable: (400..500).contains(&status),
    }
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
        pictures: Option<&dyn Files>,
    ) -> Result<ToolOutcome, Fault> {
        let Ok(input) = serde_json::from_value::<Input>(input.clone()) else {
            return Error::Blocked.outcome();
        };
        let (bound, default) = match pictures {
            Some(_) => (MAX_PICTURE_BYTES, MAX_PICTURE_BYTES),
            None => (MAX_BYTES, 200_000),
        };
        let max = input.max_bytes.unwrap_or(default);
        let ms = input.timeout_ms.unwrap_or(15_000);
        if !(1..=bound).contains(&max) || !(1..=MAX_MS).contains(&ms) {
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
            result = tokio::time::timeout(remaining, fetch(network, input.url, max, pictures)) =>
                result.unwrap_or(Err(Error::Timeout)).or_else(Error::outcome),
        }
    }
}

impl Provider for Web {
    fn anonymous_fetch(&self, tool: &ToolName, input: &Value) -> Option<String> {
        // Every call of either tool is one, whatever its input holds.
        matches!(tool.as_str(), "web_fetch" | SAVE_PICTURE)
            .then(|| input["url"].as_str().unwrap_or_default().to_owned())
    }

    fn records_fetches(&self) -> bool {
        true
    }

    fn open<'a>(
        &'a self,
        opening: Opening<'a>,
    ) -> BoxFuture<'a, Result<Vec<DescribedTool>, Fault>> {
        Box::pin(async move {
            validate(opening.entry)?;
            *self.active.lock().unwrap() = Some(BTreeMap::new());
            let input = |max: usize| {
                json!({
                    "type": "object", "additionalProperties": false, "required": ["url"],
                    "properties": {
                        "url": {"type":"string","minLength":1,"maxLength":8192},
                        "maxBytes": {"type":"integer","minimum":1,"maximum":max},
                        "timeoutMs": {"type":"integer","minimum":1,"maximum":MAX_MS}
                    }
                })
            };
            Ok(opening.entry.tools.iter()
                .filter_map(|name| {
                    let (title, description, schema, effect) = match name.as_str() {
                        "web_fetch" => ("Fetch a web page",
                            "Read public HTTP or HTTPS text as quoted material. Supply no credentials.",
                            input(MAX_BYTES), ToolEffect::Read),
                        SAVE_PICTURE => ("Save a picture from the web",
                            "Save a public PNG, JPEG, GIF or WebP picture as a file of the session, and see it. Supply no credentials.",
                            input(MAX_PICTURE_BYTES), ToolEffect::Change),
                        _ => return None,
                    };
                    Some(ToolDescriptor {
                        name: name.clone(),
                        title: title.into(),
                        description: description.into(),
                        input_schema: schema,
                        effect,
                        concurrent: true,
                        runs_in: RunsIn::Process,
                        // Repeating a save fetches the address again and keeps
                        // what it receives under its digest, so the same bytes
                        // are kept once.
                        repeatable_for_ms: (effect == ToolEffect::Change).then_some(MAX_MS),
                        owes: vec![],
                        references: vec![],
                        view_bytes: Some(MAX_BYTES as u64 + 1024),
                    }.into())
                })
                .collect())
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

    fn effect_of(&self, tool: &ToolName, _: &Value) -> EffectClass {
        match tool.as_str() {
            SAVE_PICTURE => EffectClass::Change,
            _ => EffectClass::Read,
        }
    }

    fn invoke<'a>(&'a self, call: Call<'a>) -> BoxFuture<'a, Result<ToolOutcome, Fault>> {
        Box::pin(async move {
            let pictures = match call.tool.as_str() {
                "web_fetch" => None,
                SAVE_PICTURE => Some(call.files),
                _ => {
                    return Ok(ToolOutcome::of(Disposition::Refused {
                        class: Class::unsupported(),
                    }));
                }
            };
            self.run(
                &network::Internet,
                &call.context.call,
                call.context.deadline,
                call.canceled,
                call.input,
                pictures,
            )
            .await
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
