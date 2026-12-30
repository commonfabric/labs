//! A gated server for tests, with real files, sockets and signatures.

use std::{
    collections::BTreeSet,
    net::{Ipv4Addr, SocketAddr},
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use commonfabric_core_abi::{peer::*, source::SourceBundle};
use commonfabric_core_client::{
    Address, Client, Condition, Credentials, Entity, Journal, Save, Surface, parse_lenient,
};
use commonfabric_core_exec::space_instance::Role;
use commonfabric_core_identity::{DelegationId, MlDsa65Did, SigningKey, Target};
use commonfabric_core_server::{
    HostResult,
    auth::{Auth, did},
    directory::{CreationPolicy, remote::RemoteView},
    http::serve_directory,
    interconnect::{
        self, GateRefusal, GateTable, Interconnect, InterconnectGate, SessionBinding, SpaceControl,
        SpaceLocation, WritePermit,
    },
    lifecycle::{
        SessionConfig,
        chain::{Policy, Revocations},
        open_bytes,
    },
    peer_protocol::{PeerAcceptor, PeerSource},
};
use futures_util::future::BoxFuture;
use serde_json::{Value as Json, json};
use tokio::{
    net::TcpListener,
    sync::{oneshot, watch},
    task::JoinHandle,
    time::timeout,
};

/// Bounds a wait that only a failure would reach.
pub const LIMIT: Duration = Duration::from_secs(60);

/// The default deployment for the test hosts.
pub const DEPLOYMENT: u8 = 99;

pub const OWNER: u8 = 1;

pub fn key(n: u8) -> SigningKey {
    SigningKey::from_seed(&[n; 32])
}

pub fn id(n: u8) -> [u8; 32] {
    key(n).did().digest()
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

#[derive(Default)]
pub struct Records(std::sync::Mutex<Vec<Target>>);

impl Revocations for Records {
    fn revoked(&self, _: &MlDsa65Did, id: DelegationId, delegate: &MlDsa65Did) -> Option<bool> {
        let records = self.0.lock().unwrap();
        Some(
            records.contains(&Target::Id(id))
                || records.contains(&Target::Delegate(delegate.clone())),
        )
    }

    fn record(&self, _: &MlDsa65Did, target: &Target) -> HostResult<()> {
        self.0.lock().unwrap().push(target.clone());
        Ok(())
    }
}

/// Opens each space at epoch 1 when a client first acts on it, because the
/// client draws a new space's key. Afterwards the test sets the table.
#[derive(Default)]
pub struct Gate {
    pub table: GateTable,
    pub seen: std::sync::Mutex<BTreeSet<String>>,
    /// The spaces that have moved to another server.
    pub moved: std::sync::Mutex<BTreeSet<String>>,
}

impl std::ops::Deref for Gate {
    type Target = GateTable;
    fn deref(&self) -> &GateTable {
        &self.table
    }
}

impl Gate {
    /// Forgets `space`, which has moved to another server.
    pub fn depart(&self, space: &str) {
        self.moved.lock().unwrap().insert(space.to_owned());
        self.table.forget(space);
    }
}

impl InterconnectGate for Gate {
    fn check(&self, space: &str, epoch: u64) -> Result<(), GateRefusal> {
        self.table.check(space, epoch)
    }

    fn admit_write(&self, space: &str, epoch: u64) -> Result<WritePermit, GateRefusal> {
        self.table.admit_write(space, epoch)
    }

    fn admit_local(&self, space: &str) -> Result<WritePermit, GateRefusal> {
        if self.seen.lock().unwrap().insert(space.to_owned()) {
            self.table.open(space, 1);
        }
        self.table.admit_local(space)
    }

    fn changes(&self, space: &str) -> watch::Receiver<()> {
        self.table.changes(space)
    }

    fn drained<'a>(&'a self, space: &str) -> BoxFuture<'a, ()> {
        self.table.drained(space)
    }

    fn space_location(&self, space: &str) -> SpaceLocation {
        if self.moved.lock().unwrap().contains(space) {
            SpaceLocation::Elsewhere
        } else {
            SpaceLocation::Unknown
        }
    }
}

