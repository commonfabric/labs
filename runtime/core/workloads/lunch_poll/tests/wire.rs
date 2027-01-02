// The directory serves installed plans. Its admission verb binds typed commands
// to the signed session. The native fixture runs the resulting commands together
// so its private probes and store counters stay outside the public protocol.
// The fixture publishes each changed projection to its viewer's PerUser stream.
// Observations come from decoded directory frames, including after reconnect.
use super::*;
use crate::support::{LIMIT, SPACE, Server, Wire, installed};
use commonfabric_core_abi::Core;
use commonfabric_core_exec::client::Event;
use commonfabric_core_ir::plan::PlanHash;
use commonfabric_core_server::protocol::{self as wire, ServerMessage};
use futures_util::{SinkExt, StreamExt};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::{runtime::Runtime, time::timeout};
use tokio_tungstenite::tungstenite::Message;

type Projection = (
    Vec<(TallyRow, Label)>,
    Label,
    Option<OptionId>,
    Vec<((OptionId, Mark), Label)>,
    Label,
    bool,
    bool,
);

fn pack(viewer: Viewer, counter: u64, view: &View) -> String {
    let label = |l: &FactoredLabel| Label {
        confidentiality: l.confidentiality().to_vec(),
        integrity: l.integrity().to_vec(),
    };
    let value: Projection = (
        view.tally
            .iter()
            .map(|r| (r.value.clone(), label(&r.label)))
            .collect(),
        label(&view.tally_label),
        view.winner,
        view.own_marks
            .iter()
            .map(|r| (r.value, label(&r.label)))
            .collect(),
        label(&view.own_marks_label),
        view.voting_enabled,
        view.host_controls,
    );
    serde_json::to_string(&(viewer, counter, value)).unwrap()
}
fn unpack(viewer: Viewer, payload: &str) -> (u64, View) {
    let (recipient, counter, value): (Viewer, u64, Projection) =
        serde_json::from_str(payload).unwrap();
    assert_eq!(recipient, viewer);
    let (tally, tally_label, winner, marks, own_marks_label, voting_enabled, host_controls) = value;
    (
        counter,
        View {
            tally: tally
                .into_iter()
                .map(|(value, l)| Labeled {
                    value,
                    label: l.try_into().unwrap(),
                })
                .collect(),
            tally_label: tally_label.try_into().unwrap(),
            winner,
            own_marks: marks
                .into_iter()
                .map(|(value, l)| Labeled {
                    value,
                    label: l.try_into().unwrap(),
                })
                .collect(),
            own_marks_label: own_marks_label.try_into().unwrap(),
            voting_enabled,
            host_controls,
        },
    )
}

fn projections(viewer: Viewer, bytes: &[u8], delta: bool) -> BTreeMap<u64, View> {
    use commonfabric_core_exec::client::views::Edit;
    let changes = commonfabric_core_abi::decode_projection(bytes, delta).unwrap();
    changes
        .values()
        .flatten()
        .filter_map(|edit| {
            let Edit::Update { fields, .. } = edit else {
                return None;
            };
            let Stored::Text(bytes) = fields.get(&0)?.as_ref()?.value.as_ref()? else {
                return None;
            };
            Some(unpack(viewer, &text(&Text::from_index_key(bytes).unwrap())))
        })
        .collect()
}

async fn receive(socket: &mut Wire) -> ServerMessage {
    let Some(Ok(Message::Binary(bytes))) = timeout(LIMIT, socket.next()).await.unwrap() else {
        panic!("expected a directory delivery")
    };
    ServerMessage::decode(&bytes).unwrap()
}

struct Service {
    server: Server,
    space: [u8; 32],
    instance: [u8; 32],
    hash: PlanHash,
    sockets: BTreeMap<Viewer, Wire>,
    viewers: BTreeMap<String, Viewer>,
}

