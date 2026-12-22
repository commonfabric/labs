//! One POST per index call. The signature covers the service, exact body,
//! operation and call identifier. Redirects and retries are never followed.

use std::{
    io::Read,
    net::{IpAddr, SocketAddr},
    path::Path,
    sync::Arc,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use commonfabric_core_identity::SigningKey;
use harness_loop::{Call, Fault};
use harness_records::*;
use http_body_util::{BodyExt, Full, Limited};
use hyper::{Request, Uri, body::Bytes, client::conn::http1};
use hyper_util::rt::TokioIo;
use serde::Deserialize;
use serde_json::json;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::{TcpStream, lookup_host},
};
use tokio_rustls::{
    TlsConnector,
    rustls::{ClientConfig, RootCertStore, client::Resumption, pki_types::ServerName},
};
use zeroize::Zeroizing;

use super::{FEEDBACK, PATTERN, RESULTS, SEARCH, SOURCE, VIEW_BYTES, config, success};

const RESPONSE_BYTES: usize = 256 * 1024;

pub(super) struct Endpoint {
    pub(super) url: Uri,
    open_internet: bool,
}

/// Only an explicitly configured tool endpoint may use HTTP on loopback.
pub(super) fn endpoint(text: &str, destination: Option<&Destination>) -> Result<Endpoint, Fault> {
    let invalid = || config("Expected an HTTPS index URL or a loopback HTTP tool endpoint.");
    let open_internet = match destination {
        Some(Destination::OpenInternet {}) => true,
        Some(Destination::ToolEndpoint {}) => false,
        _ => {
            return Err(config(
                "The index requires a tool endpoint or internet destination.",
            ));
        }
    };
    let url: Uri = text.parse().map_err(|_| invalid())?;
    let host = url.host().ok_or_else(invalid)?;
    if !commonfabric_core_kernel::valid_fetch_url(text) || url.query().is_some() {
        return Err(invalid());
    }
    if url.scheme_str() == Some("http") && (open_internet || !matches!(host, "127.0.0.1" | "[::1]"))
    {
        return Err(invalid());
    }
    if open_internet
        && (host
            .rsplit('.')
            .next()
            .is_some_and(|s| s.eq_ignore_ascii_case("localhost"))
            || host.parse::<IpAddr>().is_ok_and(|ip| !public(ip)))
    {
        return Err(invalid());
    }
    Ok(Endpoint { url, open_internet })
}

/// Allows public unicast addresses only. The IPv6 range also excludes
/// transition mechanisms, including IPv4-mapped addresses.
fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            !(ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_documentation()
                // Azure's platform virtual address.
                || ip.octets() == [168, 63, 129, 16]
                || matches!(
                    ip.octets(),
                    [0 | 224.., ..]
                        | [100, 64..=127, ..]
                        | [192, 0, 0, _]
                        | [192, 88, 99, _]
                        | [198, 18 | 19, ..]
                ))
        }
        IpAddr::V6(ip) => {
            let [a, b, ..] = ip.segments();
            (0x2000..=0x3fff).contains(&a)
                && !matches!(
                    (a, b),
                    (0x2001, 0..=0x1ff | 0xdb8) | (0x2002, _) | (0x3fff, 0..=0xfff)
                )
        }
    }
}

/// Rejects a mixed answer before any connection attempt.
fn checked_address(addresses: &[SocketAddr], open_internet: bool) -> Result<SocketAddr, Class> {
    if open_internet && addresses.iter().any(|addr| !public(addr.ip())) {
        return Err(Class::authority());
    }
    addresses.first().copied().ok_or_else(Class::fault)
}

/// Accepts the agent seed in the same raw or hex form as Fabric.
fn signer(path: &Path) -> Option<SigningKey> {
    let mut bytes = Zeroizing::new(Vec::with_capacity(67));
    let file = super::corpus::identity_file(path).ok()?;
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
    open_internet: bool,
    tls: Option<TlsConnector>,
    key: SigningKey,
    prefix: String,
}

pub(super) trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

impl Index {
    pub(super) fn open(endpoint: &Endpoint, identity: &Path) -> Result<Self, Fault> {
        let url = endpoint.url.clone();
        let key = signer(identity).ok_or_else(|| config("Cannot read the agent signing key."))?;
        let prefix = format!(
            "pattern:{}:",
            Digest::of(format!("{}\n{}", url, key.did()).as_bytes()).as_str()
        );
        let tls = (url.scheme_str() == Some("https"))
            .then(Self::connector)
            .transpose()?;
        Ok(Self {
            url,
            open_internet: endpoint.open_internet,
            tls,
            key,
            prefix,
        })
    }

