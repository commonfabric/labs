//! Serves indexed exports on the registered space writer. Each lease watches
//! the space position and rechecks the durable grant before every push.

use super::*;
use crate::{
    http::{HttpState, PlanAssets},
    runtime::browser::Endpoint,
    session::Session,
};
use commonfabric_core_exec::{
    mirror::{Delta, Edit, Lease},
    remote::{RemoteField, RemoteRow},
};
use commonfabric_core_ir::identity::Id;
use commonfabric_core_store::schema::{Index, RelationKey};
use tokio::time::Instant;

pub(super) struct ExportSource {
    binding: Arc<Binding>,
    leases: Mutex<BTreeMap<Key, CancellationToken>>,
}

struct Binding {
    plan: PlanHash,
    view: ViewId,
    index: SearchIndexId,
    parameters: Vec<ParameterId>,
    scope: Scope,
    trust_sessions: bool,
    head: tokio::sync::Mutex<Option<Head>>,
}

struct Head {
    generation: u64,
    position: u64,
    next_check: Instant,
}

/// Pins the writer for the lifetime of a peer lease or consumer.
pub(super) struct Watch {
    state: Arc<HttpState>,
    endpoint: Endpoint,
    session: Arc<Session>,
    _output: tokio::sync::mpsc::Receiver<crate::session::Outbound>,
}

impl Watch {
    pub(super) fn attach(
        state: &Arc<HttpState>,
        endpoint: &Endpoint,
        viewer: PrincipalId,
    ) -> Outcome<Self> {
        let (session, output) = endpoint.queue.connect(viewer).ok_or(Refusal)?;
        Ok(Self {
            state: state.clone(),
            endpoint: endpoint.clone(),
            session,
            _output: output,
        })
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.endpoint.queue.disconnect(&self.session);
        self.state.notify_queue(&self.endpoint.queue);
    }
}

impl ExportSource {
    pub(super) fn new(config: PeerExport) -> HostResult<Self> {
        Ok(Self {
            binding: Arc::new(Binding {
                plan: PlanHash(decode_hex(&config.plan_hash).ok_or("Invalid peer plan")?),
                view: ViewId(config.view),
                index: SearchIndexId(config.index),
                parameters: config.parameters.into_iter().map(ParameterId).collect(),
                trust_sessions: config.trust_sessions,
                head: Default::default(),
                scope: Scope {
                    grantee: config.peer.parse::<MlDsa65Did>()?.digest(),
                    resource: decode_hex(&config.resource).ok_or("Invalid resource")?,
                    grant: decode_hex(&config.grant).ok_or("Invalid grant")?,
                },
            }),
            leases: Mutex::default(),
        })
    }

    pub(super) fn dispatch(
        &self,
        pool: &Arc<PeerPool>,
        peer: &Peer,
        req: Request,
    ) -> Outcome<Reply> {
        let binding = &self.binding;
        if peer.remote().digest() != binding.scope.grantee {
            return Err(Refusal);
        }
        let subscribe = matches!(req, Request::Subscribe(_));
        let q = match req {
            Request::Stage(q) | Request::Subscribe(q) => q,
            Request::Release { lease, .. } => {
                if let Some(stop) = self.leases.lock().map_err(invalid)?.remove(&lease) {
                    stop.cancel();
                }
                return Ok(Reply::Ack);
            }
            _ => return Err(Refusal),
        };
        if (q.attested && !binding.trust_sessions)
            || q.resource != binding.scope.resource
            || q.stage.viewer_clearance != binding.scope.grant
            || q.stage.export_view != binding.view
            || q.stage.parameters.len() != binding.parameters.len()
            || q.stage.window > 65536
            || q.until_ms <= now()
        {
            return Err(Refusal);
        }
        let state = pool.state()?;
        let mut id = [0; 32];
        getrandom::fill(&mut id).map_err(invalid)?;
        let (endpoint, lease, image, instance) = pool.runtime.block_on(async {
            let endpoint = state
                .peer_endpoint(q.stage.source_space)
                .await
                .map_err(disconnected)?;
            let (lease, image, instance) = binding.read(&state, &endpoint, &q, id).await?;
            Ok((endpoint, lease, image, instance))
        })?;
        if !subscribe {
            return Ok(Reply::Rows(image));
        }
        let watch = Watch::attach(&state, &endpoint, PrincipalId(q.viewer().digest()))?;
        let token = pool.stop.child_token();
        {
            let mut leases = self.leases.lock().map_err(invalid)?;
            if leases.len() >= 64 {
                return Err(Unavailable(Missing::Lease));
            }
            leases.insert(id, token.clone());
        }
        let peer = peer.clone();
        let owner = pool.clone();
        let baseline = image.clone();
        let expiry = lease.expires_at_ms;
        pool.tasks.spawn_on(
            async move {
                let source = &owner.live[&q.stage.source_space];
                tokio::select! {
                    _ = state.stopping.cancelled() => {},
                    _ = token.cancelled() => {},
                    _ = tokio::time::sleep(Duration::from_millis(expiry.saturating_sub(now()))) => {},
                    _ = source.binding.watch(&watch, &q, &peer, (instance, id), baseline) => {},
                }
                if let Ok(mut leases) = source.leases.lock() {
                    leases.remove(&id);
                }
            },
            &pool.runtime,
        );
        Ok(Reply::Lease(lease, image))
    }
}

