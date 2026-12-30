//! The parent controls the clock and relay. Every server has its own keys,
//! file-backed stores and executor. Private control pipes provision the pins
//! and a fresh pair secret. Only the TCP connections carry peer traffic.

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[path = "../src/peers/proxy.rs"]
mod proxy;

use std::{
    collections::{BTreeMap, BTreeSet},
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use commonfabric_core_abi::session::{ClientKind, Closing, Open};
use commonfabric_core_exec::{
    across::Export,
    instances::{Field, Shape},
    mirror::{Display, Reader, RepairRequest, Scope as PeerScope, Token},
    remote::{
        Failure::{Refusal, Unavailable},
        Key, LeasePolicy, Missing, Outcome, RemoteField, RemoteStageRequest, RemoteStageResponse,
        Stage,
    },
};
use commonfabric_core_identity::{
    Delegation, Kind as LinkKind, MlDsa65Did, Revocation, Scope as LinkScope, SigningKey, Target,
};
use commonfabric_core_ir::plan::*;
use commonfabric_core_kernel::{FactoredLabel, IntegrityAtom, IntegrityPattern, Label};
use commonfabric_core_server::{
    auth::random_key,
    lifecycle::chain::{self, Policy},
    peers::*,
};
use commonfabric_core_store::{
    binding::{self, Row, Store},
    events::{Admission, EventTarget, PrincipalId},
    fence::{
        FenceCoordinator, FenceDependency, FenceError, FenceRefusal, ReadMode, Submission,
        commit_with_spent_authority, fenced_commit, revocation_writer,
    },
    fence_mldsa65,
    labels::{ConsumedClaim, Grant, LabelStore},
    log::{EventOutcome, PlaneRecord, read_batch},
    members::{Role, Subject},
    schema::{Index, RelationKey, Value as Stored, key::Kind as Column},
    sequencer::{BatchOptions, EventOverlay, OverlayView, QueuedEvent, Sequencer},
    two_commit::Space,
};
use proxy::{Action, Proxy};
use serde_json::json;

fence_mldsa65!(Identity);

const SOURCE: Key = [1; 32];
const RESOURCE: Key = [8; 32];
const GRANT: Key = [4; 32];
const OTHER: Key = [5; 32];
const CLAIM: ConsumedClaim = ConsumedClaim {
    class: 0,
    id: [77; 32],
};
const NOW: u64 = 100;
const SKEW: u64 = 10;
const TTL: u64 = 1000;
const TIMEOUT: Duration = Duration::from_secs(30);
const REL: RelationKey = RelationKey {
    lineage: LineageId([4; 32]),
    relation: RelationId(1),
};
const GROUP: FieldId = FieldId(7);
const SCORE: FieldId = FieldId(9);
const INDEX: Index = Index::Declared(1);
const PARAM: ParameterId = ParameterId(1);

// The same two-author, ordered group export as the executor's pushdown workload.
fn name(s: &str) -> ExportName {
    ExportName {
        current: s.into(),
        former: Default::default(),
    }
}

fn id(n: u32) -> [u8; 32] {
    let mut id = [0; 32];
    id[..4].copy_from_slice(&n.to_be_bytes());
    id
}

fn row(n: u32, value: i64) -> Row {
    Row {
        id: id(n),
        partition: 0,
        owner: [17; 32],
        issuer: None,
        labels: Default::default(),
        expiry: None,
        version: 0,
        occurrence: None,
        fields: [(7, Stored::Int((n / 2).into())), (9, Stored::Int(value))].into(),
        field_labels: [(7, 1), (9, 2)].into(),
        reference_labels: BTreeMap::new(),
        visibility: [(Index::Owner, 0), (INDEX, 0)].into(),
    }
}

fn plan() -> ExecutablePlan {
    let ty = FieldType {
        ty: TypeId(0),
        optional: false,
        requires_integrity: None,
    };
    let fields = [GROUP, SCORE]
        .map(|id| {
            (
                id,
                FieldDef {
                    ty: ty.clone(),
                    nested_path: None,
                    storage: StorageClass::Column,
                    default: None,
                    floor: None,
                    write_ceiling: None,
                },
            )
        })
        .into();
    let def = RelationDef {
        row_type: TypeId(1),
        kind: RowKind::Record,
        scope: Scope::PerSpace,
        fields,
        owner_column: None,
        policies: Default::default(),
        allow_skip: false,
        indexes: [(
            SearchIndexId(1),
            IndexDef::Ordered {
                keys: vec![
                    OrderKey {
                        column: OrderColumn::Field { field: GROUP },
                        direction: Direction::Ascending,
                    },
                    OrderKey {
                        column: OrderColumn::RowIdentity,
                        direction: Direction::Ascending,
                    },
                ],
            },
        )]
        .into(),
        source: RelationSource::Stored,
    };
    let inputs = std::collections::BTreeSet::from([ViewInput::Relation {
        relation: REL.relation,
    }]);
    let query = QueryDef {
        parameters: vec![],
        nodes: vec![QueryNode {
            row_type: TypeId(1),
            operator: Operator::Scan {
                relation: REL.relation,
            },
        }],
        output: QueryEdge {
            node: NodeId(0),
            row_type: TypeId(1),
        },
        viewer_dependent: false,
        inputs: inputs.clone(),
        identity: ElementIdentity::Input { from: NodeId(0) },
        row_set_mode: RowSetMode::Strict,
        evaluation: Evaluation::Recompute,
        guards: vec![],
    };
    let view = ViewDef {
        query: QueryId(1),
        row_type: TypeId(1),
        demand: Demand::Cold,
        inputs,
        kept: None,
        template: None,
        label: LabelExpr::Dynamic,
    };
    let mut interface = InterfaceDef::default();
    interface.outputs.insert(
        ViewId(1),
        ExportOutput {
            name: name("values"),
            row_type: TypeId(1),
            label: LabelExpr::Dynamic,
            fields: [(SCORE, "points"), (GROUP, "group")]
                .into_iter()
                .map(|(id, f)| {
                    (
                        ExportFieldId(id.0),
                        ExportField {
                            name: name(f),
                            field: id,
                            ty: ty.clone(),
                        },
                    )
                })
                .collect(),
        },
    );
    ExecutablePlan {
        header: Header {
            format_version: 1,
            language_version: 1,
            execution_profile: commonfabric_core_verify::BOOTSTRAP_EXECUTION_PROFILE,
            lineage: REL.lineage,
        },
        types: vec![
            TypeDef::Int,
            TypeDef::Row {
                fields: [(SCORE, ty.clone()), (GROUP, ty)].into(),
            },
            TypeDef::Opaque,
        ],
        relations: [(REL.relation, def)].into(),
        inputs: BTreeMap::new(),
        queries: [(QueryId(1), query)].into(),
        views: [(ViewId(1), view)].into(),
        constants: vec![],
        functions: vec![],
        handlers: BTreeMap::new(),
        rules: BTreeMap::new(),
        effects: BTreeMap::new(),
        templates: BTreeMap::new(),
        sub_plans: BTreeMap::new(),
        policies: BTreeMap::new(),
        labels: BTreeMap::new(),
        interface,
    }
}
fn author(user: &str) -> IntegrityAtom {
    IntegrityAtom::AuthoredBy {
        sender: user.into(),
        message_id: None,
    }
}

fn public() -> Arc<FactoredLabel> {
    FactoredLabel::try_from(Label::default()).unwrap().into()
}

fn request(space: Key, grant: Key, group: i64) -> RemoteStageRequest {
    RemoteStageRequest {
        source_space: space,
        generation: 0,
        export_view: ViewId(1),
        parameters: [(
            PARAM,
            RemoteField {
                value: Some(Stored::Int(group)),
                labels: vec![public()],
                references: BTreeMap::new(),
                wrapped: false,
            },
        )]
        .into(),
        projected_fields: [GROUP, SCORE].into(),
        window: 2,
        viewer_clearance: grant,
    }
}

fn requirements(grant: Key) -> BTreeMap<FieldId, Vec<IntegrityPattern>> {
    let (field, user) = if grant == GRANT {
        (SCORE, "bea")
    } else {
        (GROUP, "ada")
    };
    [(
        field,
        vec![IntegrityPattern::AuthoredBy {
            sender: Some(user.into()),
            message_id: None,
        }],
    )]
    .into()
}

fn admitted(space: &mut Space<'_>, n: u32) -> QueuedEvent {
    let target = EventTarget {
        instance: [3; 32],
        handler: 1,
        owning_row: None,
    };
    let Admission::New(event) = space
        .admit(PrincipalId(GRANT), target, None, NOW as i64)
        .unwrap()
    else {
        panic!("admission failed")
    };
    event.queue([9; 32], vec![], None, NOW as i64, id(n))
}

struct Provider {
    plan: commonfabric_core_verify::InstalledPlan,
    path: PathBuf,
    space: Option<Space<'static>>,
    reader: Key,
    viewer: Key,
    subscription: Option<(Query, LeasePolicy, RemoteStageResponse)>,
    work: (u64, u64),
}

impl Provider {
    fn new(path: PathBuf, space: Key, count: u32, reader: Key, viewers: &[MlDsa65Did; 2]) -> Self {
        let mut store = Store::open(&path).unwrap();
        let plan = plan();
        store.install_plan(&plan).unwrap();
        store.name_index(REL, INDEX).unwrap();
        let hash = executable_hash(&plan).unwrap();
        let plan = commonfabric_core_verify::InstalledPlan::from_executable(plan, hash).unwrap();
        store
            .set_member(Subject::Principal(PrincipalId([99; 32])), Some(Role::Owner))
            .unwrap();
        for v in viewers {
            store
                .set_member(
                    Subject::Principal(PrincipalId(v.digest())),
                    Some(Role::Reader),
                )
                .unwrap();
        }
        LabelStore::open(&store)
            .unwrap()
            .write(&mut store, |w| {
                w.intern_class(Label::default())?;
                for (grant, viewer) in [GRANT, OTHER].into_iter().zip(viewers) {
                    w.record_grant(Grant {
                        id: grant,
                        resource: RESOURCE,
                        kind: "read".into(),
                        grantee: commonfabric_core_kernel::Atom::User(viewer.to_string()),
                        deadline: None,
                    })?;
                }
                for user in ["ada", "bea"] {
                    w.intern_class(Label {
                        integrity: vec![author(user)],
                        ..Default::default()
                    })?;
                }
                Ok(())
            })
            .unwrap();
        for start in (0..count).step_by(100) {
            store
                .write(|tx| {
                    for n in start..(start + 100).min(count) {
                        tx.upsert(REL, &row(n, n.into()))?;
                    }
                    Ok(())
                })
                .unwrap();
        }
        Self {
            plan,
            path,
            space: Some(Space::open(space, store, 0, |_| Ok(())).unwrap()),
            reader,
            viewer: viewers[0].digest(),
            subscription: None,
            work: (0, 0),
        }
    }

    fn source(&self) -> &Space<'static> {
        self.space.as_ref().unwrap()
    }

    fn publish<T>(
        &self,
        peer: &Peer,
        q: &Query,
        policy: &LeasePolicy,
        run: impl FnOnce(Publication<'_>) -> Outcome<T>,
    ) -> Outcome<T> {
        let verified = self.plan.verified();
        let mut shape = Shape::default();
        shape.parameters.insert(PARAM, Column::Int);
        for (id, s) in [(SCORE, "points"), (GROUP, "group")] {
            shape.fields.insert(
                id,
                Field {
                    name: Some(name(s)),
                    ..Field::required(Column::Int)
                },
            );
        }
        let stage = Stage::bind(
            Export {
                space: self.source().id(),
                resource: RESOURCE,
                view: ViewId(1),
                plan: &verified,
                index: SearchIndexId(1),
                parameters: vec![PARAM],
            },
            &shape,
        )?;
        if q.request().export_view != ViewId(1) {
            return Err(Unavailable(Missing::Binding));
        }
        let access = Access {
            policy,
            facts: &[],
            limit: None,
            required: &requirements(policy.scope.grant),
            now_ms: NOW,
        };
        run(access.authorize(peer, q, self.source(), &stage)?)
    }

    fn handle(&mut self, peer: &Peer, req: Request) -> Outcome<Reply> {
        let subscribe = matches!(req, Request::Subscribe(_));
        match req {
            Request::Stage(q) | Request::Subscribe(q) => {
                let mut lease = [0; 32];
                getrandom::fill(&mut lease).unwrap();
                let policy = LeasePolicy {
                    id: lease,
                    scope: PeerScope {
                        grantee: self.reader,
                        resource: RESOURCE,
                        grant: q.request().viewer_clearance,
                    },
                    ceiling: public(),
                    lifetime_ms: TTL,
                    skew_allowance_ms: SKEW,
                };
                if subscribe {
                    let (lease, image) = self.publish(peer, &q, &policy, |p| p.issue())?;
                    self.subscription = Some((q, policy, image.clone()));
                    Ok(Reply::Lease(lease, image))
                } else {
                    let start = Instant::now();
                    let (rows, work) = self.publish(peer, &q, &policy, |p| p.read())?;
                    self.work = (work.rows_decoded, start.elapsed().as_micros() as u64);
                    Ok(Reply::Rows(rows))
                }
            }
            Request::Release {
                space,
                generation,
                lease,
            } => {
                let (_, policy, image) = self.subscription.as_ref().ok_or(Refusal)?;
                if space != image.source_space
                    || generation != image.generation
                    || lease != policy.id
                    || peer.remote().digest() != self.reader
                {
                    return Err(Refusal);
                }
                self.subscription = None;
                Ok(Reply::Ack)
            }
            Request::Repair(gap) => {
                let (q, policy, _) = self.subscription.as_ref().ok_or(Refusal)?;
                self.publish(peer, q, policy, |p| p.changes(&gap))
                    .map(Reply::Repair)
            }
            Request::Fence(d) => {
                if peer.remote().digest() != self.reader
                    || d.required_grants != [GRANT]
                    || d.required_members != [(PrincipalId(self.viewer), Role::Reader)]
                    || !d.relied_rows.is_empty()
                {
                    return Err(Refusal);
                }
                Reply::confirm(
                    peer,
                    self.source().store(),
                    self.source().id(),
                    &d,
                    NOW,
                    TTL,
                )
            }
            _ => Err(Refusal),
        }
    }

    fn update(&mut self, peer: &Peer, n: u32) -> Pending {
        let space = self.space.as_mut().unwrap();
        let event = admitted(space, n);
        let report = space
            .submit(
                vec![event],
                &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                    let mut edit = EventOverlay::new(EventOutcome::Accepted(vec![]));
                    edit.upserts.push((REL, row(n, 900 + n as i64)));
                    Ok(edit)
                },
                BatchOptions {
                    coarse_time_ms: NOW as i64,
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(report.accepted, 1);
        let (q, policy, image) = self.subscription.as_ref().unwrap();
        let gap = RepairRequest::from_image(policy.id, image, report.durable.space_position);
        let (delta, next) = self
            .publish(peer, q, policy, |p| Ok((p.changes(&gap)?, p.read()?.0)))
            .unwrap();
        assert_eq!(delta.edits.len(), 1);
        self.subscription.as_mut().unwrap().2 = next;
        peer.push(&delta).unwrap()
    }

    fn revoke(&mut self, peer: &Peer, member: bool) -> (u64, Pending) {
        let target = if member {
            self.space.take().unwrap().park().unwrap();
            let mut store = Store::open(&self.path).unwrap();
            store
                .set_member(Subject::Principal(PrincipalId(self.viewer)), None)
                .unwrap();
            self.space = Some(Space::open(SOURCE, store, 0, |_| Ok(())).unwrap());
            Revoked::Member(self.viewer)
        } else {
            let space = self.space.as_mut().unwrap();
            let labels = LabelStore::open(space.store()).unwrap();
            let event = admitted(space, 0);
            let report = space
                .submit(
                    vec![event],
                    &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                        let mut edit = EventOverlay::new(EventOutcome::Accepted(vec![]));
                        edit.plane_records.push(PlaneRecord::Revocation {
                            grant: GRANT,
                            record: GRANT.into(),
                        });
                        Ok(edit)
                    },
                    BatchOptions {
                        write_plane: Some(revocation_writer(&labels)),
                        coarse_time_ms: NOW as i64,
                        ..Default::default()
                    },
                )
                .unwrap();
            assert_eq!(report.accepted, 1);
            Revoked::Grant(GRANT)
        };
        self.subscription = None;
        (
            self.source().durable().batch,
            peer.revoke(SOURCE, 0, target).unwrap(),
        )
    }
}

fn event(principal: Key, ingress: u64) -> QueuedEvent {
    QueuedEvent {
        ingress,
        principal,
        target: b"write".into(),
        retry_key: None,
        plan_hash: [7; 32],
        arguments: vec![],
        evidence: None,
        admitted_at_ms: NOW as i64,
        random_seed: [8; 32],
        provenance: None,
    }
}

type Sources = Arc<Mutex<BTreeMap<Key, Arc<Mutex<Provider>>>>>;

struct Authority {
    sources: Sources,
    claims: Mutex<Store>,
    home: Mutex<BTreeSet<Target>>,
    root: PathBuf,
    issuer: Key,
}

impl Authority {
    fn process(&self, peer: &Peer, req: Request) -> Outcome<Reply> {
        let space = match &req {
            Request::Stage(q) | Request::Subscribe(q) => q.request().source_space,
            Request::Repair(g) => g.after.source_space,
            Request::Release { space, .. } => *space,
            Request::Fence(d) => d.space_id,
            Request::Spend(s) if s.space_id == CLAIM.id && s.claim == CLAIM => {
                let mut store = self.claims.lock().unwrap();
                let mut writer = Sequencer::open(&mut store, Default::default()).unwrap();
                let event = event(peer.remote().digest(), writer.durable().batch + 1);
                return Reply::spend(peer, &mut writer, CLAIM.id, s, event, NOW);
            }
            Request::Record(0, r) if r.issuer.digest() == self.issuer => {
                let mut home = self.home.lock().unwrap();
                let mut file = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(self.root.join("revocations"))
                    .unwrap();
                file.write_all(&r.encode().unwrap()).unwrap();
                file.sync_all().unwrap();
                home.insert(r.target.clone());
                return Ok(Reply::Ack);
            }
            _ => return Err(Refusal),
        };
        let source = self
            .sources
            .lock()
            .unwrap()
            .get(&space)
            .cloned()
            .ok_or(Refusal)?;
        source.lock().unwrap().handle(peer, req)
    }
}

fn report(value: impl std::fmt::Display) {
    println!("@{value}");
}
fn commands() -> impl Iterator<Item = String> {
    std::io::stdin()
        .lines()
        .map(Result::unwrap)
        .take_while(|s| s != "quit")
}

fn source_node(root: &Path, key: Arc<SigningKey>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    report(format!("{} {}", key.did(), listener.local_addr().unwrap()));
    let mut input = commands();
    let setup = input.next().unwrap();
    let [a, b]: [MlDsa65Did; 2] = setup
        .split_whitespace()
        .map(|s| s.parse().unwrap())
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
    let authority = Arc::new(Authority {
        root: root.into(),
        issuer: a.digest(),
        sources: Default::default(),
        claims: Mutex::new(Store::open(root.join("claims")).unwrap()),
        home: Default::default(),
    });
    let mut peers = vec![];
    let mut handlers = vec![];
    let mut pending = None;
    report("ready");
    for line in input {
        let args = line.split_whitespace().collect::<Vec<_>>();
        if let ["accept", did, secret] = args.as_slice() {
            let secret = decode_secret(secret);
            let stream = listener.accept().unwrap().0;
            let Ok((peer, rx)) =
                Peer::open(stream, key.clone(), did.parse().unwrap(), &secret, TIMEOUT)
            else {
                report("rejected");
                continue;
            };
            peers.push(peer);
            let authority = authority.clone();
            handlers.push(thread::spawn(move || {
                Incoming::serve(rx, |p, r| authority.process(p, r))
            }));
            report("connected");
            continue;
        }
        // An independent session for the same principal lets a notification
        // overtake an in-flight message without reordering a TCP stream.
        let peer = if args.last() == Some(&"alternate") {
            assert_eq!(peers[1].remote(), peers[0].remote());
            &peers[1]
        } else {
            &peers[0]
        };
        let source = || authority.sources.lock().unwrap()[&SOURCE].clone();
        match args.as_slice() {
            ["dispatched"] => report(handlers.pop().unwrap().join().unwrap()),
            ["init", count, spaces] => {
                let count = count.parse().unwrap();
                let spaces = spaces.parse::<u8>().unwrap();
                let mut sources = authority.sources.lock().unwrap();
                for n in 1..=spaces {
                    let path = root.join(format!("space-{n}-{count}"));
                    let provider = Provider::new(
                        path,
                        [n; 32],
                        count,
                        peer.remote().digest(),
                        &[a.clone(), b.clone()],
                    );
                    sources.insert([n; 32], Arc::new(Mutex::new(provider)));
                }
                report("ready");
            }
            ["push", n] | ["push", n, "alternate"] => {
                pending = Some(source().lock().unwrap().update(peer, n.parse().unwrap()));
                report("sent")
            }
            ["ack"] => report(format!("{:?}", pending.take().unwrap().acknowledged())),
            ["revoke", what] | ["revoke", what, "alternate"] => {
                let (pos, ack) = source().lock().unwrap().revoke(peer, *what == "member");
                if *what != "drop" {
                    ack.acknowledged().unwrap();
                }
                report(pos)
            }
            ["heartbeat"] | ["misroute"] => {
                let s = source();
                let s = s.lock().unwrap();
                let (q, policy, _) = s.subscription.as_ref().unwrap();
                let lease = s.publish(peer, q, policy, |p| p.issue()).unwrap().0;
                if line == "misroute" {
                    assert_eq!(peers[1].heartbeat(&lease).err(), Some(Refusal));
                    report("refused")
                } else {
                    peer.heartbeat(&lease).unwrap().acknowledged().unwrap();
                    report("ack")
                }
            }
            ["home"] => {
                let lease = RevocationLease {
                    issuer: a.digest(),
                    generation: 0,
                    issued_ms: NOW,
                    until_ms: NOW + TTL,
                    revoked: authority.home.lock().unwrap().clone(),
                };
                peer.home(&lease).unwrap().acknowledged().unwrap();
                report("ack")
            }
            ["work"] => {
                let (rows, us) = source().lock().unwrap().work;
                report(format!("{rows} {us}"))
            }
            ["subscribed"] => report(source().lock().unwrap().subscription.is_some()),
            ["spent"] => report(
                LabelStore::open(&authority.claims.lock().unwrap())
                    .unwrap()
                    .is_consumed(&CLAIM),
            ),
            _ => panic!("unknown authority command {line}"),
        }
    }
}

struct Subscription {
    remote: RemoteMirror,
    parked: Token,
}

impl Subscription {
    fn read(&mut self, now: u64, resume: bool) -> Outcome<i64> {
        let reader = Reader {
            scope: self.remote.scope(),
            facts: &[],
            limit: None,
            required: &requirements(self.remote.scope().grant),
        };
        let read = if resume {
            self.remote
                .projection()
                .resume(self.parked, &reader, now, Display::WithinLease)
        } else {
            self.remote
                .projection()
                .read(&reader, now, Display::WithinLease)
        }?;
        let Some(Stored::Int(value)) = read.rows[0].fields[&SCORE].value else {
            panic!("missing score")
        };
        Ok(value)
    }
}

struct Consumer {
    peer: Peer,
    clock: Arc<AtomicU64>,
    home: Arc<RevocationMirror>,
    epoch: AtomicU64,
    current: Mutex<Option<Subscription>>,
    viewers: [SigningKey; 2],
}

impl Consumer {
    fn now(&self) -> u64 {
        self.clock.load(Ordering::SeqCst)
    }
    fn query(&self, mode: &str, space: Key) -> Query {
        let mut q = request(
            space,
            if mode == "other" { OTHER } else { GRANT },
            if mode == "empty" { 99999 } else { 11 },
        );
        if mode == "binding" {
            q.export_view = ViewId(99)
        }
        if mode == "generation" {
            q.generation = 1
        }
        let resource = if mode == "resource" {
            [0; 32]
        } else {
            RESOURCE
        };
        let viewer = &self.viewers[usize::from(matches!(mode, "other" | "foreign"))];
        Query::sign(
            q,
            resource,
            if mode == "expired" { NOW } else { 9999 },
            viewer,
            self.peer.remote(),
            if mode == "wrong-peer" {
                viewer.did()
            } else {
                self.peer.local()
            },
        )
        .unwrap()
    }

    fn install(&self, mode: &str) -> Outcome<()> {
        let q = self.query(mode, SOURCE);
        let epoch = self.epoch.load(Ordering::SeqCst);
        let mut remote = self.peer.subscribe(&q, || self.now())?;
        let mut guard = self.current.lock().unwrap();
        if epoch != self.epoch.load(Ordering::SeqCst) {
            return Err(Unavailable(Missing::Obsolete));
        }
        let scope = remote.scope();
        let reader = Reader {
            scope,
            facts: &[],
            limit: None,
            required: &requirements(scope.grant),
        };
        let parked = remote
            .projection()
            .read(&reader, self.now(), Display::WithinLease)?
            .token;
        *guard = Some(Subscription { remote, parked });
        Ok(())
    }

    fn compare(&self, mode: &str) {
        let image = self.peer.read(&self.query(mode, SOURCE)).unwrap();
        let mut guard = self.current.lock().unwrap();
        let s = guard.as_mut().unwrap();
        let reader = Reader {
            scope: s.remote.scope(),
            facts: &[],
            limit: None,
            required: &requirements(s.remote.scope().grant),
        };
        let read = s
            .remote
            .projection()
            .read(&reader, self.now(), Display::WithinLease)
            .unwrap();
        assert_eq!(read.rows, image.rows);
        assert_eq!(read.labels, &image.labels);
        assert_eq!(read.token.dependency.mirror_position, image.source_position);
        for (field, user) in [(SCORE, "bea"), (GROUP, "ada")] {
            assert_eq!(
                read.rows[0].fields[&field].labels[0].integrity(),
                &[author(user)]
            );
        }
    }

    fn receive(&self, peer: &Peer, req: Request) -> Outcome<Reply> {
        let Request::Notice(notice) = req else {
            return Err(Refusal);
        };
        if let Notice::Home(lease) = notice {
            self.home.install(peer, lease)?;
            return Ok(Reply::Ack);
        }
        let mut guard = self.current.lock().unwrap();
        if matches!(notice, Notice::Revoke { .. }) {
            self.epoch.fetch_add(1, Ordering::SeqCst);
        }
        let s = guard.as_mut().ok_or(Refusal)?;
        s.remote.apply(peer, notice, self.now())?;
        Ok(Reply::Ack)
    }

    fn repair(&self) -> Outcome<()> {
        let gap = self
            .current
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .remote
            .projection()
            .repair_request()
            .unwrap();
        let repair = self.peer.repair(&gap)?;
        self.current
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .remote
            .apply_repair(repair, self.now())?;
        Ok(())
    }

    fn commit(&self, path: &Path, spend: bool, expired: bool) -> Result<u64, FenceError> {
        let mut store = Store::open(path)?;
        let mut writer = Sequencer::open(&mut store, Default::default())?;
        let mut run = |_: &QueuedEvent, _: &mut OverlayView<'_>| -> binding::Result<_> {
            Ok(EventOverlay::new(EventOutcome::Accepted(vec![1])))
        };
        let submission = Submission {
            events: vec![event(self.peer.local().digest(), 1)],
            handler: &mut run,
            options: BatchOptions::default(),
        };
        let did = self.peer.remote().to_string();
        let report = if spend {
            commit_with_spent_authority::<Identity>(
                &mut writer,
                CLAIM.id,
                0,
                CLAIM,
                &[(CLAIM.id, did)].into(),
                |s| self.peer.spend(s),
                submission,
            )?
        } else {
            let d = {
                let guard = self.current.lock().unwrap();
                let s = guard.as_ref().unwrap();
                let basis = s.parked.dependency;
                FenceDependency {
                    space_id: basis.source_space,
                    expected_generation: basis.generation,
                    relied_position: basis.mirror_position,
                    required_grants: vec![s.remote.scope().grant],
                    required_members: vec![(PrincipalId(s.remote.viewer()), Role::Reader)],
                    relied_rows: vec![],
                }
            };
            let deps = [d];
            let proofs =
                FenceCoordinator::<Identity>::request(ReadMode::FencedCommit, &deps, |d| {
                    self.peer.confirm(d)
                })?;
            if expired {
                self.clock.store(NOW + TTL - SKEW, Ordering::SeqCst);
            }
            fenced_commit::<Identity>(
                &mut writer,
                &deps,
                &proofs,
                &[(SOURCE, did)].into(),
                &|| self.now() + SKEW,
                submission,
            )?
        };
        assert_eq!(report.accepted, 1);
        Ok(report.durable.batch)
    }
}