impl Service {
    async fn socket(&mut self, viewer: Viewer) -> &mut Wire {
        match self.sockets.entry(viewer) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(self.server.connect(&signing_key(viewer)).await),
        }
    }

    async fn subscribe(&mut self, viewer: Viewer) -> View {
        let request = wire::ClientMessage::Subscribe(wire::SubscribeMessage {
            sub_id: 1,
            request_id: 1,
            space: self.space.to_vec(),
            instance: self.instance.to_vec(),
            view: 0,
            parameters: vec![],
            window: wire::ViewWindow {
                cursor: vec![],
                count: 1024,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
            session_values: vec![],
        });
        let socket = self.socket(viewer).await;
        socket
            .send(Message::Binary(request.encode().unwrap().into()))
            .await
            .unwrap();
        let reply = receive(socket).await;
        let ServerMessage::First(first) = reply else {
            panic!("{reply:?}")
        };
        projections(viewer, &first.rows, false)
            .pop_last()
            .map(|(_, view)| view)
            .unwrap_or_default()
    }

    async fn send(
        &mut self,
        viewer: Viewer,
        handler: HandlerId,
        id: Vec<u8>,
        payload: &str,
    ) -> wire::FrameMessage {
        let event = Event {
            subscription: 1,
            id: id.clone(),
            space: self.space.to_vec(),
            instance: self.instance.to_vec(),
            plan: self.hash,
            handler,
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
            arguments: [(
                0,
                Datum::new(
                    Value::Text(string(payload)),
                    LabelDictionary::new().public(),
                ),
            )]
            .into(),
            dependencies: vec![],
        };
        let socket = self.socket(viewer).await;
        socket
            .send(Message::Binary(Core::encode_event(&event).unwrap().into()))
            .await
            .unwrap();
        let reply = receive(socket).await;
        let ServerMessage::Frame(frame) = reply else {
            panic!("{reply:?}")
        };
        assert_eq!(frame.replies.len(), 1);
        assert_eq!(frame.replies[0].client_event_id, id);
        frame
    }

    async fn invoke(
        &mut self,
        viewer: Viewer,
        handler: HandlerId,
        id: Vec<u8>,
        payload: &str,
    ) -> Box<wire::call::ReceivedOutcome> {
        let frame = self.send(viewer, handler, id.clone(), payload).await;
        let outcome = frame.replies.into_iter().next().unwrap();
        let wire::Outcome::Receipt(receipt) = outcome.kind else {
            panic!("{outcome:?}")
        };
        assert_eq!(receipt.event.as_ref(), Some(&id));
        receipt
    }

    async fn publish(&mut self, viewer: Viewer, counter: u64, view: &View) -> View {
        let payload = pack(viewer, counter, view);
        let frame = self
            .send(
                viewer,
                HandlerId(0),
                u128::from(counter).to_le_bytes().to_vec(),
                &payload,
            )
            .await;
        let [delta] = &frame.deltas[..] else {
            panic!("missing private view: {:?}", frame.outcomes)
        };
        assert_eq!(delta.sub_id, 1);
        let mut rows = projections(viewer, &delta.delta, true);
        assert_eq!(rows.len(), 1);
        let next = rows.remove(&counter).expect("missing projection");
        assert_eq!(next, *view);
        next
    }

    async fn admit(&mut self, request: &Request, counter: u64) -> Result<Request, SubjectError> {
        let mut id = vec![u8::from(request.retry_key.is_some())];
        id.extend(u128::from(request.retry_key.unwrap_or(counter)).to_le_bytes());
        let payload =
            serde_json::to_string(&(request.at, &request.action, request.named_principal))
                .map_err(backend)?;
        let receipt = self
            .invoke(
                request.session,
                HandlerId(handler(&request.action)),
                id,
                &payload,
            )
            .await;
        let Disposition::Committed {
            result: wire::Shown::Value(Stored::Record(fields)),
            ..
        } = &receipt.disposition
        else {
            panic!("{receipt:?}")
        };
        let Stored::Text(payload) = &fields[&0] else {
            panic!("expected command")
        };
        let Stored::Opaque(actor) = &fields[&1] else {
            panic!("expected principal")
        };
        let actor = text(&Text::from_index_key(actor).map_err(backend)?);
        let session = self.viewers[&actor];
        assert_eq!(session, request.session);
        let (at, action, named_principal) =
            serde_json::from_str(&text(&Text::from_index_key(payload).map_err(backend)?))
                .map_err(backend)?;
        Ok(Request {
            at,
            action,
            named_principal,
            session,
            retry_key: request.retry_key,
        })
    }
}

pub struct Subject {
    service: Option<Service>,
    rt: Runtime,
    seed: ReferenceSubject,
    counter: u64,
    views: BTreeMap<Viewer, Observations>,
}

impl Subject {
    pub fn new() -> Result<Self, SubjectError> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(backend)?;
        Ok(Self {
            service: None,
            rt,
            seed: ReferenceSubject::new()?,
            counter: 0,
            views: Default::default(),
        })
    }
    pub fn reopened_fixture(mut self) -> Self {
        self.seed.reopen_after_seed = true;
        self
    }
    pub fn restarting_wal(mut self) -> Self {
        self.seed.restart_wal = true;
        self
    }
    fn release(&mut self) {
        let service = self.service.as_mut().unwrap();
        for (&viewer, sub) in &mut self.seed.subscribers {
            let observed = self.views.entry(viewer).or_insert_with(|| {
                self.rt.block_on(service.subscribe(viewer));
                Default::default()
            });
            for view in sub.deliveries.drain(..) {
                self.counter += 1;
                let next = self
                    .rt
                    .block_on(service.publish(viewer, self.counter, &view));
                observed.deliveries.push(next.clone());
                observed.view = next;
            }
        }
    }
}
impl Drop for Subject {
    fn drop(&mut self) {
        if let Some(service) = self.service.take() {
            drop(service.sockets);
            self.rt.block_on(service.server.stop());
        }
    }
}