impl Binding {
    async fn read(
        self: &Arc<Self>,
        state: &HttpState,
        endpoint: &Endpoint,
        q: &Query,
        id: Key,
    ) -> Outcome<(Lease, RemoteStageResponse, Key)> {
        let binding = self.clone();
        let plans = endpoint.plans.clone();
        let query = q.clone();
        state
            .peer_read(&endpoint.queue, move |store| {
                binding.snapshot(store, &plans, &query, id)
            })
            .await
            .map_err(disconnected)?
    }

    /// The live adapter accepts public, strict scan exports. Reject evidence
    /// that cannot be represented by a public lease, including hidden sort keys.
    fn snapshot(
        &self,
        store: &Store,
        assets: &PlanAssets,
        q: &Query,
        id: Key,
    ) -> Outcome<(Lease, RemoteStageResponse, Key)> {
        let issued = now();
        let viewer = PrincipalId(q.viewer().digest());
        if !role(viewer, &SpaceRoles::new(store.members())).is_some_and(Role::can_read)
            || issued >= q.until_ms
        {
            return Err(Refusal);
        }
        let labels = LabelStore::open(store).map_err(invalid)?;
        let grant = labels.grant(&self.scope.grant).ok_or(Refusal)?;
        if grant.grantee != Atom::User(q.viewer().to_string())
            || grant.kind != "read"
            || grant.resource != self.scope.resource
            || grant.deadline.is_some_and(|end| end <= issued / 1000)
        {
            return Err(Refusal);
        }
        let verified = assets.root(self.plan).ok_or(Refusal)?.installed.verified();
        let plan = verified.executable();
        store.check_layout(plan).map_err(invalid)?;
        let root = crate::exec_core::install::configured(store, plan.header.lineage)
            .map_err(invalid)?
            .filter(|r| r.plan == self.plan && r.owner.is_none())
            .ok_or(Refusal)?;
        let shape = Source::shape(self.view, self.index, &self.parameters, plan, q)?;
        Stage::bind(
            Export {
                space: q.stage.source_space,
                resource: self.scope.resource,
                plan: &verified,
                view: self.view,
                index: self.index,
                parameters: self.parameters.clone(),
            },
            &shape,
        )?;
        let view = &plan.views[&self.view];
        let query = &plan.queries[&view.query];
        let [
            QueryNode {
                operator: Operator::Scan { relation },
                ..
            },
        ] = query.nodes.as_slice()
        else {
            return Err(Refusal);
        };
        let output = &plan.interface.outputs[&self.view];
        let def = &plan.relations[relation];
        if query.row_set_mode != RowSetMode::Strict
            || view.kept.is_some()
            || view.label != LabelExpr::Dynamic
            || output.label != LabelExpr::Dynamic
            || def.policies != Default::default()
            || def
                .fields
                .values()
                .any(|f| f.floor.is_some() || f.ty.requires_integrity.is_some())
            || !shape.fields.keys().eq(q.stage.projected_fields.iter())
            || !shape.parameters.keys().eq(q.stage.parameters.keys())
        {
            return Err(Refusal);
        }
        // The export binds parameters in index order. The wire map is ordered
        // by parameter ID, which can differ from the order of the keys.
        let IndexDef::Ordered { keys } = &def.indexes[&self.index] else {
            return Err(Refusal);
        };
        let public = Arc::new(FactoredLabel::try_from(Label::default()).map_err(invalid)?);
        let mut dictionary = commonfabric_core_kernel::LabelDictionary::new();
        let mut prefix = Vec::with_capacity(self.parameters.len());
        for (parameter, key) in self.parameters.iter().zip(keys) {
            let OrderColumn::Field { field } = key.column else {
                return Err(Refusal);
            };
            let ty = &def.fields[&field].ty;
            let argument = q.stage.parameters.get(parameter).ok_or(Refusal)?;
            if argument.labels.iter().any(|label| *label != public)
                || !argument.references.is_empty()
            {
                return Err(Refusal);
            }
            let value = argument.restore(plan, ty, &mut dictionary)?;
            if !client::valid_input(plan, ty, &value) {
                return Err(Refusal);
            }
            prefix.push(Some(
                client::encode_field(plan, ty.ty, &value).map_err(invalid)?,
            ));
        }
        let key = RelationKey {
            lineage: plan.header.lineage,
            relation: *relation,
        };
        let index = Index::Declared(self.index.0);
        let time = (issued / 1000) as i64;
        let mut reader = store.reader().map_err(disconnected)?;
        let (head, classes, rows, expiry) = reader
            .read(|s| {
                let head = s.image_positions()?;
                let classes = s.live_classes(key, index, time)?;
                let expiry = s.next_expiry(key, time)?;
                let rows = s.ordered_page(
                    key,
                    commonfabric_core_store::binding::Window {
                        index,
                        class: 0,
                        prefix: &prefix,
                        reverse: false,
                        limit: 65537,
                    },
                    None,
                )?;
                Ok((head, classes, rows, expiry))
            })
            .map_err(disconnected)?;
        if head.generation != q.stage.generation {
            return Err(Unavailable(Missing::Generation));
        }
        if classes.iter().any(|c| *c != 0) || rows.len() > 65536 {
            return Err(Refusal);
        }
        let mut projected = Vec::new();
        for (_, _, row) in rows {
            if row.expiry.is_some_and(|end| end <= time) {
                continue;
            }
            if row.labels != Default::default()
                || !row.reference_labels.is_empty()
                || row.field_labels.values().any(|c| *c != 0)
                || row.partition != 0
            {
                return Err(Refusal);
            }
            if projected.len() >= q.stage.window as usize {
                continue;
            }
            let mut fields = BTreeMap::new();
            for &field in &q.stage.projected_fields {
                let ty = &def.fields[&field].ty;
                let value = row.fields.get(&field.0).cloned();
                let packed = RemoteField {
                    value,
                    labels: vec![public.clone()],
                    references: Default::default(),
                    wrapped: false,
                };
                let datum = packed.restore(plan, ty, &mut dictionary)?;
                if !client::valid_input(plan, ty, &datum) {
                    return Err(Refusal);
                }
                fields.insert(field, packed);
            }
            projected.push(RemoteRow {
                id: Id::from_bytes(row.id),
                owner: row.owner,
                issuer: row.issuer,
                header: std::array::from_fn(|_| public.clone()),
                label: public.clone(),
                references: Default::default(),
                fields,
            });
        }
        let mut expires = issued.saturating_add(LEASE_MS).min(q.until_ms);
        for end in grant.deadline.into_iter().chain(expiry.map(|t| t as u64)) {
            expires = expires.min(end.saturating_mul(1000));
        }
        if expires <= now() + SKEW_MS {
            return Err(Unavailable(Missing::Lease));
        }
        let image = RemoteStageResponse {
            source_space: q.stage.source_space,
            generation: head.generation,
            source_position: head.space_position,
            resource: self.scope.resource,
            viewer_clearance: grant.id,
            projection: content_hash(&q.stage.encode()?),
            labels: public.clone(),
            rows: projected,
        };
        let lease = Lease {
            id,
            source_space: image.source_space,
            generation: image.generation,
            position: image.source_position,
            projection: image.projection,
            resource: image.resource,
            grant: grant.id,
            grantee: self.scope.grantee,
            ceiling: public,
            issued_at_ms: issued,
            expires_at_ms: expires,
            skew_allowance_ms: SKEW_MS,
        };
        // Keep store counters on the source, outside the peer protocol.
        if std::env::var_os("CF_ROW_PEER_WORK").is_some() {
            eprintln!(
                "Peer stage rows_decoded={}",
                reader.take_work().rows_decoded
            );
        }
        Ok((lease, image, *root.id.as_bytes()))
    }