fn decode_secret(secret: &str) -> Key {
    let mut bytes = [0; 32];
    hex::decode_to_slice(secret, &mut bytes).unwrap();
    bytes
}

fn client_node(root: &Path, key: Arc<SigningKey>) {
    let viewers = [
        SigningKey::generate().unwrap(),
        SigningKey::generate().unwrap(),
    ];
    report(format!(
        "{} {} {}",
        key.did(),
        viewers[0].did(),
        viewers[1].did()
    ));
    let mut input = commands();
    let Some(connect) = input.next() else { return };
    let open = |line: &str| {
        let [_, endpoint, remote, secret]: [&str; 4] = line
            .split_whitespace()
            .collect::<Vec<_>>()
            .try_into()
            .unwrap();
        let stream = TcpStream::connect(endpoint).unwrap();
        Peer::open(
            stream,
            key.clone(),
            remote.parse().unwrap(),
            &decode_secret(secret),
            TIMEOUT,
        )
    };
    let Ok((peer, rx)) = open(&connect) else {
        report("rejected");
        return;
    };
    let clock = Arc::new(AtomicU64::new(NOW));
    let time = clock.clone();
    let home = Arc::new(RevocationMirror::new(
        peer.remote().clone(),
        viewers[0].did().digest(),
        0,
        SKEW,
        move || time.load(Ordering::SeqCst),
    ));
    let policy = Policy {
        represents_ms: 10000,
        reads_for_ms: 120_000,
        acts_for_ms: 10000,
        revocations: home.clone(),
    };
    let client = Arc::new(Consumer {
        peer,
        clock,
        home,
        current: Mutex::new(None),
        epoch: AtomicU64::new(0),
        viewers,
    });
    let listen = |rx: std::sync::mpsc::Receiver<Incoming>| {
        let receiver = client.clone();
        thread::spawn(move || {
            for call in rx {
                let _ = call.handle(|peer, r| receiver.receive(peer, r));
            }
        });
    };
    listen(rx);
    let mut links = vec![];
    let path = root.join("local");
    let peer = &client.peer;
    let mut session = None;
    let mut link = None;
    let mut batch = vec![];
    let mut query = None;
    report("connected");
    for line in input {
        let args = line.split_whitespace().collect::<Vec<_>>();
        match args.as_slice() {
            ["connect", ..] => {
                let (link, incoming) = open(&line).unwrap();
                assert_eq!(link.remote(), peer.remote());
                links.push(link);
                listen(incoming);
                report("connected");
            }
            ["reference", mode] => {
                use commonfabric_core_exec::cfc::Session;
                use commonfabric_core_kernel::{
                    Clearance, LabelDictionary, MemoPosition, make_principal,
                };
                let space = if *mode == "missing" { [88; 32] } else { SOURCE };
                let q = client.query(mode, space);
                let mut labels = LabelDictionary::new();
                let session = Session::authenticated(
                    q.viewer().as_str().into(),
                    labels.public(),
                    Clearance::new(&make_principal(0, &[]), &[], MemoPosition::default(), None),
                    vec![],
                    vec![],
                    0,
                );
                let read = peer.read_reference(
                    &q,
                    commonfabric_core_ir::identity::Id::from_bytes(id(22)),
                    &plan(),
                    RelationId(1),
                    &mut labels,
                );
                report(format!("{:?}", read.get(&session).map(|r| r.fields.len())));
            }
            ["read", mode] => {
                let space = if *mode == "missing" { [88; 32] } else { SOURCE };
                let q = client.query(mode, space);
                report(format!("{:?}", peer.read(&q).map(|i| i.rows.len())));
            }
            ["subscribe", mode] => report(format!("{:?}", client.install(mode))),
            ["compare", mode] => {
                client.compare(mode);
                report("equal")
            }
            ["read"] | ["resume"] => {
                let mut guard = client.current.lock().unwrap();
                let s = guard.as_mut().unwrap();
                let result = s.read(client.now(), line == "resume");
                report(format!(
                    "{result:?} {}",
                    s.remote.projection().retained_rows()
                ))
            }
            ["clock", value] => {
                client.clock.store(value.parse().unwrap(), Ordering::SeqCst);
                report("set")
            }
            ["repair"] => report(format!("{:?}", client.repair())),
            ["release"] => {
                let s = client.current.lock().unwrap().take().unwrap();
                s.remote.release(peer).unwrap();
                report("ack")
            }
            ["commit"] | ["spend"] | ["expired"] => report(
                match client.commit(&path, line == "spend", line == "expired") {
                    Ok(1) => "committed",
                    Err(FenceError::DispatchFailed) => "disconnected",
                    Err(FenceError::AlreadySpent) => "spent",
                    Err(FenceError::Expired) => "expired",
                    Err(FenceError::Refused(FenceRefusal::Changed { .. })) => "refused",
                    result => panic!("unexpected commit {result:?}"),
                },
            ),
            ["basis"] => {
                let store = Store::open(&path).unwrap();
                let entry = store
                    .reader()
                    .unwrap()
                    .read(|s| read_batch(s, 0, 1))
                    .unwrap();
                if let Some(record) = entry {
                    assert_eq!(record.remote_basis.len(), 1);
                    let basis = &record.remote_basis[0];
                    assert_eq!(basis.generation, 0);
                    assert!([SOURCE, CLAIM.id].contains(&basis.space_id));
                    report(basis.position)
                } else {
                    report("none")
                }
            }
            ["open"] | ["direct"] => {
                let signer = &client.viewers[1];
                let delegated = line == "open";
                let mut challenge = [0; 32];
                getrandom::fill(&mut challenge).unwrap();
                let mut open = Open {
                    kind: ClientKind::Row,
                    understands: vec![],
                    requires: vec![],
                    client_nonce: [0; 16],
                    keys: vec![],
                    signing_key: signer.public_key().to_vec(),
                    signature: signer.try_sign1(&challenge).unwrap(),
                    chain: vec![],
                    scope: None,
                    client: None,
                };
                if delegated {
                    let delegation = link.get_or_insert_with(|| {
                        Delegation::issue(
                            &client.viewers[0],
                            signer.did().clone(),
                            Some(key.did().clone()),
                            LinkKind::Represents,
                            LinkScope::ALL,
                            0,
                            Some(9999),
                        )
                        .unwrap()
                    });
                    open.chain.push(delegation.encode_detached().unwrap());
                    open.present(delegation.issuer_key.as_slice());
                }
                if let Ok(verified) =
                    chain::verify_open(&key, &open, &challenge, Some(&policy), client.now())
                {
                    assert_eq!(
                        verified.principal(),
                        client.viewers[usize::from(!delegated)].did()
                    );
                    session = Some(verified);
                    report("open")
                } else {
                    report("refused")
                }
            }
            ["live"] => report(match session.as_ref().unwrap().live(client.now()) {
                Ok(()) => "live",
                Err(Closing::Authority) => "closed",
                _ => panic!("wrong close reason"),
            }),
            ["record"] => {
                let issuer = &client.viewers[0];
                let r = Revocation::sign(
                    issuer,
                    issuer.did().clone(),
                    Target::Id(link.as_ref().unwrap().id),
                )
                .unwrap();
                peer.record(0, &r).unwrap();
                report("recorded")
            }
            ["prepare"] => {
                query = Some(client.query("ok", SOURCE));
                batch = (1..=20).map(|i| client.query("ok", [i; 32])).collect();
                report("ready")
            }
            ["read-prepared"] => {
                report(format!(
                    "{:?}",
                    peer.read(query.as_ref().unwrap()).map(|i| i.rows.len())
                ));
            }
            ["measure"] => {
                let start = Instant::now();
                let image = peer.read(query.as_ref().unwrap()).unwrap();
                report(format!(
                    "{} {}",
                    image.rows.len(),
                    start.elapsed().as_micros()
                ))
            }
            ["fanout"] => {
                let start = Instant::now();
                let images = peer.fanout(&batch).unwrap();
                let elapsed = start.elapsed().as_micros();
                assert_eq!(images.len(), 20);
                for (i, image) in images.into_iter().enumerate() {
                    let image = image.unwrap();
                    assert_eq!(image.source_space, [(i + 1) as u8; 32]);
                    assert_eq!(image.rows.len(), 2)
                }
                report(elapsed)
            }
            _ => panic!("unknown reader command {line}"),
        }
    }
}

