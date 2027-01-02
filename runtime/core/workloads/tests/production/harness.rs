use crate::support::{LIMIT, SPACE, Server, Wire, installed};
use commonfabric_core_abi::Core;
use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, LockMode, PlanLock, collect_modules, compile_in_process,
};
use commonfabric_core_exec::{Datum, Reference, RowKey, Value, client::Event};
use commonfabric_core_identity::SigningKey;
use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_server::{
    exec_core::{Bootstrap, ExecSpaceCore},
    http::PlanAssets,
    protocol::*,
    queue::SpaceCore,
};
use commonfabric_core_store::{
    binding::{Row, Store},
    schema::RelationKey,
};
use futures_util::{SinkExt, StreamExt};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;

fn signer(i: u8) -> SigningKey {
    SigningKey::from_seed(&[i; 32])
}
pub fn subject(i: u8) -> String {
    signer(i).did().to_string()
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
        let base = source.parent().unwrap();
        let entry_name = source.file_name().unwrap().to_str().unwrap();
        let modules = collect_modules(entry_name, |name| {
            let path = base.join(name);
            if path.is_file() {
                fs::read_to_string(path).map(Some)
            } else {
                Ok(None)
            }
        })
        .unwrap();
        let request = CompileRequest {
            entry: entry_name.to_owned(),
            modules,
            lock: None,
            lock_mode: LockMode::Init,
            limits: Default::default(),
            edits: Default::default(),
        };
        let CompileResponse::Analyzed {
            executable: Some(output),
            ..
        } = compile_in_process(&request)
        else {
            panic!("failed to compile {entry}");
        };
        let lock_json = output.updated_lock.to_json().unwrap();
        fs::write(&lock_path, &lock_json).unwrap();
        fs::write(dir.path().join("instance.plan"), &output.plan_bytes).unwrap();
        let lock: serde_json::Value = serde_json::from_str(&lock_json).unwrap();
        let plan = decode_executable(&output.plan_bytes).unwrap();
        let hash = executable_hash(&plan).unwrap();
        installed::create(dir.path(), SPACE, &signer(1), &plan);
        let store = Store::open(installed::path(dir.path(), SPACE)).unwrap();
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
    fn variant(&self, from: &str, to: &str) -> Vec<u8> {
        let source = fs::read_to_string(&self.source).unwrap();
        assert!(source.contains(from));
        let base = self.source.parent().unwrap();
        let entry_name = self.source.file_name().unwrap().to_str().unwrap();
        let replaced = source.replace(from, to);
        let modules = collect_modules(entry_name, |name| {
            if name == entry_name {
                return Ok(Some(replaced.clone()));
            }
            let path = base.join(name);
            if path.is_file() {
                fs::read_to_string(path).map(Some)
            } else {
                Ok(None)
            }
        })
        .unwrap();
        let previous =
            PlanLock::parse(&fs::read_to_string(self.dir.path().join("instance.lock")).unwrap())
                .unwrap();
        let request = CompileRequest {
            entry: entry_name.to_owned(),
            modules,
            lock: Some(previous),
            lock_mode: LockMode::Check,
            limits: Default::default(),
            edits: Default::default(),
        };
        let CompileResponse::Analyzed {
            executable: Some(output),
            ..
        } = compile_in_process(&request)
        else {
            panic!("failed to recompile {}", self.source.display());
        };
        output.plan_bytes
    }
    pub fn recompile(&mut self, from: &str, to: &str) {
        let bytes = self.variant(from, to);
        fs::write(self.dir.path().join("instance.plan"), &bytes).unwrap();
        let plan = decode_executable(&bytes).unwrap();
        assert_eq!(plan.header.lineage, self.plan.header.lineage);
        self.plan = plan;
        let hash = executable_hash(&self.plan).unwrap();
        assert_ne!(hash, self.hash);
        self.hash = hash;
    }
    pub fn output(&self, name: &str) -> u32 {
        self.lock["views"]["active"]
            .get(format!("{}.{}", self.prefix, name))
            .or_else(|| {
                self.lock["exports"]["active"].get(format!("output:{}.{}", self.prefix, name))
            })
            .and_then(|v| v.as_u64())
            .unwrap() as u32
    }
    pub fn relation(&self, name: &str) -> u32 {
        self.known_relation(name).unwrap()
    }
    fn known_relation(&self, name: &str) -> Option<u32> {
        let separator = if name.starts_with('/') { "" } else { "." };
        self.lock["relations"]["active"][format!("{}{separator}{name}", self.prefix)]
            .as_u64()
            .map(|id| id as u32)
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
        let partition =
            u32::from_le_bytes(signer(viewer).did().digest()[..4].try_into().unwrap()).max(1);
        commonfabric_core_exec::client::session_key(
            self.instance,
            RelationId(self.relation("/PerSession")),
            partition,
        )
    }
    pub fn database(&self) -> PathBuf {
        installed::path(self.dir.path(), SPACE)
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
    pub fn rows_by_id(&self, relation: u32) -> Vec<Row> {
        let store = Store::open(self.database()).unwrap();
        let rows = store
            .reader()
            .unwrap()
            .read(|s| {
                s.scan_relation(RelationKey {
                    lineage: self.plan.header.lineage,
                    relation: RelationId(relation),
                })
            })
            .unwrap();
        store.park().unwrap();
        rows
    }
    pub fn profile_relation_and_principal_field(&self) -> Option<(u32, u32)> {
        let per_space = self.relation("/PerSpace");
        let f = self.field("/PerSpace", "profile");
        let mut ty = self.plan.relations[&RelationId(per_space)].fields[&FieldId(f)]
            .ty
            .ty;
        if let TypeDef::Optional { value } = self.plan.types[ty.0 as usize] {
            ty = value;
        }
        let TypeDef::Reference {
            kind: RefKind::RowRef { row_type },
        } = self.plan.types[ty.0 as usize]
        else {
            return None;
        };
        let profile_rel = *self
            .plan
            .relations
            .iter()
            .find(|(_, rel)| rel.row_type == row_type)?
            .0;
        let principal_field =
            self.lock["fields"][profile_rel.0.to_string()]["active"]["principal"].as_u64()? as u32;
        Some((profile_rel.0, principal_field))
    }
    fn bootstrap(&self) -> Bootstrap {
        let mut seed: Bootstrap = serde_json::from_value(if self.prefix.ends_with("Topics") {
            let per_space = self.relation("/PerSpace");
            let f = self.field("/PerSpace", "profile");
            let mut ty = self.plan.relations[&RelationId(per_space)].fields[&FieldId(f)]
                .ty
                .ty;
            if let TypeDef::Optional { value } = self.plan.types[ty.0 as usize] {
                ty = value;
            }
            if let TypeDef::Reference {
                kind: RefKind::RowRef { row_type },
            } = self.plan.types[ty.0 as usize]
            {
                let profile_rel = *self
                    .plan
                    .relations
                    .iter()
                    .find(|(_, rel)| rel.row_type == row_type)
                    .expect("missing topics profile relation")
                    .0;
                let fields = &self.lock["fields"][profile_rel.0.to_string()]["active"];
                let principal_field = fields["principal"].as_u64().unwrap().to_string();
                let name_field = fields
                    .get("displayName")
                    .or_else(|| fields.get("name"))
                    .and_then(|v| v.as_u64())
                    .unwrap()
                    .to_string();
                serde_json::json!({"rows":[
                    {
                        "relation": per_space,
                        "subject": subject(1),
                        "fields": { (f.to_string()): { "row": profile_rel.0 } },
                        "attest": [f]
                    },
                    {
                        "relation": profile_rel.0,
                        "subject": subject(1),
                        "fields": {
                            (principal_field): { "context": "principal" },
                            (name_field): { "context": "subject" }
                        }
                    }
                ]})
            } else {
                serde_json::json!({"rows":[{
                    "relation": per_space,
                    "subject": subject(1),
                    "fields": { (f.to_string()): {
                        "1": { "context": "principal" },
                        "0": { "context": "subject" }
                    }},
                    "attest": [f]
                }]})
            }
        } else if let Some(per_user) = self.known_relation("/PerUser") {
            let profile_field = self.field("/PerUser", "profile");
            let mut ty = self.plan.relations[&RelationId(per_user)].fields[&FieldId(profile_field)]
                .ty
                .ty;
            if let TypeDef::Optional { value } = self.plan.types[ty.0 as usize] {
                ty = value;
            }
            let TypeDef::Reference {
                kind: RefKind::RowRef { row_type },
            } = self.plan.types[ty.0 as usize]
            else {
                panic!("expected row reference for lunch-poll profile field");
            };
            let profile_rel = *self
                .plan
                .relations
                .iter()
                .find(|(_, rel)| rel.row_type == row_type)
                .expect("missing profile relation")
                .0;
            let fields = &self.lock["fields"][profile_rel.0.to_string()]["active"];
            let principal_field = fields["principal"].as_u64().unwrap().to_string();
            let name_field = fields["name"].as_u64().unwrap().to_string();
            serde_json::json!({"rows":[
                {
                    "relation": per_user,
                    "fields": { (profile_field.to_string()): { "row": profile_rel.0 } },
                    "attest": [profile_field]
                },
                {
                    "relation": profile_rel.0,
                    "each_principal": true,
                    "fields": {
                        (principal_field): { "context": "principal" },
                        (name_field): { "context": "subject" }
                    }
                }
            ]})
        } else {
            serde_json::json!({"rows":[]})
        })
        .unwrap();
        for suffix in ["/PerSpace", "/PerUser", "/PerSession"] {
            let Some(r) = self.known_relation(suffix) else {
                continue;
            };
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
            id: u128::from(id).to_le_bytes().to_vec(),
            space: installed::id(SPACE).to_vec(),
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
            spare_values: Default::default(),
            created_at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_millis() as f64,
            owning_row: None,
            provenance: Default::default(),
            arguments: fields(args),
            dependencies: vec![],
        }
    }
    pub async fn start(&self) -> Service {
        let assets = PlanAssets::load(&[self.dir.path().join("instance.plan")]).unwrap();
        installed::seed(
            self.dir.path(),
            SPACE,
            &self.plan,
            assets,
            &[1, 2, 3],
            self.bootstrap(),
        );
        self.start_at(self.dir.path()).await
    }
    pub async fn start_at(&self, root: &Path) -> Service {
        Service {
            server: Server::start(root).await,
            instance: self.instance,
            view: self.lock["views"]["active"]
                .get(format!("{}.[UI]", self.prefix))
                .and_then(|v| v.as_u64())
                .map(|v| v as u32)
                .or_else(|| {
                    self.plan
                        .interface
                        .outputs
                        .iter()
                        .find(|(id, out)| {
                            out.name.current.index_key() == b"[UI]"
                                && self
                                    .plan
                                    .views
                                    .get(id)
                                    .is_some_and(|v| v.template.is_some())
                        })
                        .map(|(id, _)| id.0)
                })
                .or_else(|| {
                    self.plan
                        .views
                        .iter()
                        .find(|(_, v)| {
                            v.template.is_some()
                                && self.plan.queries[&v.query].parameters.is_empty()
                        })
                        .map(|(id, _)| id.0)
                })
                .unwrap_or_else(|| self.output("filedCount")),
        }
    }
}
pub struct Service {
    server: Server,
    instance: [u8; 32],
    view: u32,
}
impl Service {
    pub async fn socket(&self, viewer: u8) -> Socket {
        Socket {
            socket: self.server.connect(&signer(viewer)).await,
            frames: vec![],
            instance: self.instance,
            view: self.view,
        }
    }
    pub async fn stop(self) {
        self.server.stop().await;
    }
}
pub struct Socket {
    pub socket: Wire,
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
            space: installed::id(SPACE).to_vec(),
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
            session_values: vec![],
        }))
        .await;
        let reply = self.receive().await;
        assert!(matches!(reply, ServerMessage::First(_)), "{reply:?}");
    }
}