    fn connector() -> Result<TlsConnector, Fault> {
        let roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let mut client = ClientConfig::builder_with_provider(Arc::new(
            tokio_rustls::rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .map_err(|_| config("Cannot configure index TLS."))?
        .with_root_certificates(roots)
        .with_no_client_auth();
        client.resumption = Resumption::disabled();
        Ok(TlsConnector::from(Arc::new(client)))
    }

    pub(super) async fn connect(&self) -> Result<Box<dyn Stream>, Class> {
        let host = self.url.host().unwrap().trim_matches(['[', ']']);
        let port = self
            .url
            .port_u16()
            .unwrap_or(if self.tls.is_some() { 443 } else { 80 });
        let addresses = match host.parse::<IpAddr>() {
            Ok(ip) => vec![SocketAddr::new(ip, port)],
            Err(_) => {
                // An absolute name avoids the resolver's local search suffixes.
                let name = if self.open_internet {
                    format!("{host}.")
                } else {
                    host.to_owned()
                };
                lookup_host((name.as_str(), port))
                    .await
                    .map_err(|_| Class::fault())?
                    .collect()
            }
        };
        let address = checked_address(&addresses, self.open_internet)?;
        let tcp = TcpStream::connect(address)
            .await
            .map_err(|_| Class::fault())?;
        let Some(tls) = &self.tls else {
            return Ok(Box::new(tcp));
        };
        let name = ServerName::try_from(host.to_owned()).map_err(|_| Class::configuration())?;
        let stream = tls.connect(name, tcp).await.map_err(|_| Class::fault())?;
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
        let proof = self
            .key
            .try_sign_hybrid(&payload)
            .map_err(|_| Class::fault())?;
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
        // The corpus is the deployment's own, so it carries no web page's
        // caveats. CFC has no ingest kind for a deployment's own service, so
        // the receipt names a URL fetch.
        outcome.origin = Some(StatedOrigin {
            origin: IngestSource::UrlFetch {
                url: self.url.to_string(),
                redirects: vec![],
                anonymous: false,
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
    fn the_index_connection_offers_hybrid_post_quantum_key_exchange_first() {
        let connector = Index::connector().unwrap();
        assert_eq!(
            connector.config().crypto_provider().kx_groups[0].name(),
            tokio_rustls::rustls::NamedGroup::X25519MLKEM768
        );
    }

    #[test]
    fn the_configured_service_cannot_include_credentials_or_send_cleartext_off_host() {
        for url in [
            "http://example.org/index",
            "https://user@example.org/index",
            "https://example.org/index?key=k",
            "https://example.org/index#fragment",
            "http://127.0.0.1:0/index",
            "http://[::1]extra:80/index",
            "http://[::2]:80/index",
        ] {
            assert!(
                endpoint(url, Some(&Destination::ToolEndpoint {})).is_err(),
                "{url}"
            );
        }
    }

    #[test]
    fn endpoints_require_ingest_hostnames() {
        for url in [
            "https://foo_bar/index",
            "https://example.org./index",
            "https://-bad/index",
        ] {
            assert!(
                endpoint(url, Some(&Destination::ToolEndpoint {})).is_err(),
                "{url}"
            );
        }
    }

    #[test]
    fn a_single_nonpublic_dns_answer_blocks_the_whole_dial() {
        let first = "8.8.8.8:443".parse().unwrap();
        let other = "[2606:4700:4700::1111]:443".parse().unwrap();
        assert_eq!(checked_address(&[first, other], true), Ok(first));
        assert!(checked_address(&[], true).is_err());
        for ip in [
            "0.0.0.0",
            "10.1.2.3",
            "100.64.0.1",
            "127.0.0.1",
            "169.254.169.254",
            "168.63.129.16",
            "172.16.0.1",
            "192.0.0.1",
            "192.0.2.1",
            "192.88.99.1",
            "192.168.0.1",
            "198.18.0.1",
            "198.51.100.1",
            "203.0.113.1",
            "224.0.0.1",
            "240.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "fc00::1",
            "fe80::1",
            "ff02::1",
            "::ffff:10.0.0.1",
            "2001:db8::1",
            "2002::1",
            "3fff::1",
        ] {
            let address = SocketAddr::new(ip.parse().unwrap(), 443);
            assert_eq!(
                checked_address(&[first, address], true),
                Err(Class::authority()),
                "{ip}"
            );
        }
    }

    #[test]
    fn a_signing_key_cannot_be_reached_through_links() {
        use std::{fs, os::unix::fs::symlink};
        let dir = harness_kit::temp::TempDir::new("signer").unwrap();
        let key = dir.path().join("key");
        fs::write(&key, [7; 32]).unwrap();
        symlink(&key, dir.path().join("link")).unwrap();
        symlink(dir.path(), dir.path().join("alias")).unwrap();
        assert!(signer(&key).is_some());
        assert!(signer(&dir.path().join("link")).is_none());
        assert!(signer(&dir.path().join("alias/key")).is_none());
    }

    #[test]
    fn source_that_exceeds_the_view_bound_after_json_escaping_is_refused() {
        let index = Index {
            url: "https://example.org/index".parse().unwrap(),
            open_internet: true,
            tls: Some(Index::connector().unwrap()),
            key: SigningKey::from_seed(&[9; 32]),
            prefix: "example".into(),
        };
        let source = json!({"source":"\n".repeat(VIEW_BYTES as usize/2)});
        assert!(index.decode(SOURCE, source.to_string().as_bytes()).is_err());
    }
}
