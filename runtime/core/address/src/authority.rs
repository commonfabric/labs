//! RFC 3986 authority without user information and with an implicit TLS port.

use std::{fmt, net::Ipv6Addr};

use percent_encoding::{AsciiSet, utf8_percent_encode};

use crate::{ESCAPE, NotAddress, decode};

const SUB_DELIMS: &str = "!$&'()*+,;=";
const HOST_ESCAPE: &AsciiSet = &ESCAPE
    .remove(b'!')
    .remove(b'$')
    .remove(b'&')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')')
    .remove(b'*')
    .remove(b'+')
    .remove(b',')
    .remove(b';')
    .remove(b'=');

/// Canonical deployment location, with brackets retained on IP literals.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Authority {
    host: String,
    port: Option<u16>,
}

impl Authority {
    /// Validates a deployment location and normalizes its host and TLS port.
    pub fn new(host: &str, port: Option<u16>) -> Result<Self, NotAddress> {
        if host.is_empty() || port == Some(0) {
            return Err(NotAddress);
        }
        let host = if let Some(ip) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
            ip_literal(ip)?
        } else {
            let name = decode(host, SUB_DELIMS)?.to_ascii_lowercase();
            utf8_percent_encode(&name, HOST_ESCAPE).to_string()
        };
        Ok(Self {
            host,
            port: port.filter(|&p| p != 443),
        })
    }

    /// Returns the canonical registered name or bracketed IP literal.
    pub fn host(&self) -> &str {
        &self.host
    }

    /// Returns the nondefault port, if present.
    pub fn port(&self) -> Option<u16> {
        self.port
    }

    pub(super) fn parse(text: &str) -> Result<Self, NotAddress> {
        if text.ends_with(']') {
            return Self::new(text, None);
        }
        let Some((host, digits)) = text.rsplit_once(':') else {
            return Self::new(text, None);
        };
        if !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err(NotAddress);
        }
        let port = digits.parse().map_err(|_| NotAddress)?;
        Self::new(host, Some(port))
    }
}

impl fmt::Display for Authority {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.host)?;
        if let Some(port) = self.port {
            write!(f, ":{port}")?;
        }
        Ok(())
    }
}

fn ip_literal(text: &str) -> Result<String, NotAddress> {
    if let Some(future) = text.strip_prefix(['v', 'V']) {
        let (version, body) = future.split_once('.').ok_or(NotAddress)?;
        if version.is_empty()
            || !version.bytes().all(|b| b.is_ascii_hexdigit())
            || body.is_empty()
            || body.contains('%')
        {
            return Err(NotAddress);
        }
        decode(body, "!$&'()*+,;=:")?;
        return Ok(format!("[{}]", text.to_ascii_lowercase()));
    }
    let ip = text.parse::<Ipv6Addr>().map_err(|_| NotAddress)?;
    // Use hexadecimal for IPv4-mapped addresses in both clients.
    if ip.to_ipv4_mapped().is_some() {
        let words = ip.segments();
        return Ok(format!("[::ffff:{:x}:{:x}]", words[6], words[7]));
    }
    Ok(format!("[{ip}]"))
}
