//! Deployment signing key, challenge budget, and the browser origins a
//! deployment admits besides its own.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::{Ipv4Addr, Ipv6Addr},
    sync::Arc,
    time::{Duration, Instant},
};

use crate::{
    directory::remote::RemoteView,
    lifecycle::{Deployment, SessionConfig, Sessions},
};
use axum::http::uri::Authority;
use commonfabric_core_identity::{MlDsa65Did, SigningKey};
use tokio::sync::Semaphore;

/// WebSocket subprotocol for the binary handshake and all later frames.
pub use commonfabric_core_protocol::lifecycle::PROTOCOL;

/// One signed deployment. The session proves identity and each space
/// resolves access independently through its current member relation.
pub struct Auth {
    pub(crate) dev_origins: BTreeMap<String, Authority>,
    /// Pages on these origins reach the server directly from another origin.
    host_origins: BTreeSet<String>,
    host_tailnet: Option<String>,
    pub(crate) deployment: Deployment,
    pub(crate) dev_reload: bool,
    /// Routers reach the deployment here, besides the session socket.
    pub(crate) interconnect: Option<crate::interconnect::Interconnect>,
    /// Other servers read the deployment's spaces here.
    pub(crate) peer_source: Option<crate::peer_protocol::PeerSource>,
    /// Reads the spaces of other servers.
    pub(crate) remote_view: Option<Arc<dyn RemoteView>>,
    pending: Semaphore,
    lifetime: Duration,
}

impl Auth {
    pub fn new(key: SigningKey, config: SessionConfig) -> crate::HostResult<Self> {
        Ok(Self {
            dev_origins: BTreeMap::new(),
            host_origins: BTreeSet::new(),
            host_tailnet: None,
            deployment: Deployment::new(key, config)?,
            dev_reload: false,
            interconnect: None,
            peer_source: None,
            remote_view: None,
            pending: Semaphore::new(1024),
            lifetime: Duration::from_secs(30),
        })
    }

    /// Advertises the signed identities of the deployment's published system patterns.
    pub fn with_system_patterns(mut self) -> Self {
        self.deployment.system_patterns = true;
        self
    }

    /// Accepts routers on `interconnect` while the server runs, serving
    /// each stream as a session its router authenticated.
    pub fn with_interconnect(mut self, interconnect: crate::interconnect::Interconnect) -> Self {
        self.interconnect = Some(interconnect);
        self
    }

    /// Serves the peer streams that `source`'s acceptor receives while the
    /// server runs. The directory needs a gate, which names the epoch of each
    /// space.
    pub fn with_peer_source(mut self, source: crate::peer_protocol::PeerSource) -> Self {
        self.peer_source = Some(source);
        self
    }

    /// Reads the spaces that this server's gate has no view of from `view`,
    /// such as a [`crate::peer_protocol::consumer::RemoteExports`]. The
    /// directory needs a gate.
    pub fn with_remote_view(mut self, view: Arc<dyn RemoteView>) -> Self {
        self.remote_view = Some(view);
        self
    }

    pub fn with_challenge_limits(mut self, lifetime: Duration, slots: usize) -> Self {
        self.lifetime = lifetime;
        self.pending = Semaphore::new(slots);
        self
    }

    pub fn identity(&self) -> &str {
        self.deployment.key.did().as_str()
    }

    pub fn sessions(&self) -> Sessions {
        self.deployment.sessions.clone()
    }

    /// Loads a private deployment seed before binding a listener.
    pub(crate) fn from_file(
        file: &std::path::Path,
        static_dir: &std::path::Path,
        config: SessionConfig,
    ) -> crate::HostResult<Self> {
        let path = std::fs::canonicalize(file)?;
        if path.starts_with(static_dir) {
            return Err("Deployment seed must be outside the static asset tree".into());
        }
        let seed: [u8; 32] = std::fs::read(path)?
            .try_into()
            .map_err(|_| "Expected a 32-byte deployment seed")?;
        Self::new(SigningKey::from_seed(&seed), config)
    }

