//! Resolves compiled input nodes against leased projections and releases
//! recomputed views through the same CRAB codecs as local subscriptions.

use super::*;
use crate::{
    config::PeerInput,
    describe::Delivery as Projection,
    http::PlanAssets,
    protocol::{
        ClientMessage, ReadOptions, RefusalMessage, ServerMessage, SubscribeMessage, WindowMessage,
        with_generation,
    },
};
use commonfabric_core_exec::{
    Datum, Refusal as EvalError, Value,
    client::{
        BrowserPolicy, BrowserSession, BrowserSubscription, ConfirmedDelta, First, Frame,
        release::{CheckedFrame, Recipient, Release},
        views,
    },
    eval::{EvalCounters, Evaluator, OutputRow, QueryBindings, QueryOutput, constant_datum},
    remote::{RemoteField, RemoteStageRequest},
    runtime::QueryOrder,
    subs::ViewWindow,
};
use commonfabric_core_ir::identity::{Id, SpaceIdentity};
use commonfabric_core_kernel::LabelDictionary;
use std::rc::Rc;
use tokio::sync::{Notify, mpsc as channel};

#[derive(Default)]
pub(super) struct Inputs(BTreeMap<(Key, u32), Arc<Bindings>>);

struct Bindings {
    hash: PlanHash,
    slots: BTreeMap<InputId, TargetInput>,
}

struct TargetInput {
    peer: MlDsa65Did,
    space: Key,
    generation: u64,
    view: ViewId,
    resource: Key,
    grant: Key,
}

impl Inputs {
    pub(super) fn new(
        config: Vec<PeerInput>,
        routes: &BTreeMap<MlDsa65Did, Route>,
    ) -> HostResult<Self> {
        let mut inputs = Self::default();
        for item in config {
            let space = space_digest(&item.space_id).ok_or("Invalid consumer")?;
            let hash = PlanHash(decode_hex(&item.plan_hash).ok_or("Invalid consumer plan")?);
            let peer = item.peer.parse()?;
            let target = TargetInput {
                peer,
                space: space_digest(&item.source_space).ok_or("Invalid source")?,
                generation: item.generation,
                view: ViewId(item.export_view),
                resource: decode_hex(&item.resource).ok_or("Invalid resource")?,
                grant: decode_hex(&item.grant).ok_or("Invalid grant")?,
            };
            let bindings = Arc::get_mut(inputs.0.entry((space, item.view)).or_insert_with(|| {
                Arc::new(Bindings {
                    hash,
                    slots: Default::default(),
                })
            }))
            .ok_or("Shared peer configuration")?;
            if !routes.contains_key(&target.peer)
                || bindings.hash != hash
                || bindings.slots.len() >= 64
                || bindings.slots.insert(InputId(item.input), target).is_some()
            {
                return Err("Invalid or duplicate peer input".into());
            }
        }
        Ok(inputs)
    }
}

struct Attached {
    _cancel: tokio_util::sync::DropGuard,
    serial: u64,
    windows: channel::Sender<WindowMessage>,
}

struct Packet {
    id: u32,
    serial: u64,
    terminal: bool,
    bytes: Vec<u8>,
    roles: Option<SpaceRoles>,
    accepted: Option<tokio::sync::oneshot::Sender<bool>>,
    mirrors: Vec<(MlDsa65Did, Key, u64)>,
}

/// One scheduler per authenticated socket. A serial distinguishes a queued
/// delivery from a later use of the same client subscription identifier.
pub(crate) struct Scheduler {
    pool: Arc<PeerPool>,
    token: Key,
    browser: BrowserSession,
    engine: bool,
    next: u64,
    local: BTreeSet<u32>,
    active: BTreeMap<u32, Attached>,
    send: channel::Sender<Packet>,
    packets: channel::Receiver<Packet>,
}

impl Scheduler {
    pub(crate) fn new(pool: &Arc<PeerPool>, token: Key, engine: bool) -> Option<Self> {
        let principal = pool.sessions.principal(&token)?;
        let mut id = vec![0; 32];
        getrandom::fill(&mut id).ok()?;
        let browser = BrowserSession {
            id,
            principal: MlDsa65Did::from_digest(principal.0).to_string(),
        };
        let (send, packets) = channel::channel(8);
        Some(Self {
            pool: pool.clone(),
            token,
            browser,
            engine,
            next: 0,
            local: Default::default(),
            active: Default::default(),
            send,
            packets,
        })
    }

