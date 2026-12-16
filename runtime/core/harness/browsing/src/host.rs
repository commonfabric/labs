//! One socket owns one page. A canceled exchange drops that socket, so
//! neither a partial frame nor a late response can reach the next call.

use std::net::SocketAddr;

use harness_loop::{Call, Fault};
use harness_records::{
    Attachment, Class, Content, Digest, Disposition, IngestSource, ModelView, Span, StatedOrigin,
    ToolOutcome,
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

pub(crate) struct Page {
    stream: TcpStream,
    pin: Option<SocketAddr>,
    url: String,
}

impl Page {
    pub async fn connect(policy: &Policy) -> Option<Self> {
        let mut stream = TcpStream::connect(policy.host).await.ok()?;
        let mut greeting = [0; READY.len()];
        stream.read_exact(&mut greeting).await.ok()?;
        if greeting != READY {
            return None;
        }
        Some(Self {
            stream,
            pin: None,
            url: format!("{}/", policy.site),
        })
    }

    async fn exchange(&mut self, policy: &Policy, operation: &Operation) -> Option<Reply> {
        if self.pin.is_none() {
            self.pin = policy.pin().await.ok()?;
        }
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
        let reply: Reply = serde_json::from_slice(&buffer).ok()?;
        policy.allows(&reply.url).then_some(reply)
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
        let mut raw = Content::Inline(json!(reply));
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
        let Ok(received_at) = OffsetDateTime::now_utc().format(&Rfc3339) else {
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
        outcome.view = Some(view);
        outcome.raw = Some(raw);
        Ok(Some(outcome))
    }
}