#[test]
#[ignore = "server entry point started by the parent"]
fn peer_node() {
    let Ok(role) = std::env::var("WIRE_ROLE") else {
        return;
    };
    let root = tempfile::tempdir().unwrap();
    let key = Arc::new(SigningKey::generate().unwrap());
    match role.as_str() {
        "source" => source_node(root.path(), key),
        "consumer" => client_node(root.path(), key),
        _ => panic!("invalid role"),
    }
}

struct Node {
    child: Child,
    lines: std::sync::mpsc::Receiver<String>,
    info: Vec<String>,
}

impl Node {
    fn spawn(role: &str) -> Self {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "peer_node", "--nocapture"])
            .env("WIRE_ROLE", role)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, lines) = std::sync::mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Some((_, data)) = line.split_once('@') {
                    let _ = tx.send(data.to_owned());
                }
            }
        });
        let mut node = Self {
            child,
            lines,
            info: vec![],
        };
        node.info = node.recv().split_whitespace().map(String::from).collect();
        node
    }
    fn send(&mut self, line: &str) {
        writeln!(self.child.stdin.as_mut().unwrap(), "{line}").unwrap();
    }
    fn recv(&self) -> String {
        self.lines
            .recv_timeout(TIMEOUT)
            .expect("child did not report")
    }
    fn call(&mut self, line: &str) -> String {
        self.send(line);
        self.recv()
    }
    fn expect(&mut self, line: &str, want: &str) {
        assert_eq!(self.call(line), want, "command {line}")
    }
    fn stop(&mut self) {
        self.child.stdin.take();
        assert!(self.child.wait().unwrap().success());
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        } else {
            self.stop()
        }
    }
}

