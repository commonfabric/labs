//! The host's end of the router interconnect, `cf-crrt/1`: one mutually
//! authenticated QUIC connection from each router, carrying one
//! bidirectional stream per routed session.
//!
//! A router authenticates its client's `open`
//! ([`crate::lifecycle::chain::verify_routed_open`]) and opens a stream for
//! each space the client reaches on this host. It starts the stream with a
//! [`StreamOpenHeader`] naming the client's principal, the space and the
//! epoch the router believes the host serves it at. The host serves the
//! stream as one session of that principal acting as itself, confined to
//! that space, and only while its [`InterconnectGate`] admits the space at
//! that epoch. The host trusts the header because only a router holding a
//! certificate from the configured client roots can connect.
//!
//! After the header each direction is a sequence of frames, a `u32`
//! little-endian length and then that many bytes. Towards the host a frame
//! is one CRAB v1 message. Towards the router it is a [`HostMsg`]: a CRAB
//! message, or a refusal of the whole stream, which is the stream's last
//! frame. The layout is the one `cf-crab-wire`'s `link` module defines on
//! the router.

use std::{
    collections::BTreeMap,
    io,
    net::SocketAddr,
    sync::{Arc, Mutex},
};

use commonfabric_core_identity::MlDsa65Did;
use commonfabric_core_store::events::PrincipalId;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::watch,
};

pub use crate::protocol::MAX_FRAME_BYTES;

/// The ALPN protocol of the interconnect.
pub const ALPN: &[u8] = b"cf-crrt/1";

/// The magic and version that start every stream.
pub const STREAM_MAGIC: &[u8; 5] = b"CRRT\x01";

/// The largest frame towards the router: a CRAB message and its tag.
pub const MAX_HOST_FRAME: usize = MAX_FRAME_BYTES + 1;

/// The QUIC application error code with which the host stops reading a
/// stream it refused or could not serve.
pub const REFUSED: u32 = 1;

/// The bytes before a header's space identifier.
const FIXED_HEADER: usize = 62;

const TAG_CRAB: u8 = 0;
const TAG_STALE_EPOCH: u8 = 1;
const TAG_GATE_CLOSED: u8 = 2;

/// Why bytes are not a well-formed interconnect header or frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WireError {
    /// The bytes end before the header or frame does.
    Truncated,
    /// The stream does not start with [`STREAM_MAGIC`].
    Magic,
    /// The space is not a canonical space DID.
    Space,
    /// A frame is longer than its direction allows.
    Oversized,
    /// A host frame's tag or refusal is malformed.
    HostFrame,
}

impl std::fmt::Display for WireError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Truncated => "Truncated interconnect header or frame",
            Self::Magic => "Not a `CRRT\\x01` stream",
            Self::Space => "Stream space is not a canonical space DID",
            Self::Oversized => "Oversized interconnect frame",
            Self::HostFrame => "Malformed host frame",
        })
    }
}

impl std::error::Error for WireError {}

impl From<WireError> for io::Error {
    fn from(error: WireError) -> Self {
        let kind = match error {
            WireError::Truncated => io::ErrorKind::UnexpectedEof,
            _ => io::ErrorKind::InvalidData,
        };
        io::Error::new(kind, error)
    }
}

/// What a router writes at the start of a stream, before any of its
/// client's messages: `CRRT\x01`, the session (16 bytes), the principal
/// (32 bytes), the epoch (`u64` little-endian), then the space's DID as a
/// length byte and its UTF-8 text.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct StreamOpenHeader {
    /// The router's client session, for diagnostics. Each stream is a
    /// session of its own on the host.
    pub session_id: [u8; 16],
    /// The principal the router verified, acting as itself: the digest its
    /// `did:peer:3` carries, which is SHA-256 of its `did:peer:2` key.
    pub principal: PrincipalId,
    /// The one space the stream acts on, by its canonical DID. The gate
    /// names the space by this text.
    pub space: MlDsa65Did,
    /// The epoch the router believes the host serves the space at.
    pub target_epoch: u64,
}

