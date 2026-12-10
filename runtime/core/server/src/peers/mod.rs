//! Persistent mutually authenticated TLS links for installed public projections.

mod proof;

use crate::{App, Failure, Result, authenticated, binding::Binding, cookie};
use axum::{
    Json,
    extract::{Path, State},
    http::HeaderMap,
};
use ed25519_dalek::{VerifyingKey, pkcs8::DecodePublicKey};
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
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Export {
    consumer_did: String,
    handle: String,
    space: String,
    binding: String,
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
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    version: u8,
    proof: Proof,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Response {
    version: u8,
    status: u16,
    result: Value,
}

struct Link {
    config: Import,
    tls_name: ServerName<'static>,
    socket: Mutex<Option<TlsStream<TcpStream>>>,
}

pub(crate) struct Peers {
    did: String,
    measure_exports: bool,
    connector: TlsConnector,
    exports: BTreeMap<(String, String), Arc<Binding>>,
    imports: BTreeMap<(String, String), Link>,
}

fn certificate_did(certs: Option<&[CertificateDer<'_>]>) -> io::Result<String> {
    let cert = certs
        .and_then(|arr| arr.first())
        .ok_or_else(|| io::Error::other("Missing peer certificate"))?;
    let cert = webpki::EndEntityCert::try_from(cert).map_err(io::Error::other)?;
    let spki = cert.subject_public_key_info();
    Ok(did(
        &VerifyingKey::from_public_key_der(spki.as_ref()).map_err(io::Error::other)?
    ))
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
        let identity = certificate_did(Some(&chain))?;
        let key = PrivateKeyDer::from_pem_file(directory.join(cfg.key))?;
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
        let mut exports = BTreeMap::new();
        for ex in cfg.exports {
            let binding = bindings
                .get(&ex.space)
                .and_then(|bs| bs.get(&ex.binding))
                .ok_or("Peer export requires an installed local binding")?
                .clone();
            if exports
                .insert((ex.consumer_did, ex.handle), binding)
                .is_some()
            {
                return Err("Duplicate peer export".into());
            }
        }
        let mut imports = BTreeMap::new();
        for im in cfg.imports {
            let name = ServerName::try_from(im.tls_name.clone())?;
            if imports
                .insert(
                    (im.space.clone(), im.name.clone()),
                    Link {
                        config: im,
                        tls_name: name,
                        socket: Mutex::default(),
                    },
                )
                .is_some()
            {
                return Err("Duplicate peer import".into());
            }
        }
        let state = Arc::new(Self {
            did: identity,
            measure_exports: cfg.measure_exports,
            connector: TlsConnector::from(Arc::new(client)),
            exports,
            imports,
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
                let Ok(peer) = certificate_did(tls.get_ref().1.peer_certificates()) else {
                    return;
                };
                while let Ok(Ok(request)) =
                    timeout(Duration::from_secs(60), receive::<Request>(&mut tls)).await
                {
                    let response = state.answer(&peer, request).await;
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

    async fn answer(&self, peer: &str, request: Request) -> Response {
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
        let Some(binding) = self
            .exports
            .get(&(peer.to_owned(), proof.export.clone()))
            .cloned()
        else {
            return fail(404, "unavailable");
        };
        let peer = peer.to_owned();
        let generation = proof.generation;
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
        &self,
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
        let mut cached = link.socket.lock().await;
        let existing = cached.take();
        let result = timeout(DEADLINE, async {
            let request = Request {
                version: 1,
                proof: proof.clone(),
            };
            if let Some(mut socket) = existing
                && let Ok(response) = exchange(&mut socket, &request).await
            {
                return Ok((response, socket));
            }
            let tcp = TcpStream::connect(link.config.address).await?;
            let mut socket = self.connector.connect(link.tls_name.clone(), tcp).await?;
            if certificate_did(socket.get_ref().1.peer_certificates())? != link.config.source_did {
                return Err(io::Error::other("Unexpected peer identity"));
            }
            let response = exchange(&mut socket, &request).await?;
            Ok((response, socket))
        })
        .await;
        match result {
            Ok(Ok((reply, socket))) => {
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
                Ok(reply)
            }
            _ => Err(Failure::new(503, "Remote source is unavailable")),
        }
    }
}

async fn exchange(socket: &mut TlsStream<TcpStream>, request: &Request) -> io::Result<Response> {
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
    match peers.read(&app.space_name, &name, &actor.id, proof).await {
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