struct Pair {
    source: Node,
    reader: Node,
    proxy: Proxy,
}

fn connect(source: &mut Node, reader: &mut Node, authorized: bool) -> Proxy {
    let proxy = Proxy::new(source.info[1].parse().unwrap());
    let expected = if authorized {
        &reader.info[0]
    } else {
        &reader.info[1]
    };
    let secret = hex::encode(random_key().unwrap().to_bytes());
    source.send(&format!("accept {expected} {secret}"));
    reader.send(&format!(
        "connect {} {} {secret}",
        proxy.address, source.info[0]
    ));
    let status = if authorized { "connected" } else { "rejected" };
    assert_eq!(source.recv(), status);
    assert_eq!(reader.recv(), status);
    proxy
}

impl Pair {
    fn start() -> Self {
        let mut source = Node::spawn("source");
        let mut reader = Node::spawn("consumer");
        source.expect(&reader.info[1..].join(" "), "ready");
        let proxy = connect(&mut source, &mut reader, true);
        Self {
            source,
            reader,
            proxy,
        }
    }
    fn subscribed() -> Self {
        let mut pair = Self::start();
        pair.source.expect("init 100 1", "ready");
        pair.reader.expect("subscribe ok", "Ok(())");
        pair
    }
}

#[test]
fn mirror_matches_both_viewer_classes_and_invalidates_parked_views() {
    let Pair {
        mut source,
        mut reader,
        proxy,
    } = Pair::subscribed();
    reader.expect("compare ok", "equal");
    source.expect("heartbeat", "ack");
    proxy.reset(20);
    reader.expect("resume", "Ok(22) 2");
    assert_eq!(proxy.stats().bytes, 0);
    source.expect("push 22", "sent");
    source.expect("ack", "Ok(())");
    reader.expect("resume", "Err(Unavailable(Obsolete)) 2");
    reader.expect("read", "Ok(922) 2");
    reader.expect("compare ok", "equal");
    reader.expect("release", "ack");
    source.expect("subscribed", "false");
    reader.expect("subscribe other", "Ok(())");
    reader.expect("compare other", "equal");
}