impl StreamOpenHeader {
    pub fn encode(&self) -> Vec<u8> {
        let space = self.space.as_str().as_bytes();
        let mut out = Vec::with_capacity(FIXED_HEADER + space.len());
        out.extend(STREAM_MAGIC);
        out.extend(self.session_id);
        out.extend(self.principal.0);
        out.extend(self.target_epoch.to_le_bytes());
        out.push(u8::try_from(space.len()).expect("A space DID is 57 bytes"));
        out.extend(space);
        out
    }

    /// Decodes the header at the start of `bytes`, returning it and its
    /// length.
    pub fn decode(bytes: &[u8]) -> Result<(Self, usize), WireError> {
        let fixed: &[u8; FIXED_HEADER] = bytes
            .get(..FIXED_HEADER)
            .ok_or(WireError::Truncated)?
            .try_into()
            .expect("Fixed header length");
        if &fixed[..5] != STREAM_MAGIC {
            return Err(WireError::Magic);
        }
        let end = FIXED_HEADER + usize::from(fixed[61]);
        let space = bytes.get(FIXED_HEADER..end).ok_or(WireError::Truncated)?;
        let space = std::str::from_utf8(space)
            .ok()
            .and_then(|text| text.parse().ok())
            .ok_or(WireError::Space)?;
        Ok((
            Self {
                session_id: fixed[5..21].try_into().expect("16 bytes"),
                principal: PrincipalId(fixed[21..53].try_into().expect("32 bytes")),
                target_epoch: u64::from_le_bytes(fixed[53..61].try_into().expect("8 bytes")),
                space,
            },
            end,
        ))
    }

    /// Reads a header from the start of a stream.
    pub async fn read(r: &mut (impl AsyncRead + Unpin)) -> io::Result<Self> {
        let mut bytes = vec![0; FIXED_HEADER];
        r.read_exact(&mut bytes).await?;
        if &bytes[..5] != STREAM_MAGIC {
            return Err(WireError::Magic.into());
        }
        bytes.resize(FIXED_HEADER + usize::from(bytes[61]), 0);
        r.read_exact(&mut bytes[FIXED_HEADER..]).await?;
        Ok(Self::decode(&bytes)?.0)
    }
}

/// Why a gate refuses a stream. It mirrors the write gate of the control
/// plane that places spaces on hosts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GateRefusal {
    /// The stream's epoch is older than the host's for the space.
    StaleEpoch { current: u64 },
    /// The host's gate for the space is closed: it is not the space's
    /// active owner, the space is sealed for a transition, or the host has
    /// no view of it at all.
    GateClosed { current: Option<u64> },
}

/// A frame from the host to the router.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum HostMsg {
    /// One CRAB v1 message.
    Crab(Vec<u8>),
    /// The host refused the whole stream; nothing follows.
    Refused(GateRefusal),
}

impl HostMsg {
    /// The tag byte, then the CRAB message, or the refusal's epoch
    /// (`u64` little-endian), preceded for `GateClosed` by 0 for none or 1.
    pub fn encode(&self) -> Vec<u8> {
        match self {
            Self::Crab(message) => [&[TAG_CRAB], message.as_slice()].concat(),
            Self::Refused(GateRefusal::StaleEpoch { current }) => {
                [[TAG_STALE_EPOCH].as_slice(), &current.to_le_bytes()].concat()
            }
            Self::Refused(GateRefusal::GateClosed { current: None }) => vec![TAG_GATE_CLOSED, 0],
            Self::Refused(GateRefusal::GateClosed {
                current: Some(current),
            }) => [[TAG_GATE_CLOSED, 1].as_slice(), &current.to_le_bytes()].concat(),
        }
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        let epoch = |b: &[u8]| {
            b.try_into()
                .map(u64::from_le_bytes)
                .map_err(|_| WireError::HostFrame)
        };
        let refused = |r| Ok(Self::Refused(r));
        match bytes {
            [TAG_CRAB, message @ ..] => Ok(Self::Crab(message.to_vec())),
            [TAG_STALE_EPOCH, rest @ ..] => refused(GateRefusal::StaleEpoch {
                current: epoch(rest)?,
            }),
            [TAG_GATE_CLOSED, 0] => refused(GateRefusal::GateClosed { current: None }),
            [TAG_GATE_CLOSED, 1, rest @ ..] => refused(GateRefusal::GateClosed {
                current: Some(epoch(rest)?),
            }),
            _ => Err(WireError::HostFrame),
        }
    }
}

