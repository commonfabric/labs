//! One anonymous GET. The checked socket carries the original host's TLS
//! identity and Host header. Dropping the future drops the connection.
//! `get` is the fetch of a page for a model, which admits text alone.
//! `read` is a provider's own request to an address its settings name.

use std::sync::{Arc, OnceLock};

use http_body_util::{BodyExt, Empty};
use hyper::{
    Request, Uri,
    body::Bytes,
    client::conn::http1,
    header::{self, HeaderMap, HeaderName},
};
use hyper_util::rt::TokioIo;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_rustls::{
    TlsConnector,
    rustls::{ClientConfig, RootCertStore, client::Resumption, pki_types::ServerName},
};

use crate::{Error, network::Network};

pub(crate) enum Reply {
    Redirect(String),
    Body {
        status: u16,
        media: String,
        text: String,
    },
}

fn json_media(media: &str) -> bool {
    media
        .strip_prefix("application/")
        .and_then(|s| s.strip_suffix("+json"))
        .is_some_and(|s| {
            (1..=120).contains(&s.len())
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"!#$&^_.+-".contains(&c))
        })
}

fn single(headers: &HeaderMap, key: HeaderName) -> Result<&str, Error> {
    let mut values = headers.get_all(key).iter();
    let value = values
        .next()
        .ok_or(Error::Type)?
        .to_str()
        .map_err(|_| Error::Type)?;
    if values.next().is_some() {
        return Err(Error::Type);
    }
    Ok(value)
}

/// A response whose head `admit` accepted, with its bounded body.
struct Received {
    status: u16,
    headers: HeaderMap,
    bytes: Vec<u8>,
}

/// Whether the content arrives as it was sent, with no encoding to undo.
fn plain(headers: &HeaderMap) -> Result<bool, Error> {
    Ok(!headers.contains_key(header::CONTENT_ENCODING)
        || single(headers, header::CONTENT_ENCODING)?.eq_ignore_ascii_case("identity"))
}

