//! One socket owns one page. A canceled exchange drops that socket, so
//! neither a partial frame nor a late response can reach the next call.

use std::net::SocketAddr;

use harness_loop::{Call, Fault};
use harness_records::{
    Attachment, Class, Content, Digest, Disposition, IngestSource, ModelView, SourceRead, Span,
    StatedOrigin, ToolOutcome,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

use crate::{
    failed,
    policy::Policy,
    tools::{MAX_TEXT, Observation, Operation},
};

const READY: &[u8] = b"browser-host\n";
const MAX_FRAME: usize = 256 * 1024;
pub(crate) const MAX_PNG: u64 = 2 * 1024 * 1024;

#[derive(Serialize)]
struct Request<'a> {
    site: &'a str,
    pin: Option<SocketAddr>,
    operation: &'a Operation,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    site: Option<String>,
    #[serde(default)]
    tls: bool,
    #[serde(default, skip_serializing)]
    actions: Vec<Action>,
    url: String,
    result: PageResult,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, tag = "kind", rename_all = "snake_case")]
enum PageResult {
    Done {},
    Text { title: String, text: String },
    Dom { title: String, dom: String },
    Screenshot { bytes: u64 },
}

/// The trusted host reports interventions made through another surface
/// before this view, including input from another agent on the page.
#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Action {
    Evaluate,
    Fill,
    Type,
    Select,
    Press,
    Handoff,
    Takeover,
    Click,
    Check,
    SignIn,
}

/// Strip user information only in the authority. The kernel validates the
/// resulting address, and the binding checks its origin separately.
fn address(url: &str) -> Option<String> {
    let url = url.split('#').next()?;
    if url.len() > 8192 || url.contains(['\\', '\n', '\r', '\t']) {
        return None;
    }
    let (scheme, rest) = url.split_once("://")?;
    let boundary = rest.find(['/', '?']).unwrap_or(rest.len());
    let host = rest[..boundary].rsplit('@').next()?;
    let tail = &rest[boundary..];
    let slash = if tail.starts_with('?') { "/" } else { "" };
    let clean = format!("{scheme}://{host}{slash}{tail}");
    commonfabric_core_kernel::valid_fetch_url(&clean).then_some(clean)
}

pub(crate) struct Page {
    written: bool,
    stream: TcpStream,
    pin: Option<SocketAddr>,
    url: String,
}

impl Page {
    pub async fn connect(policy: &Policy, takeover: bool) -> Option<Self> {
        let mut stream = TcpStream::connect(policy.host).await.ok()?;
        let mut greeting = [0; READY.len()];
        stream.read_exact(&mut greeting).await.ok()?;
        if greeting != READY {
            return None;
        }
        Some(Self {
            written: takeover,
            stream,
            pin: None,
            url: format!("{}/", policy.site),
        })
    }

    async fn exchange(&mut self, policy: &Policy, operation: &Operation) -> Option<Reply> {
        if self.pin.is_none() {
            self.pin = policy.pin().await.ok()?;
        }
        // Input may take effect before the host acknowledges it.
        self.written |= matches!(operation, Operation::Type { .. });
        let request = serde_json::to_vec(&Request {
            site: &policy.site,
            pin: self.pin,
            operation,
        })
        .ok()?;
        self.stream
            .write_u32(request.len().try_into().ok()?)
            .await
            .ok()?;
        self.stream.write_all(&request).await.ok()?;
        let size = self.stream.read_u32().await.ok()? as usize;
        if size > MAX_FRAME {
            return None;
        }
        let mut buffer = vec![0; size];
        self.stream.read_exact(&mut buffer).await.ok()?;
        let mut reply: Reply = serde_json::from_slice(&buffer).ok()?;
        if reply.site.as_ref().is_some_and(|site| site != &policy.site) {
            return None;
        }
        reply.url = match address(&reply.url) {
            Some(url) if policy.allows(&url) => url,
            None if reply.site.is_some() => policy.site.clone(),
            _ => return None,
        };
        self.written |= reply
            .actions
            .iter()
            .any(|action| !matches!(action, Action::Click | Action::Check));
        Some(reply)
    }