    /// Adds exact browser origins for loopback-proxied development sessions.
    pub fn with_dev_origins(mut self, origins: Vec<String>) -> crate::HostResult<Self> {
        for (index, origin) in origins.into_iter().enumerate() {
            let authority = dev_authority(&origin).ok_or_else(|| {
                format!(
                    "Invalid development origin #{} in dev_origins or --dev-origin. \
                     Expected http://host or https://host with an optional port and \
                     no wildcard, credentials, path, query or fragment",
                    index + 1
                )
            })?;
            if self.overlaps_host_origin(&origin, &authority) {
                return Err(
                    format!("Development origin #{} is also a host origin", index + 1).into(),
                );
            }
            self.dev_origins.insert(origin, authority);
        }
        Ok(self)
    }

    /// Host pages use the same origin policy for HTTP and the session socket.
    pub(crate) fn admits_host_origin(&self, origin: &str) -> bool {
        self.host_origins.contains(origin)
            || tailnet_machine(origin)
                .is_some_and(|tailnet| self.host_tailnet.as_deref() == Some(tailnet))
    }

    // Compare configuration as browsers send it, in either registration order.
    fn overlaps_host_origin(&self, origin: &str, authority: &Authority) -> bool {
        browser_origin(origin, authority).is_some_and(|name| self.admits_host_origin(&name))
    }

    /// Adds exact browser origins or all HTTPS machine names in a single named tailnet.
    pub fn with_host_origins(mut self, origins: Vec<String>) -> crate::HostResult<Self> {
        for (index, origin) in origins.into_iter().enumerate() {
            let number = index + 1;
            if let Some(tailnet) = origin
                .strip_prefix("https://*.")
                .and_then(|name| name.strip_suffix(".ts.net"))
                .filter(|name| canonical_label(name))
            {
                if self
                    .host_tailnet
                    .as_deref()
                    .is_some_and(|name| name != tailnet)
                {
                    return Err(format!("Invalid host origin #{number} in host_origins. Only one tailnet wildcard is allowed").into());
                }
                self.host_tailnet = Some(tailnet.to_owned());
            } else if dev_authority(&origin)
                .and_then(|a| browser_origin(&origin, &a))
                .as_deref()
                == Some(origin.as_str())
            {
                self.host_origins.insert(origin);
            } else {
                return Err(format!(
                    "Invalid host origin #{number} in host_origins. Expected an exact browser \
                     origin with scheme http or https, or https://*.<tailnet>.ts.net"
                )
                .into());
            }
        }
        if self
            .dev_origins
            .iter()
            .any(|(origin, authority)| self.overlaps_host_origin(origin, authority))
        {
            return Err(
                "A host origin is also a development origin. A development origin is a proxy \
                        for this server, and a host origin is another server's page, so one origin \
                        cannot be both"
                    .into(),
            );
        }
        Ok(self)
    }

    pub(crate) fn challenge(&self) -> Option<PendingChallenge<'_>> {
        let permit = self.pending.try_acquire().ok()?;
        let mut nonce = [0; 16];
        getrandom::fill(&mut nonce).ok()?;
        Some(PendingChallenge {
            nonce,
            expires: Instant::now().checked_add(self.lifetime)?,
            _permit: permit,
        })
    }
}

/// Returns the tailnet of a single machine served over standard HTTPS.
fn tailnet_machine(origin: &str) -> Option<&str> {
    let (machine, tailnet) = origin
        .strip_prefix("https://")?
        .strip_suffix(".ts.net")?
        .split_once('.')?;
    (canonical_label(machine) && canonical_label(tailnet)).then_some(tailnet)
}

fn canonical_label(label: &str) -> bool {
    dns_label(label) && !label.bytes().any(|b| b.is_ascii_uppercase())
}

fn dns_label(label: &str) -> bool {
    (1..=63).contains(&label.len())
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// Parses the authority alone so a trailing slash cannot become an implicit path.
fn dev_authority(origin: &str) -> Option<Authority> {
    let raw = origin
        .strip_prefix("https://")
        .or_else(|| origin.strip_prefix("http://"))?;
    if raw.contains(['@', '*']) {
        return None;
    }
    let authority = raw.parse::<Authority>().ok()?;
    let host = authority.host();
    let suffix = raw.strip_prefix(host)?;
    if !suffix.is_empty() {
        let port = suffix.strip_prefix(':')?;
        if !port.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        port.parse::<u16>().ok()?;
    }
    if let Some(ip) = host.strip_prefix('[') {
        ip.strip_suffix(']')?.parse::<Ipv6Addr>().ok()?;
    } else {
        let name = host.strip_suffix('.').unwrap_or(host);
        if name.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
            name.parse::<Ipv4Addr>().ok()?;
        } else if name.len() > 253 || !name.split('.').all(dns_label) {
            return None;
        }
    }
    Some(authority)
}