    /// A mixed engine socket exposes one public session on every full baseline.
    pub(crate) fn bind_local(&self, bytes: &mut Vec<u8>) -> Option<()> {
        if self.engine {
            let (mut message, generation) = ServerMessage::decode_positioned(bytes).ok()?;
            if let ServerMessage::First(first) = &mut message
                && commonfabric_core_abi::resolve::first_target(&first.dictionaries.identifiers)
                    .is_some()
            {
                commonfabric_core_abi::session::bind_first_session(
                    &mut first.dictionaries.identifiers,
                    self.browser.id.as_slice().try_into().ok()?,
                )?;
                *bytes = message.encode().ok()?;
                if let Some(generation) = generation {
                    *bytes = with_generation(std::mem::take(bytes), generation).ok()?;
                }
            }
        }
        Some(())
    }

    pub(crate) fn route(&mut self, bytes: &[u8]) -> Option<bool> {
        if !matches!(bytes.get(5), Some(0..=2)) {
            return Some(false);
        }
        let Ok((message, options, None)) = ClientMessage::decode_scoped(bytes) else {
            return Some(false);
        };
        match message {
            ClientMessage::Subscribe(request) => {
                let id = request.sub_id;
                let binding = Key::try_from(request.space.as_slice())
                    .ok()
                    .and_then(|space| self.pool.inputs.0.get(&(space, request.view)));
                if self.active.contains_key(&id) {
                    return None;
                }
                let Some(binding) = binding else {
                    if !options.once {
                        if self.local.len() >= 65536 {
                            return None;
                        }
                        self.local.insert(id);
                    }
                    return Some(false);
                };
                if self.local.contains(&id) || self.active.len() >= 64 {
                    return None;
                }
                self.next = self.next.checked_add(1)?;
                let (windows, receive) = channel::channel(8);
                let stop = self.pool.stop.child_token();
                self.active.insert(
                    id,
                    Attached {
                        _cancel: stop.clone().drop_guard(),
                        serial: self.next,
                        windows,
                    },
                );
                let job = Job {
                    pool: self.pool.clone(),
                    token: self.token,
                    serial: self.next,
                    binding: binding.clone(),
                    browser: self.browser.clone(),
                    engine: self.engine,
                    request,
                    options,
                    send: self.send.clone(),
                };
                self.pool.tasks.spawn(job.run(stop, receive));
                Some(true)
            }
            ClientMessage::Unsubscribe(m) => {
                self.local.remove(&m.sub_id);
                Some(self.active.remove(&m.sub_id).is_some())
            }
            ClientMessage::Window(m) if self.active.contains_key(&m.sub_id) => {
                self.active[&m.sub_id].windows.try_send(m).ok()?;
                Some(true)
            }
            _ => Some(false),
        }
    }

    pub(crate) async fn next(&mut self) -> Option<Vec<u8>> {
        loop {
            let packet = self.packets.recv().await?;
            if self
                .active
                .get(&packet.id)
                .is_none_or(|a| a.serial != packet.serial)
            {
                continue;
            }
            let viewer = self.pool.sessions.principal(&self.token)?;
            if packet
                .roles
                .as_ref()
                .is_some_and(|roles| !role(viewer, roles).is_some_and(Role::can_read))
            {
                return None;
            }
            if let Some(accepted) = packet.accepted {
                let current = packet.mirrors.into_iter().all(|(peer, key, position)| {
                    self.pool
                        .image(&peer, key)
                        .is_ok_and(|image| image.source_position == position)
                });
                if accepted.send(current).is_err() || !current {
                    continue;
                }
            }
            if packet.terminal {
                self.active.remove(&packet.id);
            }
            return Some(packet.bytes);
        }
    }
}

impl PeerPool {
    pub(crate) fn schedules(&self) -> bool {
        !self.inputs.0.is_empty()
    }
}

