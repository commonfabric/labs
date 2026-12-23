//! One anonymous GET. The checked socket carries the original host's TLS
//! identity and Host header. Dropping the future drops the connection.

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

use crate::{
    Error,
    network::{self, Network},
};

pub(crate) enum Reply {
    Redirect(String),
    Body {
        status: u16,
        media: String,
        text: String,
    },
    /// A successful reply to a request for a picture.
    Picture {
        media: &'static str,
        bytes: Vec<u8>,
    },
    /// An unsuccessful reply to a request for a picture, with its body,
    /// which is not saved.
    Failed {
        status: u16,
        bytes: Vec<u8>,
    },
}

/// What a request asks for: text to show the model, or a picture to save.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Want {
    Text,
    Picture,
}

/// The picture format `bytes` hold, by their leading bytes, whatever type
/// the reply declared. SVG is not a picture format here, since an SVG
/// document can hold script and text.
pub(crate) fn picture_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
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

async fn exchange(
    io: impl AsyncRead + AsyncWrite + Unpin + 'static,
    uri: &Uri,
    max: usize,
    want: Want,
) -> Result<Reply, Error> {
    let mut request = Request::get(uri.path_and_query().map_or("/", |p| p.as_str()))
        .header(
            header::HOST,
            uri.authority().ok_or(Error::Blocked)?.as_str(),
        )
        .header(header::ACCEPT_ENCODING, "identity");
    if want == Want::Picture {
        request = request.header(
            header::ACCEPT,
            "image/png, image/jpeg, image/gif, image/webp",
        );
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
        let headers = response.headers();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            return Ok(Reply::Redirect(
                single(headers, header::LOCATION)?.to_owned(),
            ));
        }
        let media = match want {
            // The bytes, not the declared type, decide whether a reply is a
            // picture.
            Want::Picture => String::new(),
            Want::Text => single(headers, header::CONTENT_TYPE)?
                .split(';')
                .next()
                .unwrap()
                .trim()
                .to_ascii_lowercase(),
        };
        if (want == Want::Text
            && !(matches!(
                media.as_str(),
                "text/plain"
                    | "text/html"
                    | "text/markdown"
                    | "application/xhtml+xml"
                    | "application/json"
            ) || json_media(&media)))
            || (headers.contains_key(header::CONTENT_ENCODING)
                && !single(headers, header::CONTENT_ENCODING)?.eq_ignore_ascii_case("identity"))
        {
            return Err(Error::Type);
        }
        if headers.contains_key(header::CONTENT_LENGTH)
            && single(headers, header::CONTENT_LENGTH)?
                .parse::<usize>()
                .map_err(|_| Error::Size)?
                > max
        {
            return Err(Error::Size);
        }
        let mut body = response.into_body();
        let mut bytes = Vec::new();
        while let Some(frame) = body.frame().await {
            if let Ok(chunk) = frame.map_err(|_| Error::Network)?.into_data() {
                if chunk.len() > max - bytes.len() {
                    return Err(Error::Size);
                }
                bytes.extend_from_slice(&chunk);
            }
        }
        if want == Want::Picture && !(200..300).contains(&status) {
            return Ok(Reply::Failed { status, bytes });
        }
        if want == Want::Picture {
            return Ok(Reply::Picture {
                media: picture_type(&bytes).ok_or(Error::Type)?,
                bytes,
            });
        }
        let text = String::from_utf8(bytes).map_err(|_| Error::Type)?;
        if text.contains('\0') {
            return Err(Error::Type);
        }
        Ok(Reply::Body {
            status,
            media,
            text,
        })
    };
    tokio::pin!(read);
    tokio::select! {
        result = &mut read => result,
        _ = connection => read.await,
    }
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

pub(crate) async fn get(
    network: &impl Network,
    url: &str,
    max: usize,
    want: Want,
) -> Result<Reply, Error> {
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
    let address = network::checked(network, &host, port).await?;
    let stream = network.connect(address).await?;
    if tls {
        let server = ServerName::try_from(host).map_err(|_| Error::Blocked)?;
        let io = TlsConnector::from(tls_config()?)
            .connect(server, stream)
            .await
            .map_err(|_| Error::Network)?;
        exchange(io, &uri, max, want).await
    } else {
        exchange(stream, &uri, max, want).await
    }
}

#[test]
fn a_picture_is_known_by_its_leading_bytes() {
    let webp = b"RIFF\x10\0\0\0WEBPVP8 ";
    for (bytes, media) in [
        (&b"\x89PNG\r\n\x1a\nrest"[..], Some("image/png")),
        (&[0xff, 0xd8, 0xff, 0xe0][..], Some("image/jpeg")),
        (b"GIF87a..", Some("image/gif")),
        (b"GIF89a..", Some("image/gif")),
        (webp, Some("image/webp")),
        (b"RIFF\x10\0\0\0WAVEfmt ", None),
        (b"RIFFWEBP", None),
        (b"<svg xmlns='http://www.w3.org/2000/svg'/>", None),
        (b"\x89PNG", None),
        (b"", None),
    ] {
        assert_eq!(picture_type(bytes), media, "{bytes:?}");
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
