//! Anonymous, bounded GETs. A request carries no cookie, credential, referrer
//! or body. The host connects only to a public address it has checked, at the
//! address asked for and at every redirect (§5.6.1). The exception is a service
//! on this machine that an operator's settings name ([`Reach::Loopback`]).

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

mod http;
mod network;

use std::sync::Arc;

use fluent_uri::{Uri, UriRef};

pub use network::{Hold, Internet, Network, Reply};

/// The most redirects that one request follows.
pub const REDIRECTS: usize = 5;

/// Why a request returned no body.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// The address is malformed, or an address of its host is not public.
    Blocked,
    /// The reply is of a type the caller does not accept.
    Type,
    /// The reply is larger than the caller allows.
    Size,
    /// The chain of redirects is too long.
    Redirect,
    /// The host did not resolve, connect or send a whole reply.
    Network,
}

/// One complete reply.
#[derive(Debug)]
pub struct Body {
    /// The address that sent this reply, after any redirects.
    pub url: String,
    pub status: u16,
    /// The declared media type, in lower case and with no parameters. It is
    /// empty if the reply declares none.
    pub media: String,
    pub bytes: Vec<u8>,
}

/// Returns a socket address of `host` for a caller that connects to it.
/// Refuses the entire set if any answer is private or on a local interface.
pub async fn public_address(host: &str, port: u16) -> Option<std::net::SocketAddr> {
    network::checked(&Internet, host, port, Arc::new(()))
        .await
        .ok()
}

/// What a caller sends beside the address, and which replies it reads.
pub struct Rules {
    /// The `User-Agent` header. It must be equal for every person.
    pub agent: Option<&'static str>,
    /// The most bytes of a reply.
    pub max: usize,
    /// Decides from the status and the declared media type, before the body is
    /// read, whether the caller reads a reply.
    pub accepts: fn(u16, &str) -> Result<(), Error>,
    /// Released when the request and its lookups have ended.
    pub hold: Hold,
}

/// Reads the reply of `url`, or of the address it redirects to.
pub async fn get(network: &dyn Network, url: &str, rules: &Rules) -> Result<Body, Error> {
    let mut current = url.to_owned();
    for _ in 0..=REDIRECTS {
        match http::get(network, &current, rules).await? {
            http::Reply::Redirect(location) => {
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
                bytes,
            } => {
                return Ok(Body {
                    url: current,
                    status,
                    media,
                    bytes,
                });
            }
        }
    }
    Err(Error::Redirect)
}

/// Where an address from an operator's settings may lead.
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

/// Reads an address that an operator's settings name. It follows no redirect,
/// and returns the status, with the body where the status is 200. `agent` must
/// be equal for every person. The caller bounds the time by dropping the
/// future.
pub async fn read(
    url: &str,
    agent: &'static str,
    accept: &'static str,
    max: usize,
    reach: Reach,
) -> Result<(u16, Vec<u8>), Error> {
    if !reach.admits(url) {
        return Err(Error::Blocked);
    }
    http::read(&Internet, url, agent, accept, max, reach).await
}

/// The bytes of a picture and the media type of their format.
#[derive(Debug)]
pub struct Picture {
    pub media: &'static str,
    pub bytes: Vec<u8>,
}

/// Names the format of a picture from its first bytes. An SVG document can hold
/// script and text, so it is not a picture here (§18.3.4).
fn picture_media(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some("image/gif"),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some("image/webp"),
        _ => None,
    }
}

/// Reads a picture of at most `max` bytes. The bytes decide whether a reply is
/// one, and the type that the reply declares does not (§18.3.4).
pub async fn picture(
    network: &dyn Network,
    url: &str,
    max: usize,
    hold: Hold,
) -> Result<Picture, Error> {
    let rules = Rules {
        // Some hosts refuse a request that names no agent.
        agent: Some("Common-Fabric"),
        max,
        accepts: |status, _| {
            if (200..300).contains(&status) {
                Ok(())
            } else {
                Err(Error::Network)
            }
        },
        hold,
    };
    let body = get(network, url, &rules).await?;
    Ok(Picture {
        media: picture_media(&body.bytes).ok_or(Error::Type)?,
        bytes: body.bytes,
    })
}

#[cfg(test)]
mod tests;