/// A gated directory that serves clients on a socket and peers on streams.
pub struct Host {
    pub addr: SocketAddr,
    pub deployment: u8,
    /// The authority that sessions open at.
    pub authority: String,
    /// Where routers connect, and with what.
    pub router: (SocketAddr, quinn::ClientConfig),
    pub spaces: SpaceControl,
    pub gate: Arc<Gate>,
    pub records: Arc<Records>,
    pub peers: PeerAcceptor,
    pub stop: oneshot::Sender<()>,
    pub task: JoinHandle<HostResult<()>>,
    pub dir: tempfile::TempDir,
}

/// An installed instance, and the space that holds it.
#[derive(Clone)]
pub struct Installed {
    pub base: Address,
    pub instance: Address,
}

impl Installed {
    pub fn space(&self) -> [u8; 32] {
        self.name().parse::<MlDsa65Did>().unwrap().digest()
    }

    pub fn name(&self) -> &str {
        self.base.space().unwrap()
    }

    pub fn row(&self) -> [u8; 32] {
        let Some(Entity::Row(row)) = self.instance.entity() else {
            panic!("{}", self.instance)
        };
        *row
    }
}

/// The interconnect that gives the directory its gate, and the configuration
/// of a router that it trusts.
pub fn interconnect(gate: Arc<Gate>) -> (Interconnect, quinn::ClientConfig) {
    let generate = || rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P384_SHA384).unwrap();
    let mut params = rcgen::CertificateParams::new(vec![]).unwrap();
    params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    let key = generate();
    let mut roots = rustls::RootCertStore::empty();
    roots
        .add(params.self_signed(&key).unwrap().der().clone())
        .unwrap();
    let issuer = rcgen::Issuer::new(params, key);
    let issue = |name: &str, usage| {
        let mut params = rcgen::CertificateParams::new(vec![name.to_owned()]).unwrap();
        params
            .distinguished_name
            .push(rcgen::DnType::CommonName, name);
        params.extended_key_usages = vec![usage];
        let key = generate();
        let cert = params.signed_by(&key, &issuer).unwrap().der().clone();
        let key = rustls::pki_types::PrivatePkcs8KeyDer::from(key.serialize_der());
        (vec![cert], key.into())
    };
    let (chain, key) = issue("host.test", rcgen::ExtendedKeyUsagePurpose::ServerAuth);
    let transport = interconnect::transport(1 << 20, 8 << 20, 64);
    let config = interconnect::server_config(chain, key, roots.clone(), transport).unwrap();
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
    let bound = Interconnect::bind(address, config, gate).unwrap();

    let provider = rustls::crypto::CryptoProvider {
        kx_groups: vec![rustls::crypto::aws_lc_rs::kx_group::SECP384R1MLKEM1024],
        ..rustls::crypto::aws_lc_rs::default_provider()
    };
    let (chain, key) = issue("router.test", rcgen::ExtendedKeyUsagePurpose::ClientAuth);
    let mut tls = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_root_certificates(roots)
        .with_client_auth_cert(chain, key)
        .unwrap();
    tls.alpn_protocols = vec![interconnect::ALPN.to_vec()];
    let crypto = quinn::crypto::rustls::QuicClientConfig::try_from(tls).unwrap();
    let mut client = quinn::ClientConfig::new(Arc::new(crypto));
    // A test can wait longer for an answer than an idle connection lasts.
    let mut transport = quinn::TransportConfig::default();
    transport.keep_alive_interval(Some(Duration::from_secs(5)));
    client.transport_config(Arc::new(transport));
    (bound, client)
}

impl Host {
    pub async fn start() -> Self {
        Self::start_with(None, None).await
    }

    /// Serves at `authority` in place of the listen address, and reads other
    /// servers through `remote`.
    pub async fn start_with(authority: Option<&str>, remote: Option<Arc<dyn RemoteView>>) -> Self {
        Self::start_in(tempfile::tempdir().unwrap(), authority, remote).await
    }

