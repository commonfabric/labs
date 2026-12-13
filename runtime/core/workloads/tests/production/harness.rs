use commonfabric_core_abi::Core;
use commonfabric_core_exec::{Datum, Reference, RowKey, Value, client::Event};
use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_server::{
    HostResult,
    auth::{Auth, Challenge, PROTOCOL, did},
    exec_core::{Bootstrap, ExecSpaceCore},
    http::{HttpConfig, PlanAssets, serve},
    protocol::*,
    queue::{Limits, Space, SpaceConfig, SpaceCore},
};
use commonfabric_core_store::{
    binding::{Row, Store, Work},
    schema::RelationKey,
};
use ed25519_dalek::SigningKey;
use futures_util::{SinkExt, StreamExt};
use std::{
    collections::BTreeMap,
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, mpsc},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::oneshot,
    time::timeout,
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

const LIMIT: Duration = Duration::from_secs(30);
const SPACE: &[u8] = b"production";
fn signer(i: u8) -> SigningKey {
    SigningKey::from_bytes(&[i; 32])
}
pub fn subject(i: u8) -> String {
    did(&signer(i).verifying_key())
}
pub fn datum(v: Value) -> Datum {
    Datum::new(v, LabelDictionary::new().public())
}
pub fn text(s: &str) -> Datum {
    datum(Value::Text(commonfabric_core_ir::plan::Text::from(s)))
}
pub fn record<const N: usize>(values: [Datum; N]) -> Datum {
    datum(Value::Record(fields(values)))
}
pub fn union(tag: u32, payload: Datum) -> Datum {
    datum(Value::Union { tag, payload })
}
fn fields<const N: usize>(values: [Datum; N]) -> BTreeMap<u32, Datum> {
    values
        .into_iter()
        .enumerate()
        .map(|(i, v)| (i as u32, v))
        .collect()
}
pub fn created(outcome: &Outcome) -> [u8; 32] {
    let Outcome::Committed { allocations } = outcome else {
        panic!("missing commitment")
    };
    assert_eq!(&allocations[..4], 1u32.to_le_bytes());
    allocations[44..].try_into().unwrap()
}