impl Socket {
    /// Pipelines events up to the session mailbox capacity and checks their
    /// settlement order across deliveries of any size.
    pub async fn pipeline(&mut self, events: Vec<Event>) -> Vec<EventOutcome> {
        // The multiplexed socket closes a session whose 32-entry mailbox
        // overflows. Keep the pipeline full as earlier outcomes arrive.
        let mut ids = Vec::new();
        let mut outcomes = Vec::new();
        for event in events {
            while ids.len() == outcomes.len() + 32 {
                outcomes.extend(self.frame().await.outcomes);
            }
            ids.push(event.id.clone());
            self.submit(event).await;
        }
        while outcomes.len() < ids.len() {
            outcomes.extend(self.frame().await.outcomes);
        }
        assert!(outcomes.iter().map(|o| &o.client_event_id).eq(&ids));
        outcomes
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
        // A scan of per-user options needs server confirmation. Compile the
        // bindings for that scope so the plan reaches the storage check.
        let bytes = self.variant("options: PerSpace<", "options: PerUser<");
        let incompatible = decode_executable(&bytes).unwrap();
        assert_eq!(incompatible.header.lineage, self.plan.header.lineage);
        assert_eq!(
            incompatible.relations[&RelationId(self.relation("options"))].scope,
            Scope::PerUser
        );
        let path = self.dir.path().join("incompatible.plan");
        fs::write(&path, bytes).unwrap();
        let assets = Arc::new(PlanAssets::load(&[path]).unwrap());
        self.expect_refusal(assets, self.bootstrap());
    }
    fn expect_refusal(&self, assets: Arc<PlanAssets>, seed: Bootstrap) {
        let mut core = ExecSpaceCore::new(
            assets,
            (1..=3)
                .map(|i| commonfabric_core_store::events::PrincipalId(signer(i).did().digest()))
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