/// Writes one frame.
pub async fn write_frame(w: &mut (impl AsyncWrite + Unpin), payload: &[u8]) -> io::Result<()> {
    let len = u32::try_from(payload.len()).map_err(|_| WireError::Oversized)?;
    w.write_all(&len.to_le_bytes()).await?;
    w.write_all(payload).await
}

/// Reads one frame of at most `max` bytes, or `None` at a clean end of
/// the stream between frames.
pub async fn read_frame(
    r: &mut (impl AsyncRead + Unpin),
    max: usize,
) -> io::Result<Option<Vec<u8>>> {
    let mut len = [0u8; 4];
    let mut got = 0;
    while got < len.len() {
        match r.read(&mut len[got..]).await? {
            0 if got == 0 => return Ok(None),
            0 => return Err(WireError::Truncated.into()),
            n => got += n,
        }
    }
    let len = u32::from_le_bytes(len) as usize;
    if len > max {
        return Err(WireError::Oversized.into());
    }
    let mut payload = vec![0; len];
    r.read_exact(&mut payload).await?;
    Ok(Some(payload))
}

/// Decides whether a stream may act on a space. The host asks when a
/// stream opens and before each request on it, so a refusal stops a stream
/// before the next write it carries.
pub trait InterconnectGate: Send + Sync + 'static {
    /// Admits a stream at `epoch` on `space`, a canonical space DID.
    fn check(&self, space: &str, epoch: u64) -> Result<(), GateRefusal>;

    /// Changes whenever `check`'s answer for `space` may have changed, so an
    /// idle stream is refused too. Its sender lives as long as the gate.
    fn changes(&self, space: &str) -> watch::Receiver<()>;
}

/// An [`InterconnectGate`] the operator sets directly, one space at a time.
/// Epochs only grow.
#[derive(Default)]
pub struct GateTable(Mutex<BTreeMap<String, GateSlot>>);

struct GateSlot {
    /// Whether the gate is open, and the epoch the host serves the space
    /// at; `None` before the host has any view of the space.
    view: Option<(bool, u64)>,
    changed: watch::Sender<()>,
}

impl GateSlot {
    fn new() -> Self {
        Self {
            view: None,
            changed: watch::Sender::new(()),
        }
    }
}

impl GateTable {
    /// Opens `space` at `epoch`.
    ///
    /// # Panics
    ///
    /// If `epoch` is older than one the table already holds for `space`.
    pub fn open(&self, space: &str, epoch: u64) {
        self.set(space, Some((true, epoch)));
    }

    /// Closes `space` at its current epoch.
    pub fn seal(&self, space: &str) {
        let mut slots = self.0.lock().expect("gate table");
        let slot = slots.entry(space.to_owned()).or_insert_with(GateSlot::new);
        if let Some((open, _)) = &mut slot.view {
            *open = false;
        }
        slot.changed.send_replace(());
    }

    /// Forgets `space`: the host no longer has any view of it.
    pub fn forget(&self, space: &str) {
        self.set(space, None);
    }

    fn set(&self, space: &str, view: Option<(bool, u64)>) {
        let mut slots = self.0.lock().expect("gate table");
        let slot = slots.entry(space.to_owned()).or_insert_with(GateSlot::new);
        if let (Some((_, old)), Some((_, new))) = (slot.view, view) {
            assert!(new >= old, "Gate epochs only grow: {new} after {old}");
        }
        slot.view = view;
        slot.changed.send_replace(());
    }
}