struct Job {
    pool: Arc<PeerPool>,
    token: Key,
    serial: u64,
    binding: Arc<Bindings>,
    browser: BrowserSession,
    engine: bool,
    request: SubscribeMessage,
    options: ReadOptions,
    send: channel::Sender<Packet>,
}

struct Handles {
    pool: Arc<PeerPool>,
    keys: BTreeMap<InputId, (MlDsa65Did, Key)>,
}

impl Drop for Handles {
    fn drop(&mut self) {
        if self.keys.is_empty() {
            return;
        }
        let keys = std::mem::take(&mut self.keys);
        let pool = self.pool.clone();
        self.pool.tasks.spawn_blocking_on(
            move || {
                for (_, (peer, key)) in keys {
                    let _ = pool.release(&peer, key);
                }
            },
            &self.pool.runtime,
        );
    }
}

struct View {
    assets: Arc<PlanAssets>,
    identity: SpaceIdentity,
    instance: Key,
    generation: u64,
    projection: Option<Projection>,
    recipient: Recipient,
    params: Vec<Literal>,
}

impl Job {
    async fn run(mut self, stop: CancellationToken, mut windows: channel::Receiver<WindowMessage>) {
        let tx = self.send.clone();
        let result = tokio::select! {
            _ = stop.cancelled() => return,
            _ = tx.closed() => return,
            result = self.stream(&mut windows) => result,
        };
        if result.is_err() {
            let id = self.request.sub_id;
            let refusal = ServerMessage::Refusal(RefusalMessage {
                seq: 1,
                sub_id: id,
                request_id: self.request.request_id,
                reason: crate::protocol::Refusal::Refused,
            });
            if let Ok(bytes) = refusal.encode() {
                let _ = self
                    .send
                    .send(Packet {
                        id,
                        serial: self.serial,
                        terminal: true,
                        bytes,
                        roles: None,
                        accepted: None,
                        mirrors: vec![],
                    })
                    .await;
            }
        }
    }