#[test]
fn a_lost_delta_suspends_reads_until_change_index_repair() {
    let Pair {
        mut source,
        mut reader,
        ..
    } = Pair::subscribed();
    let second = connect(&mut source, &mut reader, true);
    let lost = second.next(Kind::Push, false, Action::Drop);
    source.expect("push 22 alternate", "sent");
    lost.reached();
    source.expect("push 23", "sent");
    source.expect("ack", "Err(Unavailable(Gap))");
    reader.expect("read", "Err(Unavailable(Gap)) 2");
    reader.expect("repair", "Ok(())");
    reader.expect("read", "Ok(922) 2");
    reader.expect("compare ok", "equal");
}

#[test]
fn an_acknowledged_revocation_discards_the_in_flight_push_and_parked_read() {
    let Pair {
        mut source,
        mut reader,
        proxy,
    } = Pair::subscribed();
    proxy.reset(50);
    let held = proxy.next(Kind::Push, false, Action::Hold);
    source.expect("push 22", "sent");
    held.reached();
    reader.expect("resume", "Ok(22) 2");
    let second = connect(&mut source, &mut reader, true);
    second.reset(50);
    source.call("revoke grant alternate");
    reader.expect("read", "Err(Unavailable(Lease)) 0");
    held.release();
    source.expect("ack", "Err(Unavailable(Lease))");
    reader.expect("resume", "Err(Unavailable(Lease)) 0");
    reader.expect("read ok", "Err(Refusal)");
}

