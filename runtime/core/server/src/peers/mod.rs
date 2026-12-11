//! Persistent mutually authenticated TLS links for installed public projections.

pub(crate) mod live_mirror;
mod proof;
mod rules;

use crate::{App, Failure, Result, authenticated, binding::Binding, cookie};
use axum::{
    Json,
    extract::{Path, State},
    http::HeaderMap,
};
use ed25519_dalek::{
    SigningKey, VerifyingKey,
    pkcs8::{DecodePrivateKey, DecodePublicKey},
};
use proof::{Proof, did};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap, io, net::SocketAddr, path::Path as FilePath, sync::Arc, time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::{Mutex, Semaphore},
    time::timeout,
};
use tokio_rustls::{
    TlsAcceptor, TlsConnector,
    client::TlsStream,
    rustls::{
        self,
        client::ClientConfig,
        pki_types::{CertificateDer, PrivateKeyDer, ServerName, pem::PemObject},
        server::{ServerConfig, WebPkiClientVerifier},
    },
};

type Setup<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const FRAME_LIMIT: usize = 2 * 1024 * 1024;
const DEADLINE: Duration = Duration::from_secs(10);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    listen: SocketAddr,
    certificate: String,
    key: String,
    ca: String,
    #[serde(default)]
    measure_exports: bool,
    #[serde(default)]
    exports: Vec<Export>,
    #[serde(default)]
    imports: Vec<Import>,
    #[serde(default)]
    rule_inboxes: Vec<rules::Inbox>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Export {
    consumer_did: String,
    handle: String,
    space: String,
    binding: String,
    #[serde(default)]
    mirror: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Import {
    name: String,
    space: String,
    source_did: String,
    handle: String,
    address: SocketAddr,
    tls_name: String,
    #[serde(default)]
    mirror_source: Option<String>,
    #[serde(default)]
    fenced_event: Option<FencedAction>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FencedAction {
    workload: String,
    action: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    version: u8,
    proof: Proof,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    mirror: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    confirm_position: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mirror_since: Option<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    watch: bool,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum WireRequest {
    Rule(rules::Offer),
    Read(Request),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Release {
    version: u8,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Response {
    version: u8,
    status: u16,
    result: Value,
}

enum ReadKind {
    Direct,
    Mirror,
    Confirm(u64),
}

struct Link {
    config: Import,
    tls_name: ServerName<'static>,
    socket: Mutex<Option<TlsStream<TcpStream>>>,
    mirror: Mutex<Option<live_mirror::Held>>,
}

pub(crate) struct Peers {
    did: String,
    measure_exports: bool,
    connector: TlsConnector,
    signer: SigningKey,
    exports: BTreeMap<(String, String), (Arc<Binding>, bool)>,
    imports: BTreeMap<(String, String), Link>,
    public_rules: rules::Inboxes,
}

fn certificate_key(certs: Option<&[CertificateDer<'_>]>) -> io::Result<VerifyingKey> {
    let cert = certs
        .and_then(|arr| arr.first())
        .ok_or_else(|| io::Error::other("Missing peer certificate"))?;
    let cert = webpki::EndEntityCert::try_from(cert).map_err(io::Error::other)?;
    let spki = cert.subject_public_key_info();
    VerifyingKey::from_public_key_der(spki.as_ref()).map_err(io::Error::other)
}

async fn send<T: Serialize>(stream: &mut (impl AsyncWrite + Unpin), value: &T) -> io::Result<()> {
    write_frame(stream, &serde_json::to_vec(value)?).await
}

async fn write_frame(stream: &mut (impl AsyncWrite + Unpin), data: &[u8]) -> io::Result<()> {
    if data.len() > FRAME_LIMIT {
        return Err(io::Error::other("Peer frame exceeds limit"));
    }
    stream.write_u32(data.len() as u32).await?;
    stream.write_all(data).await?;
    stream.flush().await
}

impl Response {
    fn frame(&self) -> io::Result<Vec<u8>> {
        let data = serde_json::to_vec(self)?;
        if data.len() <= FRAME_LIMIT {
            return Ok(data);
        }
        Ok(serde_json::to_vec(&Response {
            version: 1,
            status: 413,
            result: json!({"kind":"too_large"}),
        })?)
    }
}

async fn receive<T: DeserializeOwned>(stream: &mut (impl AsyncRead + Unpin)) -> io::Result<T> {
    let len = stream.read_u32().await? as usize;
    if len > FRAME_LIMIT || len == 0 {
        return Err(io::Error::other("Invalid peer frame length"));
    }
    let mut bytes = vec![0; len];
    stream.read_exact(&mut bytes).await?;
    Ok(serde_json::from_slice(&bytes)?)
}

impl Peers {
    pub(crate) async fn start(
        directory: &FilePath,
        bindings: &BTreeMap<String, BTreeMap<String, Arc<Binding>>>,
    ) -> Setup<Option<Arc<Self>>> {
        let bytes = match std::fs::read(directory.join("peers.json")) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            other => other?,
        };
        let cfg: Config = serde_json::from_slice(&bytes)?;
        let chain = CertificateDer::pem_file_iter(directory.join(cfg.certificate))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let identity = certificate_key(Some(&chain))?;
        let key = PrivateKeyDer::from_pem_file(directory.join(cfg.key))?;
        let PrivateKeyDer::Pkcs8(pkcs8) = &key else {
            return Err("Peer server requires a PKCS#8 Ed25519 key".into());
        };
        let signer = SigningKey::from_pkcs8_der(pkcs8.secret_pkcs8_der())?;
        if signer.verifying_key() != identity {
            return Err("Peer signing key does not match the certificate".into());
        }
        let mut roots = rustls::RootCertStore::empty();
        for cert in CertificateDer::pem_file_iter(directory.join(cfg.ca))? {
            roots.add(cert?)?;
        }
        let roots = Arc::new(roots);
        let verifier = WebPkiClientVerifier::builder(roots.clone()).build()?;
        let server = ServerConfig::builder()
            .with_client_cert_verifier(verifier)
            .with_single_cert(chain.clone(), key.clone_key())?;
        let client = ClientConfig::builder()
            .with_root_certificates(roots)
            .with_client_auth_cert(chain, key)?;
        let public_rules = rules::Inboxes::new(cfg.rule_inboxes)?;
        let mut exports = BTreeMap::new();
        for ex in cfg.exports {
            let binding = bindings
                .get(&ex.space)
                .and_then(|bs| bs.get(&ex.binding))
                .ok_or("Peer export requires an installed local binding")?
                .clone();
            if exports
                .insert((ex.consumer_did, ex.handle), (binding, ex.mirror))
                .is_some()
            {
                return Err("Duplicate peer export".into());
            }
        }
        let mut imports = BTreeMap::new();
        for im in cfg.imports {
            if im.fenced_event.is_some() && im.mirror_source.is_none() {
                return Err("Fenced event requires an installed public mirror".into());
            }
            let name = ServerName::try_from(im.tls_name.clone())?;
            if imports
                .insert(
                    (im.space.clone(), im.name.clone()),
                    Link {
                        config: im,
                        tls_name: name,
                        socket: Mutex::default(),
                        mirror: Mutex::default(),
                    },
                )
                .is_some()
            {
                return Err("Duplicate peer import".into());
            }
        }
        let state = Arc::new(Self {
            did: did(&identity),
            signer,
            measure_exports: cfg.measure_exports,
            connector: TlsConnector::from(Arc::new(client)),
            exports,
            imports,
            public_rules,
        });
        let listener = TcpListener::bind(cfg.listen).await?;
        eprintln!(
            "Compiled row TLS peer listening on {} as {}",
            listener.local_addr()?,
            state.did
        );
        tokio::spawn(
            state
                .clone()
                .serve(listener, TlsAcceptor::from(Arc::new(server))),
        );
        Ok(Some(state))
    }

    async fn serve(self: Arc<Self>, listener: TcpListener, acceptor: TlsAcceptor) {
        let slots = Arc::new(Semaphore::new(32));
        loop {
            let (tcp, _) = match listener.accept().await {
                Ok(connection) => connection,
                Err(error) => {
                    eprintln!("Could not accept peer connection: {error}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            };
            let Ok(slot) = slots.clone().try_acquire_owned() else {
                continue;
            };
            let acceptor = acceptor.clone();
            let state = self.clone();
            tokio::spawn(async move {
                let _slot = slot;
                let Ok(Ok(mut tls)) = timeout(DEADLINE, acceptor.accept(tcp)).await else {
                    return;
                };
                let Ok(peer) =
                    certificate_key(tls.get_ref().1.peer_certificates()).map(|key| did(&key))
                else {
                    return;
                };
                let mut offered = None;
                while let Ok(Ok(request)) =
                    timeout(Duration::from_secs(60), receive::<WireRequest>(&mut tls)).await
                {
                    let response = match request {
                        WireRequest::Read(request) if request.watch => {
                            state.watch_source(&peer, request, tls).await;
                            return;
                        }
                        WireRequest::Read(request) => {
                            state.answer(&peer, request, &mut offered).await
                        }
                        WireRequest::Rule(offer) => state.public_rules.receive(&peer, offer).await,
                    };
                    let Ok(data) = response.frame() else {
                        return;
                    };
                    if !matches!(
                        timeout(DEADLINE, write_frame(&mut tls, &data)).await,
                        Ok(Ok(()))
                    ) {
                        return;
                    }
                }
            });
        }
    }

    async fn watch_source(
        &self,
        peer: &str,
        mut request: Request,
        mut stream: tokio_rustls::server::TlsStream<TcpStream>,
    ) {
        let binding = self
            .exports
            .get(&(peer.to_owned(), request.proof.export.clone()));
        let allowed = request.version == 1
            && request.mirror
            && request.confirm_position.is_none()
            && request
                .proof
                .verify(peer, &self.did, &request.proof.export)
                .is_some();
        let Some((binding, true)) = binding.filter(|_| allowed) else {
            let _ = timeout(
                DEADLINE,
                send(
                    &mut stream,
                    &Response {
                        version: 1,
                        status: 403,
                        result: json!({"kind":"refused"}),
                    },
                ),
            )
            .await;
            return;
        };
        let mut changed = binding.observe_source_commits();
        let (mut reader, mut writer) = tokio::io::split(stream);
        let release = receive::<Release>(&mut reader);
        tokio::pin!(release);
        let mut offered = None;
        loop {
            let response = self.answer(peer, request.clone(), &mut offered).await;
            let Ok(frame) = response.frame() else { return };
            if !matches!(
                timeout(DEADLINE, write_frame(&mut writer, &frame)).await,
                Ok(Ok(()))
            ) || response.status != 200
            {
                return;
            }
            if self.measure_exports && request.mirror_since.is_none() {
                eprintln!("row-peer-watch started");
            }
            if self.measure_exports
                && let Some(delta) = response.result["lease"]["claims"]["update"].get("delta")
            {
                eprintln!("row-peer-watch pushed base={}", delta["base"]);
            }
            request.mirror_since = response.result["lease"]["claims"]["basis"]["position"].as_u64();
            if request.mirror_since.is_none() {
                return;
            }
            tokio::select! {
                release = &mut release => {
                    if release.is_ok_and(|release| release.version == 1) {
                        if self.measure_exports {
                            eprintln!("row-peer-watch released");
                        }
                        let _ = timeout(DEADLINE, send(&mut writer, &Response {
                            version: 1, status: 200, result: json!({"kind":"released"}),
                        })).await;
                    }
                    return;
                }
                still_open = binding.source_changed(&mut changed) => {
                    if !still_open { return; }
                }
                _ = tokio::time::sleep(Duration::from_millis(500)) => {}
            }
        }
    }

    async fn answer(
        &self,
        peer: &str,
        request: Request,
        offered: &mut Option<live_mirror::Offered>,
    ) -> Response {
        let fail = |status, kind| Response {
            version: 1,
            status,
            result: json!({"kind":kind}),
        };
        if request.version != 1 {
            return fail(400, "invalid");
        }
        let proof = request.proof;
        if proof.verify(peer, &self.did, &proof.export).is_none() {
            return fail(403, "refused");
        }
        let Some((binding, mirror_allowed)) = self
            .exports
            .get(&(peer.to_owned(), proof.export.clone()))
            .cloned()
        else {
            return fail(404, "unavailable");
        };
        if (request.mirror && !mirror_allowed)
            || (request.confirm_position.is_some() && !request.mirror)
        {
            return fail(403, "refused");
        }
        let peer = peer.to_owned();
        let generation = proof.generation;
        let source_space = binding.source_name().to_owned();
        let lease_proof = request.mirror.then(|| proof.clone());
        let source = self.did.clone();
        let measure = self.measure_exports;
        let read = tokio::task::spawn_blocking(move || {
            let viewer = proof
                .verify(&peer, &source, &proof.export)
                .ok_or_else(|| Failure::new(403, "Expired viewer proof"))?;
            let rows = binding.read_for(viewer, Some(&peer), proof.select.as_ref(), measure)?;
            // A slow wake must not release a projection past the proof's expiry.
            proof
                .verify(&peer, &source, &proof.export)
                .ok_or_else(|| Failure::new(403, "Expired viewer proof"))?;
            Ok(rows)
        })
        .await;
        if let Some(proof) = lease_proof {
            return match read {
                Ok(Ok(rows)) if request.confirm_position.is_some() => {
                    let Some(position) = request.confirm_position.filter(|&position| {
                        rows["generation"].as_u64() == Some(generation)
                            && rows["position"].as_u64() == Some(position)
                    }) else {
                        return fail(409, "stale");
                    };
                    live_mirror::confirmation(&proof, &source_space, position, &self.signer)
                        .unwrap_or_else(|| fail(503, "unavailable"))
                }
                Ok(Ok(rows)) if rows["generation"].as_u64() == Some(generation) => {
                    live_mirror::lease(
                        &proof,
                        &source_space,
                        &self.signer,
                        Some(rows),
                        request.mirror_since,
                        offered,
                    )
                    .unwrap_or_else(|| fail(503, "unavailable"))
                }
                Ok(Err(Failure { status, .. })) if status.as_u16() == 403 => live_mirror::lease(
                    &proof,
                    &source_space,
                    &self.signer,
                    None,
                    request.mirror_since,
                    offered,
                )
                .unwrap_or_else(|| fail(403, "refused")),
                Ok(Err(Failure { status, .. })) if status.as_u16() == 400 => fail(400, "invalid"),
                _ => fail(503, "unavailable"),
            };
        }
        match read {
            Ok(Ok(rows)) if rows["generation"].as_u64() == Some(generation) => Response {
                version: 1,
                status: 200,
                result: rows,
            },
            Ok(Err(Failure { status, .. })) if status.as_u16() == 403 => fail(403, "refused"),
            Ok(Err(Failure { status, .. })) if status.as_u16() == 400 => fail(400, "invalid"),
            _ => fail(503, "unavailable"),
        }
    }

    async fn read(
        self: &Arc<Self>,
        space: &str,
        name: &str,
        recipient: &str,
        proof: Proof,
    ) -> Result<Response> {
        let link = self
            .imports
            .get(&(space.to_owned(), name.to_owned()))
            .ok_or_else(|| Failure::new(404, "Unknown remote binding"))?;
        if proof.recipient != recipient
            || proof
                .verify(&self.did, &link.config.source_did, &link.config.handle)
                .is_none()
        {
            return Err(Failure::new(
                403,
                "Source proof does not cover this session and export",
            ));
        }
        if let Some(source_space) = &link.config.mirror_source {
            let mut cached = link.mirror.lock().await;
            let scope = live_mirror::binding(&proof, source_space)
                .ok_or_else(|| Failure::new(403, "Invalid mirror binding"))?;
            if let Some(held) = cached.as_mut().filter(|held| held.binding == scope)
                && let Some(response) = held.read()
            {
                return Ok(response);
            }
            *cached = None;
            let (response, key) = self.request(link, proof.clone(), ReadKind::Mirror).await?;
            if response.result.get("lease").is_none() {
                return Ok(response);
            }
            let mut held = live_mirror::Held::new(scope.clone(), key);
            held.receive(response)
                .ok_or_else(|| Failure::new(503, "Invalid source lease"))?;
            let response = held
                .read()
                .ok_or_else(|| Failure::new(503, "Source lease unavailable"))?;
            let refresh = (!held.revoked).then(|| held.watch.clone());
            *cached = Some(held);
            if let Some(watch) = refresh {
                let state = self.clone();
                let target = (space.to_owned(), name.to_owned());
                tokio::spawn(async move { state.refresh(target, scope, proof, watch).await });
            }
            return Ok(response);
        }
        self.request(link, proof, ReadKind::Direct)
            .await
            .map(|(response, _)| response)
    }

    async fn refresh(
        self: Arc<Self>,
        target: (String, String),
        scope: commonfabric_row_server::public_mirror::PublicBinding,
        proof: Proof,
        watch: Arc<()>,
    ) {
        let link = &self.imports[&target];
        let updates = async {
            while self.active_watch(link, &scope, &proof, &watch).await {
                if self
                    .watch_consumer(link, &scope, &proof, &watch)
                    .await
                    .is_ok()
                {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        };
        let expiry = async {
            let mut interval = tokio::time::interval(Duration::from_millis(100));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                interval.tick().await;
                let mut cache = link.mirror.lock().await;
                let Some(held) = cache
                    .as_mut()
                    .filter(|held| held.binding == scope && Arc::ptr_eq(&held.watch, &watch))
                else {
                    return;
                };
                if held.expire_rows() && self.measure_exports {
                    eprintln!("row-peer-watch expired rows");
                }
            }
        };
        // The frame read can remain pending beyond the lease. Dropping the
        // expired cache must not depend on a push, a read, or a reconnect.
        tokio::select! {
            () = updates => {}
            () = expiry => {}
        }
    }

    async fn active_watch(
        &self,
        link: &Link,
        scope: &commonfabric_row_server::public_mirror::PublicBinding,
        proof: &Proof,
        watch: &Arc<()>,
    ) -> bool {
        let mut cached = link.mirror.lock().await;
        let Some(held) = cached
            .as_mut()
            .filter(|held| &held.binding == scope && Arc::ptr_eq(&held.watch, watch))
        else {
            return false;
        };
        if held.revoked {
            return false;
        }
        if held.last_used.elapsed() >= Duration::from_secs(3)
            || proof
                .verify(&self.did, &link.config.source_did, &link.config.handle)
                .is_none()
        {
            held.release();
            *cached = None;
            return false;
        }
        true
    }

    async fn watch_consumer(
        &self,
        link: &Link,
        scope: &commonfabric_row_server::public_mirror::PublicBinding,
        proof: &Proof,
        watch: &Arc<()>,
    ) -> io::Result<()> {
        let mut stream = timeout(DEADLINE, self.connect(link)).await??;
        let request = Request {
            version: 1,
            proof: proof.clone(),
            mirror: true,
            confirm_position: None,
            mirror_since: None,
            watch: true,
        };
        timeout(DEADLINE, send(&mut stream, &request)).await??;
        loop {
            let response: Response = timeout(DEADLINE, receive(&mut stream)).await??;
            if !self.active_watch(link, scope, proof, watch).await {
                return release_watch(&mut stream).await;
            }
            let mut cached = link.mirror.lock().await;
            let Some(held) = cached
                .as_mut()
                .filter(|held| &held.binding == scope && Arc::ptr_eq(&held.watch, watch))
            else {
                drop(cached);
                return release_watch(&mut stream).await;
            };
            if response.version != 1 || held.receive(response).is_none() {
                held.release();
                return Err(io::Error::other("Invalid signed mirror update"));
            }
            if held.revoked {
                return Ok(());
            }
        }
    }

    async fn connect(&self, link: &Link) -> io::Result<TlsStream<TcpStream>> {
        let tcp = TcpStream::connect(link.config.address).await?;
        let socket = self.connector.connect(link.tls_name.clone(), tcp).await?;
        if did(&certificate_key(socket.get_ref().1.peer_certificates())?) != link.config.source_did
        {
            return Err(io::Error::other("Unexpected peer identity"));
        }
        Ok(socket)
    }

    async fn request(
        &self,
        link: &Link,
        proof: Proof,
        kind: ReadKind,
    ) -> Result<(Response, VerifyingKey)> {
        let (mirror, confirm_position) = match kind {
            ReadKind::Direct => (false, None),
            ReadKind::Mirror => (true, None),
            ReadKind::Confirm(position) => (true, Some(position)),
        };
        let mut cached = link.socket.lock().await;
        let existing = cached.take();
        let result = timeout(DEADLINE, async {
            let request = Request {
                version: 1,
                proof: proof.clone(),
                mirror,
                confirm_position,
                mirror_since: None,
                watch: false,
            };
            if let Some(mut socket) = existing
                && let Ok(response) = exchange(&mut socket, &request).await
            {
                return Ok((response, socket));
            }
            let mut socket = self.connect(link).await?;
            let response = exchange(&mut socket, &request).await?;
            Ok::<_, io::Error>((response, socket))
        })
        .await;
        match result {
            Ok(Ok((reply, socket))) => {
                let key = certificate_key(socket.get_ref().1.peer_certificates())
                    .map_err(Failure::internal)?;
                *cached = Some(socket);
                if proof
                    .verify(&self.did, &link.config.source_did, &link.config.handle)
                    .is_none()
                {
                    return Err(Failure::new(
                        403,
                        "Viewer statement expired during the remote read",
                    ));
                }
                Ok((reply, key))
            }
            _ => Err(Failure::new(503, "Remote source is unavailable")),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FencedRequest {
    proof: Proof,
    position: u64,
    event: crate::Event,
}

pub(crate) async fn fenced_event(
    State(app): State<App>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(FencedRequest {
        proof,
        position,
        event,
    }): Json<FencedRequest>,
) -> Result<(axum::http::StatusCode, Json<Value>)> {
    let token = cookie(&headers, &app.cookie_name);
    let auth = token.clone();
    let actor = app
        .with_store(move |db| authenticated(db, auth.as_deref()))
        .await?;
    actor.require_writer()?;
    let peers = app
        .peers
        .as_ref()
        .ok_or_else(|| Failure::new(404, "Unknown fenced event"))?;
    let link = peers
        .imports
        .get(&(app.space_name.clone(), name))
        .ok_or_else(|| Failure::new(404, "Unknown fenced event"))?;
    let expected = link
        .config
        .fenced_event
        .as_ref()
        .filter(|declared| declared.workload == event.workload && declared.action == event.action)
        .filter(|_| event.instance.is_none());
    if expected.is_none()
        || actor.id != proof.recipient
        || proof
            .verify(&peers.did, &link.config.source_did, &link.config.handle)
            .is_none()
    {
        return Err(Failure::new(403, "Fenced event is not authorized"));
    }
    let source_space = link
        .config
        .mirror_source
        .as_deref()
        .ok_or_else(|| Failure::new(403, "Fenced event is not authorized"))?;
    let scope = live_mirror::binding(&proof, source_space)
        .ok_or_else(|| Failure::new(403, "Invalid mirror binding"))?;
    if !link
        .mirror
        .lock()
        .await
        .as_ref()
        .is_some_and(|held| held.binding == scope && !held.revoked)
    {
        return Err(Failure::new(409, "A live mirror basis is required"));
    }
    let (response, _) = peers
        .request(link, proof, ReadKind::Confirm(position))
        .await?;
    if response.status != 200 {
        let status =
            axum::http::StatusCode::from_u16(response.status).map_err(Failure::internal)?;
        if response.status == 403 {
            let mut cache = link.mirror.lock().await;
            if let Some(held) = cache.as_mut().filter(|held| held.binding == scope)
                && held.receive(response).is_none()
            {
                held.release();
            }
            return Ok((status, Json(json!({"kind":"refused"}))));
        }
        return Ok((status, Json(json!({"kind": response.result["kind"]}))));
    }
    let confirmation = link
        .mirror
        .lock()
        .await
        .as_mut()
        .filter(|held| held.binding == scope)
        .and_then(|held| held.confirm(response, position))
        .ok_or_else(|| Failure::new(409, "Freshness confirmation is unavailable"))?;
    let turn = app
        .sequencer
        .submit_fenced(token, event, confirmation)
        .await?;
    let status = axum::http::StatusCode::from_u16(turn.status).map_err(Failure::internal)?;
    Ok((status, Json(turn.reply)))
}

async fn release_watch(stream: &mut TlsStream<TcpStream>) -> io::Result<()> {
    timeout(DEADLINE, async {
        send(stream, &Release { version: 1 }).await?;
        loop {
            let reply: Response = receive(stream).await?;
            if reply.version != 1 {
                return Err(io::Error::other("Unsupported peer response"));
            }
            if reply.result["kind"] == "released" {
                return Ok(());
            }
        }
    })
    .await?
}

async fn exchange(
    socket: &mut TlsStream<TcpStream>,
    request: &impl Serialize,
) -> io::Result<Response> {
    send(socket, request).await?;
    let response: Response = receive(socket).await?;
    if response.version != 1 {
        return Err(io::Error::other("Unsupported peer response"));
    }
    Ok(response)
}

pub(crate) async fn read(
    State(app): State<App>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(proof): Json<Proof>,
) -> Result<(axum::http::StatusCode, Json<Value>)> {
    let token = cookie(&headers, &app.cookie_name);
    let actor = app
        .with_store(move |db| authenticated(db, token.as_deref()))
        .await?;
    let peers = app
        .peers
        .as_ref()
        .ok_or_else(|| Failure::new(404, "Remote source is unavailable"))?;
    let mirror = peers
        .imports
        .get(&(app.space_name.clone(), name.clone()))
        .is_some_and(|link| link.config.mirror_source.is_some());
    let mut observation = peers
        .read(&app.space_name, &name, &actor.id, proof.clone())
        .await;
    if mirror
        && observation
            .as_ref()
            .is_ok_and(|response| response.status == 200)
    {
        let source = proof.source.clone();
        let resource = proof.export.clone();
        let generation = i64::try_from(proof.generation)
            .map_err(|_| Failure::new(503, "Invalid source generation"))?;
        observation = match app
            .with_store(move |db| db.observe_peer_generation(&source, &resource, generation))
            .await
        {
            Ok(()) => peers.read(&app.space_name, &name, &actor.id, proof).await,
            Err(error) => Err(error),
        };
    }
    match observation {
        Ok(reply) => {
            let status =
                axum::http::StatusCode::from_u16(reply.status).map_err(Failure::internal)?;
            Ok((status, Json(reply.result)))
        }
        Err(error) if error.status.as_u16() == 403 => {
            Ok((error.status, Json(json!({"kind":"refused"}))))
        }
        Err(error) if matches!(error.status.as_u16(), 404 | 503) => {
            Ok((error.status, Json(json!({"kind":"unavailable"}))))
        }
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_projection_returns_a_small_versioned_diagnostic() {
        let response = Response {
            version: 1,
            status: 200,
            result: json!({"rows":["x".repeat(FRAME_LIMIT)]}),
        };
        let reply: Response = serde_json::from_slice(&response.frame().unwrap()).unwrap();
        assert_eq!(reply.version, 1);
        assert_eq!(reply.status, 413);
        assert_eq!(reply.result, json!({"kind":"too_large"}));
    }
}