    /// Waits for a commit beyond the last acknowledged image. The queue exposes
    /// a position read but no commit signal. Bound idle work to one metadata
    /// read every 25 ms per active space, shared across all of its leases.
    async fn wait_for_advance(&self, watch: &Watch, image: &RemoteStageResponse) -> Outcome<()> {
        loop {
            let mut head = self.head.lock().await;
            if head
                .as_ref()
                .is_none_or(|h| h.generation != image.generation || Instant::now() >= h.next_check)
            {
                let current = watch
                    .state
                    .peer_read(&watch.endpoint.queue, |store| {
                        store.reader()?.read(|s| {
                            let head = s.image_positions()?;
                            Ok(Head {
                                generation: head.generation,
                                position: head.space_position,
                                next_check: Instant::now() + Duration::from_millis(25),
                            })
                        })
                    })
                    .await
                    .map_err(disconnected)?
                    .map_err(disconnected)?;
                *head = Some(current);
            }
            let current = head.as_ref().ok_or(Refusal)?;
            if current.generation != image.generation {
                return Err(Unavailable(Missing::Generation));
            }
            if current.position > image.source_position {
                return Ok(());
            }
            let next = current.next_check;
            drop(head);
            tokio::time::sleep_until(next).await;
        }
    }

    async fn watch(
        self: &Arc<Self>,
        watch: &Watch,
        q: &Query,
        peer: &Peer,
        (instance, id): (Key, Key),
        mut image: RemoteStageResponse,
    ) -> Outcome<()> {
        let mut first_push = true;
        loop {
            tokio::select! {
                _ = watch.session.closed.cancelled() => break,
                _ = watch.session.finished.cancelled() => break,
                result = self.wait_for_advance(watch, &image) => result?,
            }
            let (lease, next, root) = self.read(&watch.state, &watch.endpoint, q, id).await?;
            if root != instance || next.source_position <= image.source_position {
                return Err(Refusal);
            }
            let retained: BTreeSet<_> = next.rows.iter().map(|r| r.id).collect();
            let mut edits: Vec<_> = image
                .rows
                .iter()
                .filter(|r| !retained.contains(&r.id))
                .map(|r| Edit::Remove(r.id))
                .collect();
            // Preserve a common prefix, then put the suffix in final order.
            let prefix = image
                .rows
                .iter()
                .zip(&next.rows)
                .take_while(|(a, b)| a == b)
                .count();
            edits.extend(
                next.rows
                    .iter()
                    .enumerate()
                    .skip(prefix)
                    .map(|(at, row)| Edit::Put {
                        at,
                        row: Box::new(row.clone()),
                    }),
            );
            let delta = Delta {
                lease,
                from: image.source_position,
                labels: next.labels.clone(),
                edits,
            };
            let link = peer.clone();
            // A commit can arrive while the consumer is still verifying the
            // other leases of the same wave. Retry only a refused first push.
            tokio::task::spawn_blocking(move || {
                let mut backoff = 10;
                loop {
                    match link.push(&delta)?.acknowledged() {
                        Err(Refusal) if first_push && backoff <= 640 => {
                            std::thread::sleep(Duration::from_millis(backoff));
                            backoff *= 2;
                        }
                        result => return result,
                    }
                }
            })
            .await
            .map_err(invalid)??;
            if std::env::var_os("CF_ROW_PEER_WORK").is_some() {
                eprintln!("Peer push rows={}", next.rows.len());
            }
            first_push = false;
            image = next;
        }
        Ok(())
    }
}