impl LunchPollSubject for Subject {
    fn seed_profiles(&mut self, seed: Seed<'_>) -> Result<(), SubjectError> {
        let dir = self.seed.dir.path();
        let plan = wire_plan();
        let path = dir.join("admission.plan");
        fs::write(&path, encode_executable(&plan).unwrap()).unwrap();
        let assets = commonfabric_core_server::http::PlanAssets::load(&[path]).unwrap();
        installed::seed(
            dir,
            SPACE,
            &plan,
            assets,
            &[seed.host.0],
            Default::default(),
        );
        let mut viewers = BTreeMap::new();
        let mut store = Store::open(installed::path(dir, SPACE)).map_err(backend)?;
        let instance = *store
            .configured_instance(plan.header.lineage)
            .unwrap()
            .as_bytes();
        for profile in seed.profiles {
            let key = signing_key(profile.viewer);
            viewers.insert(key.did().to_string(), profile.viewer);
            if profile.viewer != seed.host {
                use commonfabric_core_store::members::{Role, Subject};
                store
                    .set_member(
                        Subject::Principal(PrincipalId(key.did().digest())),
                        Some(Role::Writer),
                    )
                    .map_err(backend)?;
            }
        }
        store.park().map_err(backend)?;
        self.service = Some(Service {
            viewers,
            space: installed::id(SPACE),
            instance,
            hash: executable_hash(&plan).map_err(backend)?,
            server: self.rt.block_on(Server::start(dir)),
            sockets: Default::default(),
        });
        self.seed.seed_profiles(seed)
    }
    fn submit_batch(&mut self, requests: &[Request]) -> Result<Commit, SubjectError> {
        let service = self.service.as_mut().unwrap();
        let mut admitted = Vec::new();
        for request in requests {
            self.counter += 1;
            admitted.push(self.rt.block_on(service.admit(request, self.counter))?);
        }
        let commit = self.seed.submit_batch(&admitted)?;
        self.release();
        Ok(commit)
    }
    fn subscribe_tally(&mut self, v: Viewer) -> Result<(), SubjectError> {
        self.seed.subscribe_tally(v)?;
        self.release();
        Ok(())
    }
    fn subscribe_own_mark(&mut self, v: Viewer) -> Result<(), SubjectError> {
        self.seed.subscribe_own_mark(v)?;
        self.release();
        Ok(())
    }
    fn unsubscribe(&mut self, v: Viewer) -> Result<(), SubjectError> {
        self.views.remove(&v);
        let request = wire::ClientMessage::Unsubscribe(wire::UnsubscribeMessage { sub_id: 1 });
        let socket = self.service.as_mut().unwrap().sockets.get_mut(&v).unwrap();
        self.rt
            .block_on(socket.send(Message::Binary(request.encode().unwrap().into())))
            .unwrap();
        self.seed.unsubscribe(v)
    }
    fn reopen_from_disk(&mut self) -> Result<(), SubjectError> {
        let service = self.service.take().unwrap();
        drop(service.sockets);
        self.rt.block_on(service.server.stop());
        self.seed.reopen_from_disk()?;
        self.service = Some(Service {
            server: self.rt.block_on(Server::start(self.seed.dir.path())),
            sockets: Default::default(),
            ..service
        });
        for viewer in self.views.keys() {
            let restored = self
                .rt
                .block_on(self.service.as_mut().unwrap().subscribe(*viewer));
            assert_eq!(restored, self.views[viewer].view);
        }
        self.release();
        Ok(())
    }
    fn read_observations(&mut self, v: Viewer) -> Result<Observations, SubjectError> {
        let observed = self
            .views
            .get_mut(&v)
            .ok_or_else(|| backend("missing subscription"))?;
        Ok(Observations {
            view: observed.view.clone(),
            deliveries: std::mem::take(&mut observed.deliveries),
        })
    }
    fn durable_votes(&mut self) -> Result<Vec<StoredVote>, SubjectError> {
        self.seed.durable_votes()
    }
    fn durable_label_classes(&mut self) -> Result<Vec<FactoredLabel>, SubjectError> {
        self.seed.durable_label_classes()
    }
    fn tally_eval_count(&mut self) -> Result<u64, SubjectError> {
        self.seed.tally_eval_count()
    }
}