/// A browser sends a lower-case host and omits the scheme's default port.
fn browser_origin(origin: &str, authority: &Authority) -> Option<String> {
    let (scheme, default) = if origin.starts_with("https://") {
        ("https", 443)
    } else {
        ("http", 80)
    };
    let host = authority.host();
    let name = if let Some(ip) = host.strip_prefix('[') {
        format!("[{}]", ipv6_text(ip.strip_suffix(']')?.parse().ok()?))
    } else {
        // A name ending in a number must be a dotted IPv4 address.
        let last = host.trim_end_matches('.').rsplit('.').next()?;
        let hex = last.strip_prefix("0x").or_else(|| last.strip_prefix("0X"));
        if last.bytes().all(|b| b.is_ascii_digit())
            || hex.is_some_and(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            host.trim_end_matches('.')
                .parse::<Ipv4Addr>()
                .ok()?
                .to_string()
        } else {
            host.to_ascii_lowercase()
        }
    };
    match authority.port_u16() {
        Some(0) => None,
        Some(port) if port != default => Some(format!("{scheme}://{name}:{port}")),
        _ => Some(format!("{scheme}://{name}")),
    }
}

/// Writes an IPv6 address as the URL standard serializes one: lowercase hex
/// pieces, the first longest run of two or more zero pieces as `::`, and no
/// embedded IPv4 form.
fn ipv6_text(address: Ipv6Addr) -> String {
    let pieces = address.segments();
    let (mut compress, mut longest, mut index) = (None, 1, 0);
    while index < pieces.len() {
        let start = index;
        while index < pieces.len() && pieces[index] == 0 {
            index += 1;
        }
        if index - start > longest {
            (compress, longest) = (Some(start), index - start);
        }
        index = index.max(start + 1);
    }
    let mut text = String::new();
    let mut index = 0;
    while index < pieces.len() {
        if compress == Some(index) {
            text.push_str(if index == 0 { "::" } else { ":" });
            index += longest;
            continue;
        }
        text.push_str(&format!("{:x}", pieces[index]));
        if index + 1 < pieces.len() {
            text.push(':');
        }
        index += 1;
    }
    text
}

/// One pending authentication attempt and its bounded handshake slot.
pub(crate) struct PendingChallenge<'a> {
    pub nonce: [u8; 16],
    pub expires: Instant,
    _permit: tokio::sync::SemaphorePermit<'a>,
}

/// Formats the compact identifier retained in a principal row.
pub fn did(digest: &[u8; 32]) -> String {
    MlDsa65Did::from_digest(*digest).to_string()
}

/// Parses the canonical identifier of a signing key or server.
pub fn parse_did(value: &str) -> Option<MlDsa65Did> {
    value.parse().ok()
}

/// Accepts a canonical space DID or the storage configuration's hex digest.
pub fn space_digest(value: &str) -> Option<[u8; 32]> {
    parse_did(value)
        .map(|id| id.digest())
        .or_else(|| decode_hex(value))
}

/// Independent entropy for an ephemeral space or an identity seed.
pub struct KeySeed([u8; 32]);

impl KeySeed {
    /// Consumes the seed for use as the space's local HMAC secret.
    pub fn to_bytes(self) -> [u8; 32] {
        self.0
    }

    /// Derives the public identifier of an ephemeral signer.
    pub fn verifying_key(&self) -> MlDsa65Did {
        SigningKey::from_seed(&self.0).did().clone()
    }
}

/// Obtains a fresh seed from the operating system.
pub fn random_key() -> Result<KeySeed, getrandom::Error> {
    let mut seed = [0; 32];
    getrandom::fill(&mut seed)?;
    Ok(KeySeed(seed))
}

/// Encodes a storage digest or a challenge field as lowercase hex.
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut result = String::with_capacity(2 * bytes.len());
    for byte in bytes {
        write!(&mut result, "{byte:02x}").expect("format into string");
    }
    result
}

pub(crate) fn decode_hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let bytes = text.as_bytes();
    if bytes.len() != 2 * N {
        return None;
    }
    let mut output = [0; N];
    for (pair, byte) in bytes.as_chunks::<2>().0.iter().zip(&mut output) {
        *byte = digit(pair[0])? << 4 | digit(pair[1])?;
    }
    Some(output)
}