#[test]
fn a_delayed_lease_reply_cannot_reinstall_rows_after_revocation() {
    let Pair {
        mut source,
        mut reader,
        proxy,
    } = Pair::subscribed();
    proxy.reset(50);
    let held = proxy.next(Kind::Subscribe, true, Action::Hold);
    let second = connect(&mut source, &mut reader, true);
    second.reset(50);
    reader.send("subscribe ok");
    held.reached();
    source.call("revoke grant alternate");
    held.release();
    assert_eq!(reader.recv(), "Err(Unavailable(Obsolete))");
    reader.expect("read", "Err(Unavailable(Lease)) 0");
}

#[test]
fn a_dropped_revocation_expires_at_the_source_deadline_with_full_clock_skew() {
    let Pair {
        mut source,
        mut reader,
        proxy,
    } = Pair::subscribed();
    proxy.reset(50);
    let lost = proxy.next(Kind::Revoke, false, Action::Drop);
    source.call("revoke drop");
    lost.reached();
    reader.expect("clock 1089", "set");
    reader.expect("read", "Ok(22) 2");
    reader.expect("clock 1090", "set");
    reader.expect("read", "Err(Unavailable(Lease)) 0");
}

#[test]
fn t_space_11_removing_membership_stops_display_and_refuses_the_fence() {
    let Pair {
        mut source,
        mut reader,
        proxy,
    } = Pair::subscribed();
    reader.expect("read", "Ok(22) 2");
    source.call("revoke member");
    reader.expect("read", "Err(Unavailable(Lease)) 0");
    reader.expect("subscribe ok", "Err(Refusal)");
    proxy.reset(20);
    reader.expect("commit", "refused");
    assert_eq!(proxy.stats().replies, 1);
    reader.expect("basis", "none");
    reader.expect("subscribe other", "Ok(())");
    reader.expect("compare other", "equal");
}

#[test]
fn t_xspace_9_revoke_before_confirmation_leaves_no_local_batch() {
    let Pair {
        mut source,
        mut reader,
        proxy,
    } = Pair::subscribed();
    proxy.reset(20);
    let held = proxy.next(Kind::Fence, false, Action::Hold);
    let second = connect(&mut source, &mut reader, true);
    second.reset(20);
    reader.send("commit");
    held.reached();
    source.call("revoke grant alternate");
    held.release();
    assert_eq!(reader.recv(), "refused");
    reader.expect("basis", "none");
}