/// The directory admits a command with the principal of the signed session.
/// The caller supplies only the payload, including any claimed voter.
fn wire_plan() -> commonfabric_core_ir::plan::ExecutablePlan {
    use crate::plan::{Body, required, ret, row};
    use commonfabric_core_ir::plan::*;
    use commonfabric_core_workloads::PlanBuilder;
    let mut builder = PlanBuilder::new(LineageId([32; 32]));
    let text = builder.ty(TypeDef::String);
    let principal = builder.ty(TypeDef::Principal);
    let arguments = builder.ty(row([(FieldId(0), text)]));
    let result = builder.ty(TypeDef::Record {
        fields: [(0, required(text)), (1, required(principal))].into(),
    });
    let signature = builder.ty(TypeDef::Signature {
        parameters: vec![arguments],
        result,
    });
    let relation = RelationId(0);
    let reference = builder.ty(TypeDef::Reference {
        kind: RefKind::RowRef {
            row_type: arguments,
        },
    });
    let mut command = |publish: bool| {
        let mut body = Body::new(&[arguments]);
        let mut effects = EffectSummary::default();
        effects.context.insert(ContextValue::Principal);
        effects.reads.relations.insert(relation);
        effects.reads.fields.insert(FieldUse {
            relation,
            field: FieldId(0),
        });
        if publish {
            effects.creates.insert(relation);
            body.value(
                reference,
                Operation::RowCreate {
                    relation,
                    site: SiteId([33; 32]),
                    record: ValueId(0),
                },
            );
        }
        let payload = body.read(text, 0, FieldId(0));
        let actor = body.value(
            principal,
            Operation::Context {
                value: ContextValue::Principal,
            },
        );
        let returned = body.value(
            result,
            Operation::RecordNew {
                fields: vec![
                    RecordEntry {
                        field: 0,
                        value: payload,
                    },
                    RecordEntry {
                        field: 1,
                        value: actor,
                    },
                ],
            },
        );
        let function = builder.function(Function {
            signature,
            kind: FunctionKind::Handler,
            locals: vec![],
            calls: Default::default(),
            result_label: LabelExpr::Dynamic,
            effects: effects.clone(),
            body: body.finish(ret(returned)),
        });
        (function, effects)
    };
    let (function, effects) = command(false);
    let (publisher, publish_effects) = command(true);
    let mut plan = builder.finish();
    plan.relations.insert(
        relation,
        RelationDef {
            row_type: arguments,
            kind: RowKind::Record,
            scope: Scope::PerUser,
            fields: [(
                FieldId(0),
                FieldDef {
                    ty: required(text),
                    nested_path: None,
                    storage: StorageClass::Packed,
                    default: None,
                    floor: None,
                    write_ceiling: None,
                },
            )]
            .into(),
            owner_column: None,
            policies: Default::default(),
            allow_skip: false,
            indexes: Default::default(),
            source: RelationSource::Stored,
        },
    );
    let input = ViewInput::Relation { relation };
    plan.queries.insert(
        QueryId(0),
        QueryDef {
            parameters: vec![],
            nodes: vec![QueryNode {
                row_type: arguments,
                operator: Operator::Scan { relation },
            }],
            output: QueryEdge {
                node: NodeId(0),
                row_type: arguments,
            },
            viewer_dependent: true,
            inputs: [input.clone()].into(),
            identity: ElementIdentity::Input { from: NodeId(0) },
            row_set_mode: RowSetMode::Strict,
            evaluation: Evaluation::Recompute,
            guards: vec![],
        },
    );
    plan.views.insert(
        ViewId(0),
        ViewDef {
            query: QueryId(0),
            row_type: arguments,
            demand: Demand::Maintained,
            inputs: [input].into(),
            kept: None,
            template: None,
            label: LabelExpr::Dynamic,
        },
    );
    plan.header.execution_profile = commonfabric_core_verify::BOOTSTRAP_EXECUTION_PROFILE;
    // Zero publishes a projection. The remaining IDs match handler(action)
    // so the directory scopes retries to both the verb and the principal.
    for id in (0..=9).chain(15..=18) {
        let (function, effects) = if id == 0 {
            (publisher, &publish_effects)
        } else {
            (function, &effects)
        };
        plan.handlers.insert(
            HandlerId(id),
            HandlerDef {
                function,
                argument_row_type: arguments,
                result,
                state: Default::default(),
                exported_verb: Some(VerbId(id)),
                bound: false,
                effects: effects.clone(),
            },
        );
        plan.interface.verbs.insert(
            VerbId(id),
            ExportVerb {
                name: ExportName {
                    current: format!("admit{id}").as_str().into(),
                    former: Default::default(),
                },
                handler: HandlerId(id),
                argument_row_type: arguments,
                result,
                effects: effects.clone(),
                caller_requirements: None,
                work: WorkCounts {
                    rows_returned: false,
                    changes_since_read: false,
                    relations_scanned: Default::default(),
                    reference_hops: 0,
                    other_spaces: 0,
                    first_result_round_trips: 0,
                },
            },
        );
    }
    plan
}