    /// Serves the spaces that `dir` holds.
    pub async fn start_in(
        dir: tempfile::TempDir,
        authority: Option<&str>,
        remote: Option<Arc<dyn RemoteView>>,
    ) -> Self {
        Self::on_deployment(dir, authority, remote, DEPLOYMENT).await
    }

    /// Starts a node with the deployment key that its clients and peers use.
    pub async fn on_deployment(
        dir: tempfile::TempDir,
        authority: Option<&str>,
        remote: Option<Arc<dyn RemoteView>>,
        deployment: u8,
    ) -> Self {
        let public = dir.path().join("public");
        std::fs::create_dir_all(&public).unwrap();
        let gate = Arc::new(Gate::default());
        let records = Arc::new(Records::default());
        let (peers, source) = PeerSource::new(key(deployment).did().clone());
        let (interconnect, router) = interconnect(gate.clone());
        let router = (interconnect.local_addr().unwrap(), router);
        let spaces = interconnect.spaces();
        let mut auth = Auth::new(
            key(deployment),
            SessionConfig {
                authority: authority.map(str::to_owned),
                delegations: Some(Policy {
                    represents_ms: 120_000,
                    reads_for_ms: 120_000,
                    acts_for_ms: 120_000,
                    revocations: records.clone(),
                }),
                ..Default::default()
            },
        )
        .unwrap()
        .with_interconnect(interconnect)
        .with_peer_source(source);
        if let Some(remote) = remote {
            auth = auth.with_remote_view(remote);
        }
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, done) = oneshot::channel();
        let task = tokio::spawn(serve_directory(
            listener,
            public,
            auth,
            dir.path().join("directory"),
            CreationPolicy {
                creators: [(did(&id(OWNER)), 5)].into(),
                ..Default::default()
            },
            commonfabric_core_server::compile::CompileConfig {
                mode: commonfabric_core_server::compile::CompileMode::InProcess,
                ..Default::default()
            },
            async {
                let _ = done.await;
            },
        ));
        Self {
            addr,
            deployment,
            authority: authority.map_or_else(|| addr.to_string(), str::to_owned),
            router,
            spaces,
            gate,
            records,
            peers,
            stop,
            task,
            dir,
        }
    }

    /// Stops the server, and returns the directory that holds its spaces.
    pub async fn stop(self) -> tempfile::TempDir {
        self.stop.send(()).unwrap();
        timeout(LIMIT, self.task).await.unwrap().unwrap().unwrap();
        self.dir
    }

    pub async fn client(&self, n: u8) -> Client {
        Client::connect(
            // A server with another authority admits this name as well.
            &format!("ws://localhost:{}", self.addr.port()),
            Arc::new(Credentials {
                signer: key(n),
                chain: vec![],
                scope: None,
                deployment: Some(key(self.deployment).did().clone()),
            }),
            Journal(self.dir.path().join(format!("journal-{n}"))),
            None,
        )
        .await
        .unwrap()
    }

    /// Creates a space that holds an instance of `source`. Its events use the
    /// identifiers from `n` to `n + 2`.
    pub async fn install(&self, client: &mut Client, n: u8, source: &str) -> Installed {
        let created = client.create(false, None, [n; 32]).await.unwrap();
        let base = parse_lenient(created["space_instance"].as_str().unwrap(), None).unwrap();
        self.instance(client, &base, n + 1, source).await
    }

    /// Creates an instance of `source` in the space `base`. Its events use the
    /// identifiers `n` and `n + 1`.
    pub async fn instance(
        &self,
        client: &mut Client,
        base: &Address,
        n: u8,
        source: &str,
    ) -> Installed {
        let made = self.instance_with(client, base, n, source, json!({}));
        made.await.0
    }

    /// Creates an instance whose inputs `bindings` have the values given by
    /// name. Returns the lock of the instance's plan too.
    pub async fn instance_with(
        &self,
        client: &mut Client,
        base: &Address,
        n: u8,
        source: &str,
        bindings: Json,
    ) -> (Installed, Json) {
        let saved = self.save(client, base, n, source).await;
        let lock: Json = serde_json::from_str(saved["lock"].as_str().unwrap()).unwrap();
        let mut inputs = serde_json::Map::new();
        for (name, value) in bindings.as_object().unwrap() {
            inputs.insert(input(&lock, name).to_string(), value.clone());
        }
        let args = json!({"lineage": saved["lineage"], "bindings": inputs, "root": false});
        let reply = call(client, &format!("{base}/instantiate"), args, n + 1).await;
        let installed = Installed {
            instance: parse_lenient(reply["instance"].as_str().unwrap(), None).unwrap(),
            base: base.clone(),
        };
        (installed, lock)
    }

    pub async fn save(&self, client: &mut Client, base: &Address, n: u8, source: &str) -> Json {
        let save = Save {
            bundle: SourceBundle {
                entry: "main.tsx".into(),
                modules: [("main.tsx".into(), source.replace("OWNER", &did(&id(OWNER))))].into(),
                lock: None,
            },
            condition: Condition::First,
            check: false,
            update_lock: false,
            edits: vec![],
            event_id: [n; 32],
        };
        let saved = client.send_save(base, save).await.unwrap();
        assert_eq!(saved["status"], "committed", "{saved}");
        saved
    }

    /// The public key of the space of `installed`. The client that created the
    /// space keeps it.
    pub fn space_key(&self, installed: &Installed) -> Vec<u8> {
        let kept = format!("journal-{OWNER}/{}.space", hex::encode(installed.space()));
        std::fs::read(self.dir.path().join(kept)).unwrap()
    }

    /// The evidence a router gives the consumer server for `viewer`.
    pub fn evidence(&self, viewer: u8) -> ForwardedSession {
        self.opened_on(viewer, &self.authority, self.deployment)
    }

    /// Evidence of a session that `viewer` opened at `authority` on `server`.
    pub fn opened_on(&self, viewer: u8, authority: &str, server: u8) -> ForwardedSession {
        let (signer, server) = (key(viewer), did(&id(server)));
        let (challenge, nonce) = ([0x41; 16], [0x42; 16]);
        let statement = open_bytes(&challenge, &server, authority);
        let signature = signer.try_sign_cose(&statement).unwrap();
        ForwardedSession {
            principal: id(viewer),
            binding: Binding {
                slot: 1,
                anchor: commonfabric_core_identity::session_anchor(
                    &server,
                    &challenge,
                    &nonce,
                    signer.public_key(),
                ),
                render_validity_ms: 60_000,
                public_key: signer.public_key().to_vec(),
            },
            binding_proof: SessionBinding::encode_open_proof(
                &server, authority, &challenge, &nonce, &signature,
            )
            .unwrap(),
            delegation: None,
            authority: authority.to_owned(),
        }
    }
}