    async fn stream(&mut self, windows: &mut channel::Receiver<WindowMessage>) -> Outcome<()> {
        let state = self.pool.state()?;
        let space = self.request.space.as_slice().try_into().map_err(invalid)?;
        let endpoint = state.peer_endpoint(space).await.map_err(invalid)?;
        let actor = self.pool.sessions.principal(&self.token).ok_or(Refusal)?;
        if !role(actor, &endpoint.roles).is_some_and(Role::can_read)
            || self.request.window.count > 65536
        {
            return Err(Refusal);
        }
        let (_pin, _output) = live::Watch::attach(&state, &endpoint, actor)?;
        let hash = self.binding.hash;
        let requested = self.request.instance.clone();
        let root = requested.is_empty();
        let assets = endpoint.plans.clone();
        let (instance, generation, identity) = state
            .peer_read(&endpoint.queue, move |store| -> HostResult<_> {
                let installed = assets.root(hash).ok_or("Missing peer plan")?;
                let lineage = installed.installed.verified().header.lineage;
                let configured = crate::exec_core::install::configured(store, lineage)?
                    .ok_or("Missing peer instance")?;
                let (row, generation) = store.reader()?.read(|s| {
                    let row = if requested.is_empty() {
                        s.root_instance()?
                    } else {
                        s.instance(Id::from_bytes(requested.as_slice().try_into().map_err(
                            |_| commonfabric_core_store::binding::Error::Format("Invalid instance"),
                        )?))?
                    };
                    Ok((row, s.image_positions()?.generation))
                })?;
                let row = row
                    .filter(|r| r.id == configured.id && r.plan == hash && r.owner.is_none())
                    .ok_or("Unbound peer instance")?;
                Ok((*row.id.as_bytes(), generation, store.space_identity()?))
            })
            .await
            .map_err(invalid)?
            .map_err(invalid)?;
        self.request.instance = instance.to_vec();
        let verified = endpoint
            .plans
            .root(hash)
            .ok_or(Refusal)?
            .installed
            .verified();
        let plan = verified.executable();
        let projection = if !self.engine || self.options.projection.is_some() {
            Some(Projection::new(hash, plan, &mut self.request, &self.options).ok_or(Refusal)?)
        } else {
            None
        };
        let mut view = View {
            assets: endpoint.plans.clone(),
            instance,
            identity,
            generation,
            projection,
            recipient: Recipient::new(self.browser.clone()),
            params: commonfabric_core_abi::view_parameters(&self.request.parameters)
                .ok_or(Refusal)?,
        };
        let wake = Arc::new(Notify::new());
        let mut handles = None;
        let mut window = None;
        let mut renewal = tokio::time::Instant::now();
        let lineage = plan.header.lineage;
        loop {
            if self.pool.sessions.principal(&self.token) != Some(actor)
                || !role(actor, &endpoint.roles).is_some_and(Role::can_read)
            {
                return Err(Refusal);
            }
            if handles.is_none() {
                match self.wave(plan, &view.params, wake.clone()).await {
                    Ok(next) => {
                        // A reconnect may span an installation or a change of root.
                        state
                            .peer_read(&endpoint.queue, move |store| -> HostResult<()> {
                                let installed =
                                    crate::exec_core::install::configured(store, lineage)?
                                        .ok_or("Missing peer instance")?;
                                let current = store.reader()?.read(|s| {
                                    Ok(s.image_positions()?.generation == generation
                                        && (!root
                                            || s.root_instance()?
                                                .is_some_and(|r| r.id == installed.id)))
                                })?;
                                if !current
                                    || installed.id.as_bytes() != &instance
                                    || installed.plan != hash
                                    || installed.owner.is_some()
                                {
                                    return Err("Peer instance changed".into());
                                }
                                Ok(())
                            })
                            .await
                            .map_err(invalid)?
                            .map_err(invalid)?;
                        handles = Some(next);
                        renewal = tokio::time::Instant::now() + Duration::from_millis(LEASE_MS / 2);
                    }
                    Err(Unavailable(Missing::Unreachable | Missing::Lease)) => {
                        tokio::select! {
                            _ = tokio::time::sleep(Duration::from_millis(200)) => continue,
                            _ = state.stopping.cancelled() => return Ok(()),
                        }
                    }
                    Err(e) => return Err(e),
                }
            }
            let mut images = BTreeMap::new();
            let mut mirrors = Vec::new();
            for (&input, (peer, key)) in &handles.as_ref().ok_or(Refusal)?.keys {
                let Ok(image) = self.pool.image(peer, *key) else {
                    break;
                };
                mirrors.push((peer.clone(), *key, image.source_position));
                images.insert(input, image);
            }
            if images.len() != self.binding.slots.len() {
                handles = None;
                continue;
            }
            // Keep the previous recipient until the socket has rechecked every
            // lease. A newer push while queued must diff against that baseline.
            let previous = view.recipient.clone();
            if let Some(bytes) = view.render(self, &images, window.clone())? {
                let (accepted, receipt) = tokio::sync::oneshot::channel();
                let packet = Packet {
                    accepted: Some(accepted),
                    id: self.request.sub_id,
                    serial: self.serial,
                    terminal: self.options.once,
                    bytes,
                    roles: Some(endpoint.roles.clone()),
                    mirrors,
                };
                self.send.send(packet).await.map_err(invalid)?;
                if !receipt.await.map_err(invalid)? {
                    view.recipient = previous;
                    continue;
                }
                if let Some(change) = window.take() {
                    self.request.window = change.window;
                }
                if self.options.once {
                    return Ok(());
                }
            }
            tokio::select! {
                _ = state.stopping.cancelled() => return Ok(()),
                _ = wake.notified() => {},
                _ = tokio::time::sleep_until(renewal) => handles = None,
                m = windows.recv() => match m {
                    Some(m) => window = Some(m),
                    None => return Ok(()),
                },
            }
        }
    }

