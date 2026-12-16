//! One POST per index call. The signature covers the service, exact body,
//! operation and call identifier. Redirects and retries are never followed.

use std::{fs::File, io::Read, net::Ipv4Addr, path::Path, sync::Arc};

use base64::{Engine, engine::general_purpose::STANDARD};
use commonfabric_core_identity::SigningKey;
use harness_loop::{Call, Fault};
use harness_records::*;
use http_body_util::{BodyExt, Full, Limited};
use hyper::{Request, Uri, body::Bytes, client::conn::http1};
use hyper_util::rt::TokioIo;
use rustix::fs::{Mode, OFlags, open};
use serde::Deserialize;
use serde_json::json;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
};
use tokio_rustls::{
    TlsConnector,
    rustls::{ClientConfig, RootCertStore, pki_types::ServerName},
};
use zeroize::Zeroizing;

use super::{FEEDBACK, PATTERN, RESULTS, SEARCH, SOURCE, VIEW_BYTES, config, success};

const RESPONSE_BYTES: usize = 256 * 1024;

/// Only a literal loopback address may use cleartext transport.
pub(super) fn endpoint(text: &str) -> Result<Uri, Fault> {
    let invalid = || config("Expected an HTTPS index URL or HTTP on IPv4 loopback.");
    let uri: Uri = text.parse().map_err(|_| invalid())?;
    let authority = uri.authority().ok_or_else(invalid)?;
    let host = authority.host();
    if text.contains(['#', '\\'])
        || uri.query().is_some()
        || authority.as_str().contains('@')
        || host.is_empty()
        || host.starts_with('[')
        || (authority.as_str() != host && !matches!(authority.port_u16(), Some(1..)))
        || !(uri.scheme_str() == Some("https")
            || (uri.scheme_str() == Some("http")
                && host.parse::<Ipv4Addr>().is_ok_and(|ip| ip.is_loopback())))
    {
        return Err(invalid());
    }
    Ok(uri)
}

/// Accepts the agent seed in the same raw or hex form as Fabric.
fn signer(path: &Path) -> Option<SigningKey> {
    let mut bytes = Zeroizing::new(Vec::with_capacity(67));
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let file = File::from(open(path, flags, Mode::empty()).ok()?);
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    file.take(67).read_to_end(&mut bytes).ok()?;
    let mut seed = Zeroizing::new([0; 32]);
    match bytes.len() {
        32 => seed.copy_from_slice(&bytes),
        64..=66 => hex::decode_to_slice(bytes.trim_ascii(), &mut *seed).ok()?,
        _ => return None,
    }
    Some(SigningKey::from_seed(&seed))
}

pub(super) struct Index {
    url: Uri,
    key: SigningKey,
    prefix: String,
}

pub(super) trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

impl Index {
    pub(super) fn open(url: &str, identity: &Path) -> Result<Self, Fault> {
        let url = endpoint(url)?;
        let key = signer(identity).ok_or_else(|| config("Cannot read the agent signing key."))?;
        let prefix = format!(
            "pattern:{}:",
            Digest::of(format!("{}\n{}", url, key.did()).as_bytes()).as_str()
        );
        Ok(Self { url, key, prefix })
    }