/// Sends one request. `admit` reads the head of the response before any of
/// the body, and says whether to read the body at all.
async fn exchange(
    io: impl AsyncRead + AsyncWrite + Unpin + 'static,
    uri: &Uri,
    extra: &[(HeaderName, &'static str)],
    max: usize,
    admit: impl Fn(u16, &HeaderMap) -> Result<bool, Error>,
) -> Result<Received, Error> {
    let mut request = Request::get(uri.path_and_query().map_or("/", |p| p.as_str()))
        .header(
            header::HOST,
            uri.authority().ok_or(Error::Blocked)?.as_str(),
        )
        .header(header::ACCEPT_ENCODING, "identity");
    for (name, value) in extra {
        request = request.header(name, *value);
    }
    let request = request
        .body(Empty::<Bytes>::new())
        .map_err(|_| Error::Blocked)?;
    let (mut sender, connection) = http1::Builder::new()
        .max_buf_size(65536)
        .handshake(TokioIo::new(io))
        .await
        .map_err(|_| Error::Network)?;
    let read = async {
        let response = sender
            .send_request(request)
            .await
            .map_err(|_| Error::Network)?;
        let status = response.status().as_u16();
        let headers = response.headers().clone();
        let mut bytes = Vec::new();
        if !admit(status, &headers)? {
            return Ok(Received {
                status,
                headers,
                bytes,
            });
        }
        if headers.contains_key(header::CONTENT_LENGTH)
            && single(&headers, header::CONTENT_LENGTH)?
                .parse::<usize>()
                .map_err(|_| Error::Size)?
                > max
        {
            return Err(Error::Size);
        }
        let mut body = response.into_body();
        while let Some(frame) = body.frame().await {
            if let Ok(chunk) = frame.map_err(|_| Error::Network)?.into_data() {
                if chunk.len() > max - bytes.len() {
                    return Err(Error::Size);
                }
                bytes.extend_from_slice(&chunk);
            }
        }
        Ok(Received {
            status,
            headers,
            bytes,
        })
    };
    tokio::pin!(read);
    tokio::select! {
        result = &mut read => result,
        _ = connection => read.await,
    }
}

fn redirects(status: u16) -> bool {
    matches!(status, 301 | 302 | 303 | 307 | 308)
}

fn media(headers: &HeaderMap) -> Result<String, Error> {
    Ok(single(headers, header::CONTENT_TYPE)?
        .split(';')
        .next()
        .unwrap()
        .trim()
        .to_ascii_lowercase())
}

/// Whether a response holds text a model may be shown.
fn textual(headers: &HeaderMap) -> Result<bool, Error> {
    let media = media(headers)?;
    Ok((matches!(
        media.as_str(),
        "text/plain" | "text/html" | "text/markdown" | "application/xhtml+xml" | "application/json"
    ) || json_media(&media))
        && plain(headers)?)
}

/// Returns the TLS configuration shared by anonymous HTTPS requests.
fn tls_config() -> Result<Arc<ClientConfig>, Error> {
    static CONFIG: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    if let Some(config) = CONFIG.get() {
        return Ok(config.clone());
    }
    let builder = ClientConfig::builder_with_provider(Arc::new(
        tokio_rustls::rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|_| Error::Network)?;
    let config = CONFIG.get_or_init(|| {
        let roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let mut config = builder.with_root_certificates(roots).with_no_client_auth();
        // Each anonymous request starts a fresh session, even for the same host.
        config.resumption = Resumption::disabled();
        Arc::new(config)
    });
    Ok(config.clone())
}

pub(crate) async fn get(network: &impl Network, url: &str, max: usize) -> Result<Reply, Error> {
    let received = request(network, url, &[], max, |status, headers| {
        if redirects(status) {
            return Ok(false);
        }
        textual(headers)?.then_some(true).ok_or(Error::Type)
    })
    .await?;
    if redirects(received.status) {
        return Ok(Reply::Redirect(
            single(&received.headers, header::LOCATION)?.to_owned(),
        ));
    }
    let text = String::from_utf8(received.bytes).map_err(|_| Error::Type)?;
    if text.contains('\0') {
        return Err(Error::Type);
    }
    Ok(Reply::Body {
        status: received.status,
        media: media(&received.headers)?,
        text,
    })
}

/// Reads `url` for a provider whose settings name its host. A redirect is a
/// response like any other and is never followed. Only a status of 200 has a
/// body here, since an error's body may be larger than `max` and would hide
/// the status. The bytes are returned as they arrived.
pub(crate) async fn read(
    network: &impl Network,
    url: &str,
    accept: &'static str,
    max: usize,
) -> Result<(u16, Vec<u8>), Error> {
    let extra = [
        (header::ACCEPT, accept),
        // Some public APIs refuse a request that names no client.
        (header::USER_AGENT, "cf-harness"),
    ];
    let received = request(network, url, &extra, max, |status, headers| {
        if status != 200 {
            return Ok(false);
        }
        plain(headers)?.then_some(true).ok_or(Error::Type)
    })
    .await?;
    Ok((received.status, received.bytes))
}

async fn request(
    network: &impl Network,
    url: &str,
    extra: &[(HeaderName, &'static str)],
    max: usize,
    admit: impl Fn(u16, &HeaderMap) -> Result<bool, Error>,
) -> Result<Received, Error> {
    let uri: Uri = url.parse().map_err(|_| Error::Blocked)?;
    let tls = match uri.scheme_str() {
        Some("https") => true,
        Some("http") => false,
        _ => return Err(Error::Blocked),
    };
    let authority = uri.authority().ok_or(Error::Blocked)?;
    let host = authority.host().to_ascii_lowercase();
    // Use the kernel's URL ingest vocabulary. IPv6 is reached through AAAA
    // records. Literal addresses must be unambiguous dotted decimal.
    if url.len() > 8192
        || url.contains(['#', '\\'])
        || authority.as_str().contains('@')
        || (authority.as_str() != authority.host() && !matches!(authority.port_u16(), Some(1..)))
        || host.len() > 253
        || !host.contains('.')
        || host.ends_with(".localhost")
        || host.ends_with(".internal")
        || host.ends_with(".local")
        || (host.parse::<std::net::Ipv4Addr>().is_err()
            && (!host.ends_with(|c: char| c.is_ascii_alphabetic())
                || host.split('.').any(|p| {
                    p.is_empty()
                        || p.len() > 63
                        || p.starts_with('-')
                        || p.ends_with('-')
                        || !p.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
                })))
    {
        return Err(Error::Blocked);
    }
    let port = authority.port_u16().unwrap_or(if tls { 443 } else { 80 });
    let address = network.address(&host, port).await?;
    let stream = network.connect(address).await?;
    if tls {
        let server = ServerName::try_from(host).map_err(|_| Error::Blocked)?;
        let io = TlsConnector::from(tls_config()?)
            .connect(server, stream)
            .await
            .map_err(|_| Error::Network)?;
        exchange(io, &uri, extra, max, admit).await
    } else {
        exchange(stream, &uri, extra, max, admit).await
    }
}

#[test]
fn https_requests_share_the_tls_configuration() {
    assert!(Arc::ptr_eq(&tls_config().unwrap(), &tls_config().unwrap()));
}

#[test]
fn anonymous_requests_offer_hybrid_post_quantum_key_exchange_first() {
    assert_eq!(
        tls_config().unwrap().crypto_provider().kx_groups[0].name(),
        tokio_rustls::rustls::NamedGroup::X25519MLKEM768
    );
}