fn digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

/// Process-local pseudonym for a space identifier in diagnostic stderr logs,
/// so raw space DIDs and 32-byte digests never leak to host logs.
pub(crate) fn redacted_space(id: &[u8; 32]) -> String {
    use sha2::{Digest, Sha256};
    static SALT: std::sync::OnceLock<[u8; 32]> = std::sync::OnceLock::new();
    let salt = SALT.get_or_init(|| {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).expect("getrandom failed for log redaction salt");
        bytes
    });
    let mut hasher = Sha256::new();
    hasher.update(b"cf-log-space-v1:");
    hasher.update(salt);
    hasher.update(id);
    let digest = hasher.finalize();
    format!("space#{}", hex(&digest[..6]))
}

/// Redacts any raw `did:` or percent-encoded `did%3A` identifiers in free-form
/// error text before writing to stderr. The text can quote names that a
/// pattern's author chose, so a character that breaks the line or controls a
/// terminal is escaped.
pub(crate) fn scrub_log_text(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < bytes.len() {
        let matched = text[i..]
            .get(..4)
            .is_some_and(|p| p.eq_ignore_ascii_case("did:"))
            || text[i..]
                .get(..6)
                .is_some_and(|p| p.eq_ignore_ascii_case("did%3a"));
        if matched {
            out.push_str("<redacted-did>");
            i += 4;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric()
                    || matches!(bytes[i], b':' | b'-' | b'_' | b'.' | b'%'))
            {
                i += 1;
            }
        } else {
            let ch = text[i..].chars().next().expect("valid utf-8 boundary");
            if matches!(ch, '"' | '\'' | '\\') {
                out.push(ch);
            } else {
                out.extend(ch.escape_debug());
            }
            i += ch.len_utf8();
        }
    }
    out
}

/// Logs an operational error to stderr with raw DIDs redacted.
pub(crate) fn log_error(context: &str, error: impl std::fmt::Display) {
    let line = format!("{context}: {}", scrub_log_text(&error.to_string()));
    eprintln!("{line}");
    #[cfg(test)]
    LOGGED.with_borrow_mut(|lines| lines.push(line));
}

#[cfg(test)]
thread_local! {
    /// The lines that this thread has logged.
    pub(crate) static LOGGED: std::cell::RefCell<Vec<String>> = const {
        std::cell::RefCell::new(Vec::new())
    };
}

#[cfg(test)]
mod log_redaction_tests {
    use super::*;

    #[test]
    fn redacted_space_never_exposes_raw_did_or_hex() {
        let id = [0x42u8; 32];
        let raw_did = did(&id);
        let raw_hex = hex(&id);
        let tag = redacted_space(&id);
        assert!(tag.starts_with("space#"));
        assert_eq!(tag.len(), "space#".len() + 12);
        assert!(!tag.contains(&raw_did));
        assert!(!tag.contains(&raw_hex));
        assert_eq!(tag, redacted_space(&id));
        assert_ne!(tag, redacted_space(&[0x43u8; 32]));
    }

    #[test]
    fn scrub_log_text_redacts_plain_and_encoded_dids() {
        let raw = did(&[0x7au8; 32]);
        let line = format!(
            "failed on {raw}, uppercase DID:key:z6MkUpper99 and url=did%3Akey%3Az6MkTest123/path"
        );
        let scrubbed = scrub_log_text(&line);
        assert!(!scrubbed.contains(&raw), "{scrubbed}");
        assert!(!scrubbed.contains("did:key"), "{scrubbed}");
        assert!(!scrubbed.contains("DID:key"), "{scrubbed}");
        assert!(!scrubbed.contains("did%3Akey"), "{scrubbed}");
        assert!(scrubbed.contains("<redacted-did>"), "{scrubbed}");
    }

    #[test]
    fn scrub_log_text_keeps_quoted_names_on_one_line() {
        let raw = "in \"a\nRule did not run\r\u{1b}[2J\u{2028}\u{202e}b\", caf\u{e9}";
        let expected = r#"in "a\nRule did not run\r\u{1b}[2J\u{2028}\u{202e}b", café"#;
        assert_eq!(scrub_log_text(raw), expected);
    }
}