#[test]
fn t_xspace_9_confirm_before_revocation_records_the_earlier_basis() {
    let Pair {
        mut source,
        mut reader,
        proxy,
    } = Pair::subscribed();
    proxy.reset(20);
    let held = proxy.next(Kind::Fence, true, Action::Hold);
    let second = connect(&mut source, &mut reader, true);
    second.reset(20);
    reader.send("commit");
    held.reached();
    let revocation: u64 = source.call("revoke grant alternate").parse().unwrap();
    held.release();
    assert_eq!(reader.recv(), "committed");
    let position: u64 = reader.call("basis").parse().unwrap();
    assert!(position < revocation);
}

#[test]
fn an_expired_confirmation_cannot_commit() {
    let mut pair = Pair::subscribed();
    let reader = &mut pair.reader;
    reader.expect("expired", "expired");
    reader.expect("basis", "none");
}

#[test]
fn only_one_of_two_consumers_can_spend_a_remote_claim() {
    let Pair {
        mut source,
        mut reader,
        proxy,
    } = Pair::start();
    let mut other = Node::spawn("consumer");
    let second = connect(&mut source, &mut other, true);
    let gates = [
        proxy.next(Kind::Spend, false, Action::Hold),
        second.next(Kind::Spend, false, Action::Hold),
    ];
    reader.send("spend");
    other.send("spend");
    for gate in &gates {
        gate.reached();
    }
    for gate in gates {
        gate.release();
    }
    let mut outcomes = [
        (reader.recv(), reader.call("basis")),
        (other.recv(), other.call("basis")),
    ];
    outcomes.sort();
    assert_eq!(
        outcomes,
        [
            ("committed".into(), "1".into()),
            ("spent".into(), "none".into())
        ]
    );
    source.expect("spent", "true");
}

#[test]
fn t_ident_10_home_revocation_ends_an_existing_delegated_session() {
    let Pair {
        mut source,
        mut reader,
        ..
    } = Pair::start();
    reader.expect("open", "refused");
    source.expect("home", "ack");
    reader.expect("open", "open");
    reader.expect("live", "live");
    reader.expect("record", "recorded");
    source.expect("home", "ack");
    reader.expect("live", "closed");
    reader.expect("open", "refused");
    reader.expect("direct", "open");
    reader.expect("live", "live");
}

#[test]
fn t_ident_10_home_outage_past_expiry_only_stops_delegated_sessions() {
    let Pair {
        mut source,
        mut reader,
        ..
    } = Pair::start();
    source.expect("home", "ack");
    reader.expect("open", "open");
    source.stop();
    reader.expect("live", "live");
    reader.expect("clock 1090", "set");
    reader.expect("live", "closed");
    reader.expect("open", "refused");
    reader.expect("direct", "open");
    reader.expect("live", "live");
}

#[test]
fn t_xspace_15_stopped_peer_and_uniform_refusal() {
    let Pair {
        mut source,
        mut reader,
        ..
    } = Pair::subscribed();
    reader.expect("reference ok", "Ok(2)");
    reader.expect("reference foreign", "Err(Refused)");
    reader.expect("reference missing", "Err(Refused)");
    source.stop();
    reader.expect("reference ok", "Err(Syncing)");
}

#[test]
fn t_xspace_1_preserves_denial_empty_and_distinct_unavailable_results() {
    let Pair {
        mut source,
        mut reader,
        ..
    } = Pair::subscribed();
    reader.expect("read empty", "Ok(0)");
    reader.expect("read foreign", "Err(Refusal)");
    reader.expect("read binding", "Err(Unavailable(Binding))");
    reader.expect("read missing", "Err(Refusal)");
    reader.expect("read generation", "Err(Unavailable(Generation))");
    source.stop();
    reader.expect("read ok", "Err(Unavailable(Unreachable))");
}

#[test]
fn four_processes_reject_an_unpinned_server_a_foreign_grantee_and_wrong_resources() {
    let Pair {
        mut source,
        mut reader,
        ..
    } = Pair::subscribed();
    let mut stranger = Node::spawn("consumer");
    let mut foreign = Node::spawn("consumer");
    let rejected = connect(&mut source, &mut stranger, false);
    assert_eq!(rejected.stats().bytes, 0);
    let second = connect(&mut source, &mut foreign, true);
    source.expect("misroute", "refused");
    assert_eq!(second.stats().bytes, 0);
    foreign.expect("subscribe ok", "Err(Refusal)");
    reader.expect("subscribe wrong-peer", "Err(Refusal)");
    reader.expect("subscribe foreign", "Err(Refusal)");
    reader.expect("subscribe resource", "Err(Refusal)");
    reader.expect("subscribe expired", "Err(Refusal)");
    reader.expect("compare ok", "equal");
}

#[test]
fn a_verified_viewer_proof_does_not_outlive_membership() {
    let Pair {
        mut source,
        mut reader,
        ..
    } = Pair::subscribed();
    reader.expect("prepare", "ready");
    reader.expect("read-prepared", "Ok(2)");
    source.call("revoke member");
    reader.expect("read-prepared", "Err(Refusal)");
}

#[test]
fn a_missing_frame_closes_the_stream_before_the_next_push() {
    let Pair {
        mut source,
        mut reader,
        proxy,
    } = Pair::subscribed();
    let lost = proxy.next(Kind::Push, false, Action::Drop);
    source.expect("push 22", "sent");
    lost.reached();
    source.expect("push 23", "sent");
    source.expect("ack", "Err(Unavailable(Unreachable))");
    reader.expect("read", "Ok(22) 2");
}

#[test]
fn pinned_peers_reject_mismatched_secrets_before_dispatch() {
    let mut source = Node::spawn("source");
    let mut reader = Node::spawn("consumer");
    source.expect(&reader.info[1..].join(" "), "ready");
    let proxy = Proxy::new(source.info[1].parse().unwrap());
    source.send(&format!(
        "accept {} {}",
        reader.info[0],
        hex::encode(random_key().unwrap().to_bytes())
    ));
    reader.send(&format!(
        "connect {} {} {}",
        proxy.address,
        source.info[0],
        hex::encode(random_key().unwrap().to_bytes())
    ));
    assert_eq!(source.recv(), "rejected");
    assert_eq!(reader.recv(), "rejected");
    assert_eq!(proxy.stats().bytes, 0);
}

#[test]
fn tampering_and_replaying_encrypted_frames_close_the_connection() {
    for (action, dispatched) in [
        (Action::Tamper, "1"),
        (Action::Truncate, "1"),
        (Action::Replay, "2"),
    ] {
        let Pair {
            mut source,
            mut reader,
            proxy,
        } = Pair::subscribed();
        let gate = proxy.next(Kind::Stage, false, action);
        reader.send("read ok");
        gate.reached();
        let result = reader.recv();
        // The original read may finish before the replay closes the link.
        if dispatched == "1" {
            assert_eq!(result, "Err(Unavailable(Unreachable))");
        }
        source.expect("dispatched", dispatched);
        reader.expect("read ok", "Err(Unavailable(Unreachable))");
    }
}