impl InterconnectGate for GateTable {
    fn check(&self, space: &str, epoch: u64) -> Result<(), GateRefusal> {
        let view = self
            .0
            .lock()
            .expect("gate table")
            .get(space)
            .and_then(|slot| slot.view);
        match view {
            Some((true, current)) if current == epoch => Ok(()),
            Some((_, current)) if current > epoch => Err(GateRefusal::StaleEpoch { current }),
            _ => Err(GateRefusal::GateClosed {
                current: view.map(|(_, current)| current),
            }),
        }
    }

    fn changes(&self, space: &str) -> watch::Receiver<()> {
        self.0
            .lock()
            .expect("gate table")
            .entry(space.to_owned())
            .or_insert_with(GateSlot::new)
            .changed
            .subscribe()
    }
}

/// aws-lc-rs with key exchange restricted to the hybrid post-quantum
/// `X25519MLKEM768` and `SECP384R1`, so a peer offering only plain
/// `X25519` or `P-256` is refused.
pub fn crypto_provider() -> Arc<rustls::crypto::CryptoProvider> {
    use rustls::crypto::aws_lc_rs;
    Arc::new(rustls::crypto::CryptoProvider {
        kx_groups: vec![
            aws_lc_rs::kx_group::X25519MLKEM768,
            aws_lc_rs::kx_group::SECP384R1,
        ],
        ..aws_lc_rs::default_provider()
    })
}

/// Transport settings: the per-stream and per-connection receive windows
/// bound what one stream can have in flight, and so the memory one stalled
/// session can pin.
pub fn transport(
    stream_window: u32,
    connection_window: u32,
    max_streams: u32,
) -> quinn::TransportConfig {
    let mut transport = quinn::TransportConfig::default();
    transport
        .stream_receive_window(quinn::VarInt::from_u32(stream_window))
        .receive_window(quinn::VarInt::from_u32(connection_window))
        .max_concurrent_bidi_streams(quinn::VarInt::from_u32(max_streams))
        .max_concurrent_uni_streams(quinn::VarInt::from_u32(0));
    transport
}

/// The host's server configuration: TLS 1.3 with [`ALPN`] and
/// [`crypto_provider`]'s key exchange, requiring a client certificate that
/// chains to `client_roots`, since the host trusts the header each stream
/// starts with.
pub fn server_config(
    chain: Vec<rustls::pki_types::CertificateDer<'static>>,
    key: rustls::pki_types::PrivateKeyDer<'static>,
    client_roots: rustls::RootCertStore,
    transport: quinn::TransportConfig,
) -> crate::HostResult<quinn::ServerConfig> {
    let verifier = rustls::server::WebPkiClientVerifier::builder_with_provider(
        Arc::new(client_roots),
        crypto_provider(),
    )
    .build()?;
    let mut tls = rustls::ServerConfig::builder_with_provider(crypto_provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_client_cert_verifier(verifier)
        .with_single_cert(chain, key)?;
    tls.alpn_protocols = vec![ALPN.to_vec()];
    let crypto = quinn::crypto::rustls::QuicServerConfig::try_from(tls)?;
    let mut config = quinn::ServerConfig::with_crypto(Arc::new(crypto));
    config.transport_config(Arc::new(transport));
    Ok(config)
}

/// A bound interconnect endpoint and the gate its streams answer to. A
/// server given one with [`crate::auth::Auth::with_interconnect`] accepts
/// routers on it until shutdown.
pub struct Interconnect {
    pub(crate) endpoint: quinn::Endpoint,
    pub(crate) gate: Arc<dyn InterconnectGate>,
}

impl Interconnect {
    /// Binds `address` with `config`. Needs a Tokio runtime.
    pub fn bind(
        address: SocketAddr,
        config: quinn::ServerConfig,
        gate: Arc<dyn InterconnectGate>,
    ) -> io::Result<Self> {
        Ok(Self {
            endpoint: quinn::Endpoint::server(config, address)?,
            gate,
        })
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.endpoint.local_addr()
    }
}