pub async fn call(client: &mut Client, verb: &str, args: Json, n: u8) -> Json {
    let verb = parse_lenient(verb, None).unwrap();
    let reply = client
        .call(&verb, args, [n; 32], &mut |_| Ok(true))
        .await
        .unwrap();
    assert_eq!(reply["status"], "committed", "{reply}");
    reply
}

/// Calls a space verb that a person reviews before it is sent.
pub async fn administer(client: &mut Client, verb: &str, args: Json, n: u8) {
    let verb = parse_lenient(verb, None).unwrap();
    let reply = client
        .call_reviewed(&verb, args, [n; 32], Surface::Native, &mut |_| Ok(true))
        .await
        .unwrap()
        .json;
    assert_eq!(reply["status"], "committed", "{reply}");
}

/// The number of the input `name` of the pattern that `lock` belongs to.
pub fn input(lock: &Json, name: &str) -> u64 {
    let exports = lock["exports"]["active"].as_object().unwrap();
    let mut inputs = exports
        .iter()
        .filter(|(path, _)| path.starts_with("input:entry#"));
    let found = inputs.find(|(path, _)| path.rsplit('.').next() == Some(name));
    found.unwrap().1.as_u64().unwrap()
}

/// Gives `person` a role in the space of `installed`.
pub async fn grant(client: &mut Client, installed: &Installed, person: u8, role: Role, n: u8) {
    let args = json!({"subject": hex::encode(id(person)), "role": role as u8});
    administer(client, &format!("{}/grant", installed.base), args, n).await;
}