    /// Each pin gets one multiplexed wave of leased stage reads.
    async fn wave(
        &self,
        plan: &ExecutablePlan,
        params: &[Literal],
        wake: Arc<Notify>,
    ) -> Outcome<Handles> {
        let view = plan.views.get(&ViewId(self.request.view)).ok_or(Refusal)?;
        let query = &plan.queries[&view.query];
        if query.parameters.len() != params.len()
            || query
                .parameters
                .iter()
                .any(|p| p.source != ParameterSource::Caller)
            || query.inputs.iter().any(|i| {
                !matches!(
                    i,
                    ViewInput::Binding { .. } | ViewInput::MirrorPosition { .. }
                )
            })
        {
            return Err(Refusal);
        }
        let labels = LabelDictionary::new();
        let mut caller = BTreeMap::new();
        for (parameter, literal) in query.parameters.iter().zip(params) {
            let ty = FieldType {
                ty: parameter.ty,
                optional: false,
                requires_integrity: None,
            };
            let datum = constant_datum(literal, &labels.public());
            caller.insert(parameter.id, RemoteField::pack(plan, &ty, &datum, &labels)?);
        }
        let mut groups = BTreeMap::<_, Vec<_>>::new();
        let mut seen = BTreeMap::new();
        for node in &query.nodes {
            let Operator::Input { input, arguments } = &node.operator else {
                continue;
            };
            let binding = self.binding.slots.get(input).ok_or(Refusal)?;
            let def = &plan.inputs[input];
            if !matches!(
                def.kind,
                InputKind::Reference { .. } | InputKind::Query { .. }
            ) || def.requires_integrity.is_some()
                || def.wish.is_some()
            {
                return Err(Refusal);
            }
            // Each input has one leased image. Two different bindings of the
            // same input cannot share it.
            if let Some(previous) = seen.insert(*input, arguments) {
                if previous != arguments {
                    return Err(Refusal);
                }
                continue;
            }
            let TypeDef::Row { fields } = &plan.types[node.row_type.0 as usize] else {
                return Err(Refusal);
            };
            if fields.values().any(|f| f.requires_integrity.is_some()) {
                return Err(Refusal);
            }
            let stage = RemoteStageRequest {
                source_space: binding.space,
                generation: binding.generation,
                export_view: binding.view,
                parameters: bind_arguments(&caller, arguments)?,
                projected_fields: fields.keys().copied().collect(),
                window: 65536,
                viewer_clearance: binding.grant,
            };
            groups
                .entry(binding.peer.clone())
                .or_default()
                .push((*input, stage, binding.resource));
        }
        if seen.len() != self.binding.slots.len() {
            return Err(Refusal);
        }
        let mut workers = tokio::task::JoinSet::new();
        for (peer, stages) in groups {
            let pool = self.pool.clone();
            let viewer = self
                .browser
                .principal
                .parse::<MlDsa65Did>()
                .map_err(invalid)?;
            let wake = wake.clone();
            workers.spawn_blocking(move || {
                let until = now() + LEASE_MS;
                let mut handles = Handles {
                    pool: pool.clone(),
                    keys: Default::default(),
                };
                let mut queries = Vec::with_capacity(stages.len());
                for (input, stage, resource) in stages {
                    let mut key = [0; 32];
                    getrandom::fill(&mut key).map_err(invalid)?;
                    let mut query = Query::for_session(
                        stage,
                        resource,
                        until,
                        viewer.clone(),
                        &peer,
                        &pool.key,
                    )?;
                    query.listener = Some((key, wake.clone()));
                    handles.keys.insert(input, (peer.clone(), key));
                    queries.push(query);
                }
                for reply in pool.fanout(&peer, &queries)? {
                    reply?;
                }
                Ok(handles)
            });
        }
        let mut all = Handles {
            pool: self.pool.clone(),
            keys: Default::default(),
        };
        while let Some(result) = workers.join_next().await {
            all.keys.append(&mut result.map_err(invalid)??.keys);
        }
        Ok(all)
    }
}

/// Resolves only direct caller arguments. Ambient values and computed
/// arguments require their own evidence before they can cross a peer boundary.
fn bind_arguments<T: Clone>(
    caller: &BTreeMap<ParameterId, T>,
    arguments: &BTreeMap<ParameterId, QueryArgument>,
) -> Outcome<BTreeMap<ParameterId, T>> {
    arguments
        .iter()
        .map(|(&target, argument)| {
            let QueryArgument::Parameter { id } = argument else {
                return Err(Refusal);
            };
            Ok((target, caller.get(id).ok_or(Refusal)?.clone()))
        })
        .collect()
}