    #[expect(deprecated, reason = "The workspace uses the ring TLS provider.")]
    pub(super) async fn connect(&self) -> Result<Box<dyn Stream>, Class> {
        let host = self.url.host().unwrap();
        let tls = self.url.scheme_str() == Some("https");
        let port = self.url.port_u16().unwrap_or(if tls { 443 } else { 80 });
        let tcp = TcpStream::connect((host, port))
            .await
            .map_err(|_| Class::fault())?;
        if !tls {
            return Ok(Box::new(tcp));
        }
        let roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let config = ClientConfig::builder_with_provider(Arc::new(
            tokio_rustls::rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .map_err(|_| Class::fault())?
        .with_root_certificates(roots)
        .with_no_client_auth();
        let name = ServerName::try_from(host.to_owned()).map_err(|_| Class::configuration())?;
        let stream = TlsConnector::from(Arc::new(config))
            .connect(name, tcp)
            .await
            .map_err(|_| Class::fault())?;
        Ok(Box::new(stream))
    }

    pub(super) async fn invoke(&self, call: Call<'_>) -> Result<ToolOutcome, Class> {
        let mut input = call.input.clone();
        if call.tool.as_str() != SEARCH {
            let id = input["pattern"]
                .as_str()
                .and_then(|p| p.strip_prefix(&self.prefix))
                .ok_or_else(Class::invalid)?;
            input["pattern"] = json!(id);
        }
        let body =
            serde_json::to_vec(&json!({"call":call.context.call, "tool":call.tool,"input":input}))
                .map_err(|_| Class::invalid())?;
        let mut payload =
            format!("commonfabric/pattern-index/v1\nPOST\n{}\n", self.url).into_bytes();
        payload.extend_from_slice(&body);
        let proof = self.key.try_sign(&payload).map_err(|_| Class::fault())?;
        let request = Request::post(self.url.path())
            .header("host", self.url.authority().unwrap().as_str())
            .header("content-type", "application/json")
            .header("connection", "close")
            .header("x-agent", self.key.did().as_str())
            .header("x-signature", STANDARD.encode(proof))
            .body(Full::new(Bytes::from(body)))
            .map_err(|_| Class::fault())?;
        let (mut sender, connection) = http1::handshake(TokioIo::new(self.connect().await?))
            .await
            .map_err(|_| Class::fault())?;
        // Poll the connection with the response so dropping the call also
        // closes the socket, including while the peer is streaming.
        let exchange = async {
            let response = sender
                .send_request(request)
                .await
                .map_err(|_| Class::fault())?;
            match response.status().as_u16() {
                200 => (),
                401 | 403 => {
                    return Ok(ToolOutcome::of(Disposition::Refused {
                        class: Class::authority(),
                    }));
                }
                404 => return Err(Class::not_found()),
                408 | 504 => return Err(Class::timeout()),
                _ => return Err(Class::fault()),
            }
            let bytes = Limited::new(response.into_body(), RESPONSE_BYTES)
                .collect()
                .await
                .map_err(|_| Class::fault())?
                .to_bytes();
            self.decode(call.tool.as_str(), &bytes)
        };
        tokio::pin!(exchange);
        tokio::select! {
            result = &mut exchange => result,
            _ = connection => exchange.await,
        }
    }

    /// Only typed content can reach the view. Labels, receipts and tool
    /// descriptors cannot be supplied by the index.
    fn decode(&self, name: &str, bytes: &[u8]) -> Result<ToolOutcome, Class> {
        let mut outcome = match (
            name,
            serde_json::from_slice(bytes).map_err(|_| Class::fault())?,
        ) {
            (SEARCH, Response::Matches { patterns }) if patterns.len() <= RESULTS => {
                let mut refs = vec![];
                let mut positions = vec![];
                let mut fields = vec![];
                for (i, pattern) in patterns.into_iter().enumerate() {
                    if pattern.id.is_empty() || pattern.id.len() > 256 || pattern.title.len() > 1024
                    {
                        return Err(Class::fault());
                    }
                    refs.push(Referent {
                        identity: format!("{}{}", self.prefix, pattern.id),
                        kind: PATTERN.into(),
                        space: None,
                        label: None,
                        shape: "Indexed pattern".into(),
                    });
                    positions.push(FieldReferent {
                        pointer: format!("/patterns/{i}/pattern"),
                        referent: i as u32,
                    });
                    fields.push(json!({"pattern":null, "title":pattern.title}));
                }
                let mut result = success(json!({"patterns":fields}));
                result.referents = refs;
                result.view.as_mut().unwrap().field_referents = positions;
                result
            }
            (SOURCE, Response::Source { source }) => success(json!({"quoted":source})),
            (FEEDBACK, Response::Feedback { recorded: true }) => success(json!({"recorded":true})),
            _ => return Err(Class::fault()),
        };
        if serde_json::to_vec(&outcome.view)
            .map_err(|_| Class::fault())?
            .len() as u64
            > VIEW_BYTES
        {
            return Err(Class::fault());
        }
        outcome.raw = Some(Content::Inline(
            serde_json::from_slice(bytes).map_err(|_| Class::fault())?,
        ));
        outcome.origin = Some(StatedOrigin {
            origin: IngestSource::UrlFetch {
                url: self.url.to_string(),
                final_url: self.url.to_string(),
            },
            authenticated: None,
            received_at: OffsetDateTime::now_utc()
                .format(&Rfc3339)
                .map_err(|_| Class::fault())?,
            value_digest: Digest::of(bytes),
        });
        Ok(outcome)
    }
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Response {
    Matches { patterns: Vec<Pattern> },
    Source { source: String },
    Feedback { recorded: bool },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pattern {
    id: String,
    title: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_configured_service_cannot_include_credentials_or_send_cleartext_off_host() {
        for url in [
            "http://example.org/index",
            "https://user@example.org/index",
            "https://example.org/index?key=k",
            "https://example.org/index#fragment",
            "http://127.0.0.1:0/index",
        ] {
            assert!(endpoint(url).is_err(), "{url}");
        }
    }

    #[test]
    fn source_that_exceeds_the_view_bound_after_json_escaping_is_refused() {
        let index = Index {
            url: endpoint("https://example.org/index").unwrap(),
            key: SigningKey::from_seed(&[9; 32]),
            prefix: "example".into(),
        };
        let source = json!({"source":"\n".repeat(VIEW_BYTES as usize/2)});
        assert!(index.decode(SOURCE, source.to_string().as_bytes()).is_err());
    }
}