    /// Accepts only a bounded PNG frame. The host masks input fields
    /// before capture. The model never receives a host path.
    async fn png(&mut self, size: u64, limit: u64) -> Option<Vec<u8>> {
        if !(45..=limit).contains(&size) {
            return None;
        }
        let mut data = vec![0; size as usize];
        self.stream.read_exact(&mut data).await.ok()?;
        if !data.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
            || !data.ends_with(b"\0\0\0\0IEND\xaeB`\x82")
        {
            return None;
        }
        for bytes in [&data[16..20], &data[20..24]] {
            if !(1..=4096).contains(&u32::from_be_bytes(bytes.try_into().ok()?)) {
                return None;
            }
        }
        Some(data)
    }

    pub async fn perform(
        &mut self,
        policy: &Policy,
        operation: &Operation,
        limit: u64,
        call: &Call<'_>,
    ) -> Result<Option<ToolOutcome>, Fault> {
        let Some(reply) = self.exchange(policy, operation).await else {
            return Ok(None);
        };
        let mut view = ModelView::default();
        let mut record = json!(reply);
        record["written"] = json!(self.written);
        record["credentialed"] = json!(policy.locked_down);
        let mut raw = Content::Inline(record);
        let mut read = None;
        let digest = match (operation, &reply.result) {
            (
                Operation::Observe {
                    kind: Observation::Text,
                },
                PageResult::Text { title, text },
            )
            | (
                Operation::Observe {
                    kind: Observation::Dom,
                },
                PageResult::Dom { title, dom: text },
            ) if text.len() <= MAX_TEXT
                && title.len() <= 1024
                && !text.contains('\0')
                && !title.contains('\0') =>
            {
                read = Some((Digest::of(text.as_bytes()), true));
                view.text.push(Span::Text(text.clone()));
                view.fields = Some(json!({"title":title}));
                Digest::of(&serde_json::to_vec(&reply.result).unwrap())
            }
            (
                Operation::Observe {
                    kind: Observation::Screenshot,
                },
                PageResult::Screenshot { bytes },
            ) => {
                let Some(data) = self.png(*bytes, limit).await else {
                    return Ok(None);
                };
                let file = call.files.put(data, Some("image/png".into())).await?;
                let digest = file.digest.clone();
                view.attachments.push(Attachment {
                    digest: digest.clone(),
                    media_type: "image/png".into(),
                    bytes: *bytes,
                });
                raw = Content::File(file);
                // A picture shows the part of the page that is on the screen.
                read = Some((digest.clone(), false));
                digest
            }
            (Operation::Observe { .. }, _) => return Ok(None),
            (_, PageResult::Done {}) => {
                view.fields = Some(json!({"done":true}));
                Digest::of(b"{\"done\":true}")
            }
            _ => return Ok(None),
        };
        let url = match operation {
            Operation::Navigate { url } => url.clone(),
            _ => self.url.clone(),
        };
        self.url = reply.url;
        let time = match call.observations {
            Some(run) => {
                OffsetDateTime::from_unix_timestamp_nanos(i128::from(run.now().0) * 1_000_000).ok()
            }
            None => Some(OffsetDateTime::now_utc()),
        };
        let Some(received_at) = time.and_then(|t| t.format(&Rfc3339).ok()) else {
            return Ok(Some(failed(Class::fault())));
        };
        let mut outcome = ToolOutcome::of(Disposition::Ok);
        outcome.origin = Some(StatedOrigin {
            origin: IngestSource::UrlFetch {
                url,
                final_url: self.url.clone(),
            },
            authenticated: None,
            received_at,
            value_digest: digest,
        });
        outcome.sources = read
            .into_iter()
            .map(|(digest, whole)| SourceRead {
                whole,
                ..SourceRead::page(self.url.clone(), digest)
            })
            .collect();
        outcome.view = Some(view);
        outcome.raw = Some(raw);
        Ok(Some(outcome))
    }
}