#[derive(Default)]
struct LeasedQueries(BTreeMap<InputId, (BTreeMap<ParameterId, Datum>, QueryOutput)>);

impl QueryBindings for LeasedQueries {
    fn input(
        &self,
        input: InputId,
        parameters: &BTreeMap<ParameterId, Datum>,
    ) -> Result<QueryOutput, EvalError> {
        let (expected, output) = self.0.get(&input).ok_or(EvalError::Missing)?;
        if expected != parameters {
            return Err(EvalError::InvalidInput);
        }
        Ok(output.clone())
    }

    fn collection_point(&self, _: &FieldUse, _: &Datum) -> Result<QueryOutput, EvalError> {
        Err(EvalError::Missing)
    }

    fn project(&self, _: &Operator, _: &[OutputRow]) -> Result<QueryOutput, EvalError> {
        Err(EvalError::Missing)
    }
}

impl View {
    /// Restores evidence in the consumer dictionary before the evaluator sees
    /// any input, including the existence label of an empty projection.
    fn render(
        &mut self,
        job: &Job,
        images: &BTreeMap<InputId, RemoteStageResponse>,
        window: Option<WindowMessage>,
    ) -> Outcome<Option<Vec<u8>>> {
        let request = &job.request;
        let hash = job.binding.hash;
        let verified = self.assets.root(hash).ok_or(Refusal)?.installed.verified();
        let plan = verified.executable();
        let view = ViewId(request.view);
        let query = plan.views[&view].query;
        let policy = BrowserPolicy {
            instance: self.instance,
            time: now() / 1000,
            ..Default::default()
        };
        let mut labels = LabelDictionary::new();
        let (viewer, display) = policy.session(&job.browser, 0, &labels).map_err(invalid)?;
        let world = client::materialize(&policy, plan, [], &mut labels, &Default::default())
            .map_err(invalid)?;
        let params: Vec<_> = self
            .params
            .iter()
            .map(|p| constant_datum(p, &labels.public()))
            .collect();
        let caller = plan.queries[&query]
            .parameters
            .iter()
            .zip(&params)
            .map(|(param, value)| (param.id, value.clone()))
            .collect();
        let mut bindings = BTreeMap::new();
        let mut leased = LeasedQueries::default();
        let mut existence = labels.public();
        for node in &plan.queries[&query].nodes {
            let Operator::Input { input, arguments } = &node.operator else {
                continue;
            };
            let TypeDef::Row { fields } = &plan.types[node.row_type.0 as usize] else {
                return Err(Refusal);
            };
            let image = &images[input];
            let label = labels.intern((*image.labels).clone()).map_err(invalid)?;
            existence = labels.join_ids(&existence, &label).map_err(invalid)?;
            let mut rows = Vec::new();
            for row in &image.rows {
                let mut record = BTreeMap::new();
                for (field, ty) in fields {
                    let value =
                        row.fields
                            .get(field)
                            .ok_or(Refusal)?
                            .restore(plan, ty, &mut labels)?;
                    if !client::valid_input(plan, ty, &value) {
                        return Err(Refusal);
                    }
                    record.insert(field.0, value);
                }
                let label = labels.intern((*row.label).clone()).map_err(invalid)?;
                rows.push(OutputRow {
                    id: row.id,
                    record: Datum::new(Value::Record(record), label),
                    order: Rc::new(QueryOrder::Ordinal(rows.len() as u64)),
                });
            }
            if arguments.is_empty() {
                bindings.insert(*input, rows);
            } else {
                let expected = bind_arguments(&caller, arguments)?;
                leased.0.insert(
                    *input,
                    (
                        expected,
                        QueryOutput {
                            rows,
                            existence: label,
                            cursors: Default::default(),
                        },
                    ),
                );
            }
        }
        let authority = Default::default();
        let mut evaluator = Evaluator::new(
            &verified,
            &world,
            &viewer,
            &self.identity,
            &bindings,
            &authority,
        );
        evaluator.query_bindings = Some(&leased);
        let mut output = evaluator
            .query(
                query,
                &params,
                &mut labels,
                1_048_576,
                &mut EvalCounters::default(),
            )
            .map_err(invalid)?;
        output.existence = labels
            .join_ids(&output.existence, &existence)
            .map_err(invalid)?;
        let current = window.as_ref().map_or(&request.window, |w| &w.window);
        if current.count > 65536 {
            return Err(Refusal);
        }
        let mut slice = ViewWindow {
            after: None,
            count: Some(current.count),
        };
        if !current.cursor.is_empty() {
            let after = Id::from_bytes(current.cursor.as_slice().try_into().map_err(invalid)?);
            let index = output
                .rows
                .iter()
                .position(|r| r.id == after)
                .ok_or(Refusal)?;
            output.rows.drain(..=index);
            slice.after = Some(after);
        }
        output.rows.truncate(current.count as usize);
        let packed =
            views::pack(&evaluator, &display, view, &output, &mut labels).map_err(invalid)?;
        let image = views::Image::from([((view, 0), packed)]);
        let release = Release {
            plan: &verified,
            session: &job.browser,
            policy: &policy,
        };
        let id = request.sub_id;
        let bytes = if let Some(old) = self.recipient.views(id) {
            let changes = views::diff(old, &image);
            if changes.is_empty() && window.is_none() {
                return Ok(None);
            }
            let frame = Frame {
                sequence: 1,
                plans: vec![],
                settlements: vec![],
                deltas: vec![ConfirmedDelta {
                    subscription: id,
                    policy: Some(policy.clone()),
                    request_id: window.as_ref().map(|w| w.request_id),
                    window: window.as_ref().map(|_| slice),
                    space_position: 0,
                    user_position: None,
                    edits: vec![],
                }],
            };
            let checked = CheckedFrame::check_views(
                &frame,
                &[],
                &self.recipient,
                &[(id, release)].into(),
                [(id, changes)].into(),
            )
            .map_err(invalid)?;
            let bytes = commonfabric_core_abi::encode_frame(&checked).ok_or(Refusal)?;
            self.recipient = checked.into_recipient();
            bytes
        } else {
            let first = First {
                session: job.browser.clone(),
                policy: policy.clone(),
                sequence: 1,
                request_id: request.request_id,
                subscription: BrowserSubscription {
                    id,
                    space: request.space.clone(),
                    instance: request.instance.clone(),
                    plan: hash,
                    view,
                    params: self.params.clone(),
                    window: slice,
                },
                space_position: 0,
                user_position: None,
                rows: vec![],
                plans: if self.projection.is_some() {
                    vec![]
                } else {
                    self.assets
                        .delivery([hash], &request.held_plan_hashes)
                        .map_err(invalid)?
                },
            };
            let checked = release
                .first_views(&first, &[], &[], request.include_changes, image)
                .map_err(invalid)?;
            self.recipient.admit(&checked).map_err(invalid)?;
            commonfabric_core_abi::encode_first(&checked).ok_or(Refusal)?
        };
        let bytes = if let Some(read) = &mut self.projection {
            if let Some(w) = window {
                read.count = w.window.count;
            }
            let mut message = ServerMessage::decode(&bytes).map_err(invalid)?;
            let mut tables = crate::protocol::Dictionaries {
                plans: vec![0; 4],
                ..Default::default()
            };
            match &mut message {
                ServerMessage::First(f) => {
                    read.release(id, &mut f.positions, &mut f.rows, false, &mut tables)
                        .ok_or(Refusal)?;
                    f.dictionaries = tables;
                    f.support_rows.clear();
                    f.changes = None;
                }
                ServerMessage::Frame(f) => {
                    let d = f.deltas.first_mut().ok_or(Refusal)?;
                    read.release(id, &mut d.positions, &mut d.delta, true, &mut tables)
                        .ok_or(Refusal)?;
                    f.dictionaries = tables;
                }
                _ => return Err(Refusal),
            }
            message.encode().map_err(invalid)?
        } else {
            bytes
        };
        Ok(Some(
            with_generation(bytes, self.generation).map_err(invalid)?,
        ))
    }
}