#[test]
fn m10_6_measures_pushdown_and_one_wave_of_twenty_remote_spaces() {
    let Pair {
        mut source,
        mut reader,
        proxy,
    } = Pair::start();
    let handshake = proxy.stats().handshake_bytes;
    reader.expect("prepare", "ready");
    let mut bytes = None;
    let repetitions = if cfg!(debug_assertions) { 1 } else { 9 };
    let median = |mut samples: Vec<u64>| {
        samples.sort_unstable();
        samples[samples.len() / 2]
    };
    let mut samples = vec![];
    for rows in [100, 10_000] {
        let spaces = if rows == 100 { 20 } else { 1 };
        source.expect(&format!("init {rows} {spaces}"), "ready");
        reader.call("measure");
        for rtt in [0, 20, 50] {
            let mut elapsed = vec![];
            let mut compute = vec![];
            for _ in 0..repetitions {
                proxy.reset(rtt);
                let result = reader.call("measure");
                let (records, wall) = result.split_once(' ').unwrap();
                let work = source.call("work");
                let (decoded, us) = work.split_once(' ').unwrap();
                let stats = proxy.stats();
                assert_eq!((stats.requests, stats.replies), (1, 1));
                assert_eq!((records, decoded), ("2", "2"));
                assert_eq!(*bytes.get_or_insert(stats.bytes), stats.bytes);
                elapsed.push(wall.parse().unwrap());
                compute.push(us.parse().unwrap());
            }
            samples.push(
                json!({"rows":rows,"rows_decoded":2,"records":2,"rtt_ms":rtt,"wire_bytes":bytes,
                "source_compute_us":median(compute),"elapsed_us":median(elapsed)}),
            );
        }
    }
    let mut fanout = vec![];
    for rtt in [0, 20, 50] {
        let mut elapsed = vec![];
        let mut peak = 0;
        for _ in 0..repetitions {
            proxy.reset(rtt);
            let us = reader.call("fanout").parse::<u64>().unwrap();
            assert!(us >= rtt * 1000);
            elapsed.push(us);
            let stats = proxy.stats();
            assert_eq!((stats.requests, stats.replies, stats.waves), (20, 20, 1));
            assert_eq!(stats.bytes, 20 * bytes.unwrap());
            peak = peak.max(stats.peak);
        }
        assert_eq!(peak, 20);
        let stats = proxy.stats();
        fanout.push(json!({"rtt_ms":rtt,"elapsed_us":median(elapsed),"requests":stats.requests,"replies":stats.replies,
            "peak":peak,"waves":stats.waves,"wire_bytes":stats.bytes}));
    }
    println!(
        "{}",
        json!({"milestone":"M10.6","median_of":repetitions,"processes":2,"debug":cfg!(debug_assertions),
        "handshake_bytes":handshake,"pushdown":samples,"fanout":fanout})
    );
}

#[path = "support/client_server.rs"]
mod client_server;

#[tokio::test]
async fn regression_foreign_delegation_needs_verified_revocations() {
    use client_server::{Server, credentials, key};
    use commonfabric_core_client::{Entity, Failure, Journal, at};
    let dir = tempfile::tempdir().unwrap();
    let a = Server::start(&dir.path().join("a"), None, 99).await;
    let b = Server::start(&dir.path().join("b"), None, 99).await;
    let mut home = a.connect(Journal(dir.path().join("ada-a")), 1).await;
    let mut remote = b.connect(Journal(dir.path().join("ada-b")), 1).await;
    assert_eq!(
        home.create(true, None, [1; 32]).await.unwrap()["status"],
        "committed"
    );
    assert_eq!(
        remote.create(false, None, [1; 32]).await.unwrap()["status"],
        "committed"
    );
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let link = Delegation::issue(
        &key(1),
        key(2).did().clone(),
        Some(key(99).did().clone()),
        LinkKind::Represents,
        LinkScope::ALL,
        now,
        Some(now + 120_000),
    )
    .unwrap();
    let proof = Revocation::sign(&key(1), key(1).did().clone(), Target::Id(link.id)).unwrap();
    let mut device = credentials(2, 99);
    Arc::get_mut(&mut device).unwrap().chain.push(link);
    let refused = async |server: &commonfabric_core_client::Client| {
        let Err(error) = server.open_further_session(device.clone()).await else {
            panic!("accepted a device without verified authority")
        };
        assert_eq!(
            error.downcast::<Failure>().unwrap().0["reason"],
            "authentication"
        );
    };
    // There is no leased mirror on B, even before the revocation.
    refused(&remote).await;
    let _local = home.open_further_session(device.clone()).await.unwrap();
    let revoke = at(
        &home.home_address().unwrap(),
        Entity::SpaceInstance,
        vec!["revoke-delegation".into()],
    )
    .unwrap();
    let reply = home
        .call(
            &revoke,
            serde_json::json!({"revocation": hex::encode(proof.encode().unwrap())}),
            [2; 32],
            &mut |_| Ok(false),
        )
        .await
        .unwrap();
    assert_eq!(reply["status"], "committed", "{reply}");
    refused(&home).await;
    refused(&remote).await;
    a.stop().await;
    b.stop().await;
}

/// T-IDENT-18. One person has a home on each of two servers that do not know
/// of each other, and one device key with a delegation for each server.
#[tokio::test]
async fn a_delegation_revoked_at_one_home_opens_no_session_at_another() {
    use client_server::{Server, credentials, key};
    use commonfabric_core_client::{Client, Entity, Failure, Journal, at};
    let dir = tempfile::tempdir().unwrap();
    let a = Server::start(&dir.path().join("a"), None, 99).await;
    let b = Server::start(&dir.path().join("b"), None, 98).await;
    let mut home = a.connect(Journal(dir.path().join("ada-a")), 1).await;
    let mut remote = b.connect(Journal(dir.path().join("ada-b")), 1).await;
    for owner in [&mut home, &mut remote] {
        assert_eq!(
            owner.create(true, None, [1; 32]).await.unwrap()["status"],
            "committed"
        );
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let issue = |server: u8| {
        Delegation::issue(
            &key(1),
            key(2).did().clone(),
            Some(key(server).did().clone()),
            LinkKind::Represents,
            LinkScope::ALL,
            now,
            Some(now + 120_000),
        )
        .unwrap()
    };
    let device = |link: &Delegation, deployment| {
        let mut device = credentials(2, deployment);
        Arc::get_mut(&mut device).unwrap().chain.push(link.clone());
        device
    };
    let (on_a, on_b) = (issue(99), issue(98));
    let revoke = async |owner: &mut Client, link: &Delegation| {
        let proof = Revocation::sign(&key(1), key(1).did().clone(), Target::Id(link.id)).unwrap();
        let verb = at(
            &owner.home_address().unwrap(),
            Entity::SpaceInstance,
            vec!["revoke-delegation".into()],
        )
        .unwrap();
        let reply = owner
            .call(
                &verb,
                serde_json::json!({"revocation": hex::encode(proof.encode().unwrap())}),
                [2; 32],
                &mut |_| Ok(false),
            )
            .await
            .unwrap();
        assert_eq!(reply["status"], "committed", "{reply}");
    };
    let refused = async |owner: &Client, link: &Delegation, deployment| {
        let Err(error) = owner.open_further_session(device(link, deployment)).await else {
            panic!("accepted a revoked device")
        };
        assert_eq!(
            error.downcast::<Failure>().unwrap().0["reason"],
            "authentication"
        );
    };
    // The client does not present a delegation to a server it does not name.
    let elsewhere = async || {
        let Err(error) = remote.open_further_session(device(&on_a, 98)).await else {
            panic!("presented a delegation for another server")
        };
        assert!(error.to_string().contains("not for this server"), "{error}");
    };
    drop(home.open_further_session(device(&on_a, 99)).await.unwrap());
    elsewhere().await;
    drop(
        remote
            .open_further_session(device(&on_b, 98))
            .await
            .unwrap(),
    );

    revoke(&mut home, &on_a).await;
    refused(&home, &on_a, 99).await;
    elsewhere().await;
    // Each delegation ends where it was in use. The home that is out of reach
    // changes nothing on the other server.
    a.stop().await;
    drop(
        remote
            .open_further_session(device(&on_b, 98))
            .await
            .unwrap(),
    );
    revoke(&mut remote, &on_b).await;
    refused(&remote, &on_b, 98).await;
    b.stop().await;
}