pub struct Module {
    pub dir: tempfile::TempDir,
    pub plan: ExecutablePlan,
    hash: PlanHash,
    instance: [u8; 32],
    lock: serde_json::Value,
    prefix: String,
    source: PathBuf,
}
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap()
}
impl Module {
    pub fn compile(entry: &str) -> Self {
        let source = root().join("base/pattern-language/survey").join(entry);
        let dir = tempfile::tempdir().unwrap();
        let lock_path = dir.path().join("instance.lock");
        let path = dir.path().join("instance.plan");
        assert!(
            Command::new("deno")
                .current_dir(root())
                .args(["run", "-A", "base/pattern-compiler/src/cli/compile.ts"])
                .arg(&source)
                .arg("--out-plan")
                .arg(&path)
                .arg("--init-lock")
                .arg(&lock_path)
                .status()
                .unwrap()
                .success()
        );
        let lock: serde_json::Value =
            serde_json::from_slice(&fs::read(lock_path).unwrap()).unwrap();
        let plan = decode_executable(&fs::read(path).unwrap()).unwrap();
        let hash = executable_hash(&plan).unwrap();
        let store = Store::open(dir.path().join("space.sqlite")).unwrap();
        let instance = *store
            .configured_instance(plan.header.lineage)
            .unwrap()
            .as_bytes();
        store.park().unwrap();
        let prefix = lock["relations"]["active"]
            .as_object()
            .unwrap()
            .keys()
            .find_map(|k| k.strip_suffix("/PerSpace"))
            .unwrap()
            .to_owned();
        Self {
            dir,
            plan,
            hash,
            instance,
            lock,
            prefix,
            source,
        }
    }
    pub fn recompile(&mut self, from: &str, to: &str) {
        let source = fs::read_to_string(&self.source).unwrap();
        assert!(source.contains(from));
        let edited = self.dir.path().join(self.source.file_name().unwrap());
        fs::write(&edited, source.replace(from, to)).unwrap();
        let path = self.dir.path().join("instance.plan");
        assert!(
            Command::new("deno")
                .current_dir(root())
                .args(["run", "-A", "base/pattern-compiler/src/cli/compile.ts"])
                .arg(edited)
                .arg("--lock")
                .arg(self.dir.path().join("instance.lock"))
                .arg("--out-plan")
                .arg(&path)
                .status()
                .unwrap()
                .success()
        );
        let plan = decode_executable(&fs::read(path).unwrap()).unwrap();
        assert_eq!(plan.header.lineage, self.plan.header.lineage);
        self.plan = plan;
        let hash = executable_hash(&self.plan).unwrap();
        assert_ne!(hash, self.hash);
        self.hash = hash;
    }
    pub fn output(&self, name: &str) -> u32 {
        self.lock["exports"]["active"][format!("output:{}.{}", self.prefix, name)]
            .as_u64()
            .unwrap() as u32
    }
    pub fn relation(&self, name: &str) -> u32 {
        let separator = if name.starts_with('/') { "" } else { "." };
        self.lock["relations"]["active"][format!("{}{separator}{name}", self.prefix)]
            .as_u64()
            .unwrap() as u32
    }
    pub fn field(&self, name: &str, field: &str) -> u32 {
        self.lock["fields"][self.relation(name).to_string()]["active"][field]
            .as_u64()
            .unwrap() as u32
    }
    pub fn reference(&self, name: &str, id: [u8; 32]) -> Datum {
        datum(Value::Reference(Reference::Row(RowKey {
            relation: RelationId(self.relation(name)),
            id: Id::from_bytes(id),
        })))
    }
    pub fn session_row(&self, viewer: u8) -> RowKey {
        let partition = u32::from_le_bytes(
            signer(viewer).verifying_key().to_bytes()[..4]
                .try_into()
                .unwrap(),
        )
        .max(1);
        commonfabric_core_exec::client::session_key(
            self.instance,
            RelationId(self.relation("/PerSession")),
            partition,
        )
    }
    pub fn database(&self) -> PathBuf {
        self.dir.path().join("space.sqlite")
    }
    pub fn rows(&self, name: &str) -> Vec<Row> {
        let store = Store::open(self.database()).unwrap();
        let rows = store
            .reader()
            .unwrap()
            .read(|s| {
                s.scan_relation(RelationKey {
                    lineage: self.plan.header.lineage,
                    relation: RelationId(self.relation(name)),
                })
            })
            .unwrap();
        store.park().unwrap();
        rows
    }
    fn bootstrap(&self) -> Bootstrap {
        let mut seed: Bootstrap = serde_json::from_value(if self.prefix.ends_with("Topics") {
            let f = self.field("/PerSpace", "profile");
            serde_json::json!({"rows":[{
                "relation": self.relation("/PerSpace"),
                "subject": subject(1),
                "fields": { (f.to_string()): {
                    "1": { "context": "principal" },
                    "0": { "context": "subject" }
                }},
                "attest": [f]
            }]})
        } else {
            serde_json::json!({"rows":[
                {
                    "relation": 3474901655_u32,
                    "fields": { "603295149": { "row": 540002363_u32 } },
                    "attest": [603295149_u32]
                },
                {
                    "relation": 540002363_u32,
                    "each_principal": true,
                    "fields": {
                        "393587729": { "context": "principal" },
                        "419965849": { "context": "subject" }
                    }
                }
            ]})
        })
        .unwrap();
        for suffix in ["/PerSpace", "/PerUser", "/PerSession"] {
            let r = self.relation(suffix);
            for (field, id) in self.lock["fields"][r.to_string()]["active"]
                .as_object()
                .unwrap()
            {
                for kind in ["input", "state"] {
                    let export = format!("{kind}:{}.{field}", self.prefix);
                    if let Some(i) = self.lock["exports"]["active"][&export].as_u64()
                        && self.plan.inputs.contains_key(&InputId(i as u32))
                    {
                        seed.inputs.push([i as u32, r, id.as_u64().unwrap() as u32]);
                    }
                }
            }
        }
        seed
    }
    pub fn event<const N: usize>(&self, id: u64, name: &str, args: [Datum; N]) -> Event {
        Event {
            subscription: 1,
            id: id.to_le_bytes().to_vec(),
            space: SPACE.to_vec(),
            instance: self.instance.to_vec(),
            plan: self.hash,
            handler: self.plan.interface.verbs[&VerbId(
                self.lock["exports"]["active"][format!("verb:{}.{name}", self.prefix)]
                    .as_u64()
                    .unwrap() as u32,
            )]
                .handler,
            target: None,
            causes: Default::default(),
            session_values: Default::default(),
            created_at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_millis() as f64,
            owning_row: None,
            arguments: fields(args),
            dependencies: vec![],
        }
    }
    pub async fn start(&self) -> Service {
        self.start_at(self.database()).await
    }
    pub async fn start_at(&self, database: PathBuf) -> Service {
        let auth = Auth::new(
            signer(255).verifying_key(),
            (1..=3).map(|i| signer(i).verifying_key()),
            0,
            LIMIT,
            32,
        )
        .unwrap();
        let plans = Arc::new(PlanAssets::load(&[self.dir.path().join("instance.plan")]).unwrap());
        let mut core = ExecSpaceCore::new(plans.clone(), auth.principals(), self.bootstrap());
        let (commit, work) = mpsc::channel();
        let (pause, gate) = mpsc::channel();
        core.observe_commits(move |n, w| {
            commit.send((n, w)).unwrap();
            if let Ok(go) = gate.try_recv() {
                let go: mpsc::Receiver<()> = go;
                go.recv_timeout(LIMIT).unwrap();
            }
        });
        let space = Space::start(
            SpaceConfig {
                id: SPACE.to_vec(),
                database,
                limits: Limits {
                    events_per_principal_instance_per_second: 1000,
                    ..Default::default()
                },
            },
            core,
        )
        .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (stop, rx) = oneshot::channel();
        let static_dir = self.dir.path().join("public");
        fs::create_dir_all(&static_dir).unwrap();
        let task = tokio::spawn(serve(
            listener,
            HttpConfig {
                static_dir,
                plans,
                auth,
            },
            space,
            async {
                let _ = rx.await;
            },
        ));
        Service {
            address,
            stop,
            task,
            work,
            pause,
            instance: self.instance,
            view: self
                .plan
                .views
                .iter()
                .find(|(_, v)| v.template.is_some())
                .map(|(id, _)| id.0)
                .unwrap_or_else(|| self.output("filedCount")),
        }
    }
}
pub struct Service {
    address: SocketAddr,
    stop: oneshot::Sender<()>,
    task: tokio::task::JoinHandle<HostResult<()>>,
    pub work: mpsc::Receiver<(usize, Work)>,
    pause: mpsc::Sender<mpsc::Receiver<()>>,
    instance: [u8; 32],
    view: u32,
}
impl Service {
    pub async fn socket(&self, viewer: u8) -> Socket {
        let mut request = format!("ws://{}/ws", self.address)
            .into_client_request()
            .unwrap();
        request
            .headers_mut()
            .insert("sec-websocket-protocol", PROTOCOL.parse().unwrap());
        let (mut socket, _) = connect_async(request).await.unwrap();
        let Some(Ok(Message::Text(challenge))) = socket.next().await else {
            panic!("challenge")
        };
        let challenge: Challenge = serde_json::from_str(&challenge).unwrap();
        socket
            .send(Message::Text(
                challenge
                    .proof(&signer(viewer), &subject(255))
                    .unwrap()
                    .into(),
            ))
            .await
            .unwrap();
        Socket {
            socket,
            frames: vec![],
            instance: self.instance,
            view: self.view,
        }
    }
    pub async fn finish(self) -> HostResult<()> {
        self.stop.send(()).unwrap();
        self.task.await.unwrap()
    }
    pub async fn stop(self) {
        self.finish().await.unwrap();
    }
}
pub struct Socket {
    pub socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    pub frames: Vec<Vec<u8>>,
    instance: [u8; 32],
    view: u32,
}
impl Socket {
    pub async fn receive(&mut self) -> ServerMessage {
        let message = timeout(LIMIT, self.socket.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let Message::Binary(data) = message else {
            panic!("unexpected {message:?}")
        };
        let reply = ServerMessage::decode(&data).unwrap();
        self.frames.push(data.to_vec());
        reply
    }
    pub async fn send(&mut self, request: ClientMessage) {
        self.socket
            .send(Message::Binary(request.encode().unwrap().into()))
            .await
            .unwrap()
    }
    pub async fn submit(&mut self, event: Event) {
        let request = ClientMessage::decode(&Core::encode_event(&event).unwrap()).unwrap();
        self.send(request).await;
    }
    pub async fn frame(&mut self) -> FrameMessage {
        let ServerMessage::Frame(frame) = self.receive().await else {
            panic!("expected frame")
        };
        frame
    }
    pub async fn outcome(&mut self, event: Event) -> Outcome {
        let id = event.id.clone();
        self.submit(event).await;
        let f = self.frame().await;
        assert_eq!(f.outcomes.len(), 1);
        assert_eq!(f.outcomes[0].client_event_id, id);
        f.outcomes.into_iter().next().unwrap().kind
    }
    pub async fn commit(&mut self, event: Event) -> Outcome {
        let outcome = self.outcome(event).await;
        assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
        outcome
    }
    pub async fn subscribe(&mut self, request_id: u32) {
        self.subscribe_view(1, request_id, self.view).await;
    }
    pub async fn subscribe_view(&mut self, sub_id: u32, request_id: u32, view: u32) {
        self.send(ClientMessage::Subscribe(SubscribeMessage {
            sub_id,
            request_id,
            space: SPACE.to_vec(),
            instance: self.instance.to_vec(),
            view,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 100,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
        }))
        .await;
        let reply = self.receive().await;
        assert!(matches!(reply, ServerMessage::First(_)), "{reply:?}");
    }
}

impl Service {
    /// Holds the worker at a durability notification while the socket queues
    /// the next turn. A pong acknowledges admission of every preceding frame.
    pub async fn batch(
        &self,
        socket: &mut Socket,
        barrier: Event,
        events: Vec<Event>,
    ) -> (FrameMessage, Work) {
        while self.work.try_recv().is_ok() {}
        let (resume, wait) = mpsc::channel();
        self.pause.send(wait).unwrap();
        socket.submit(barrier).await;
        let (n, _) = tokio::task::block_in_place(|| self.work.recv_timeout(LIMIT).unwrap());
        assert_eq!(n, 1);
        let expected = events.len();
        for event in events {
            socket.submit(event).await;
        }
        socket
            .socket
            .send(Message::Ping(vec![1].into()))
            .await
            .unwrap();
        assert_eq!(
            timeout(LIMIT, socket.socket.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap(),
            Message::Pong(vec![1].into())
        );
        resume.send(()).unwrap();
        assert_eq!(socket.frame().await.outcomes.len(), 1);
        let frame = socket.frame().await;
        let (n, work) = self.work.recv_timeout(LIMIT).unwrap();
        assert_eq!(n, expected);
        assert_eq!(frame.outcomes.len(), n);
        (frame, work)
    }
}
impl Module {
    pub fn add(&self, id: u64, title: &str) -> Event {
        self.event(id, "addOption", [record([text(title)])])
    }
    pub fn cast(&self, id: u64, option: [u8; 32], mark: u32) -> Event {
        self.event(
            id,
            "cast",
            [datum(Value::Enum(mark)), self.reference("options", option)],
        )
    }
    pub fn assert_incompatible(&self) {
        let mut seed = self.bootstrap();
        seed.inputs.pop().unwrap();
        let assets = Arc::new(PlanAssets::load(&[self.dir.path().join("instance.plan")]).unwrap());
        self.expect_refusal(assets, seed);
        let mut incompatible = self.plan.clone();
        let relation = &mut incompatible
            .relations
            .get_mut(&RelationId(self.relation("options")))
            .unwrap();
        relation.scope = Scope::PerUser;
        let path = self.dir.path().join("incompatible.plan");
        fs::write(&path, encode_executable(&incompatible).unwrap()).unwrap();
        let assets = Arc::new(PlanAssets::load(&[path]).unwrap());
        self.expect_refusal(assets, self.bootstrap());
    }
    fn expect_refusal(&self, assets: Arc<PlanAssets>, seed: Bootstrap) {
        let mut core = ExecSpaceCore::new(
            assets,
            (1..=3)
                .map(|i| {
                    commonfabric_core_store::events::PrincipalId(
                        signer(i).verifying_key().to_bytes(),
                    )
                })
                .collect(),
            seed,
        );
        let mut store = Store::open(self.database()).unwrap();
        let error = core.open(&mut store).unwrap_err();
        assert!(
            error.to_string().contains("Incompatible installed"),
            "{error}"
        );
        assert_eq!(store.take_work().rows_written, 0);
        store.park().unwrap();
    }
    pub fn wasm(&self, frames: &[Vec<u8>]) -> Vec<String> {
        let path = self.dir.path().join("deliveries");
        let mut bytes = (frames.len() as u32).to_le_bytes().to_vec();
        for frame in frames {
            bytes.extend_from_slice(&(frame.len() as u32).to_le_bytes());
            bytes.extend_from_slice(frame);
        }
        fs::write(&path, bytes).unwrap();
        let core = root().join("runtime/core");
        assert!(
            Command::new("cargo")
                .current_dir(&core)
                .args([
                    "build",
                    "--locked",
                    "-p",
                    "commonfabric-core-wasm",
                    "--target",
                    "wasm32-unknown-unknown",
                    "--profile",
                    "wasm-release"
                ])
                .status()
                .unwrap()
                .success()
        );
        let output = Command::new("deno")
            .current_dir(root())
            .args([
                "run",
                "--allow-read",
                "runtime/core/workloads/tests/production/render.ts",
            ])
            .arg(&path)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    }
}
