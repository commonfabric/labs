//! Installs verified instances and sequences their authenticated events.

use crate::{
    HostResult,
    auth::did,
    http::PlanAssets,
    protocol::{FirstMessage, Outcome, Refusal, ServerMessage, SubscribeMessage, WindowMessage},
    queue::{
        AdmittedRequest, BatchDelivery, CoreRead, EventInput, EventPreparer, FrameDelivery,
        SpaceCore, SpaceResources, ViewReply,
    },
    session::{ActingSession, SessionId},
};
use commonfabric_core_exec::{
    Datum, Reference, Value,
    client::{
        self, BrowserPolicy, BrowserSession, BrowserSubscription, ConfirmedRow,
        release::{CheckedFrame, Recipient, Release},
    },
    eval::Evaluator,
    runtime::{Change, apply_rows},
    subs::ViewWindow,
};
use commonfabric_core_ir::{
    identity::{Cause, Id, Partition, SpaceIdentity, mint},
    plan::*,
};
use commonfabric_core_kernel::{
    Atom, FactoredLabel, IntegrityAtom, IntegrityPattern, Label, LabelDictionary,
};
use commonfabric_core_store::{
    binding::{self, Row, Store},
    events::PrincipalId,
    labels::LabelStore,
    log::{EventOutcome, LoggedArgument, RefusalReason},
    schema::{Index, RelationKey, Value as Stored},
    sequencer::{BatchOptions, BatchReport, EventOverlay, OverlayView, QueuedEvent, Sequencer},
};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    num::NonZeroU64,
    sync::Arc,
};

/// Numeric column bindings supplied by the instance installer.
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Bootstrap {
    pub inputs: Vec<[u32; 3]>,
    pub identities: Vec<IdentitySeed>,
    pub names: BTreeMap<String, String>,
}

/// A per-user selection pointing at an authenticated principal record.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdentitySeed {
    pub selection: [u32; 2],
    pub relation: u32,
    pub principal: u32,
    pub display: Option<u32>,
}

struct Demand {
    subscription: BrowserSubscription,
    rows: BTreeMap<[u8; 32], ConfirmedRow>,
}

struct Peer {
    session: BrowserSession,
    actor: ActingSession,
    recipient: Recipient,
    demand: BTreeMap<u32, Demand>,
}

/// One installed instance per executable, with independent session release history.
pub struct BrowserBindings {
    assets: Arc<PlanAssets>,
    principals: Vec<PrincipalId>,
    seed: Bootstrap,
    indexes: BTreeMap<RelationKey, Vec<Index>>,
    peers: BTreeMap<SessionId, Peer>,
    identity: Option<SpaceIdentity>,
    connections: SpaceIdentity,
}

fn subject(principal: PrincipalId) -> String {
    did(&ed25519_dalek::VerifyingKey::from_bytes(&principal.0).expect("authenticated signer"))
}

fn partition(principal: PrincipalId) -> u32 {
    u32::from_le_bytes(principal.0[..4].try_into().unwrap()).max(1)
}

fn class(labels: &LabelStore, label: Label) -> HostResult<u32> {
    labels
        .find_class(&FactoredLabel::new(label, vec![])?)
        .ok_or_else(|| "Uninstalled class".into())
}

fn confidentiality(def: &PolicyDef, name: &str) -> HostResult<Label> {
    let mut clauses = Vec::new();
    for clause in &def.confidentiality.clauses {
        let mut alternatives = Vec::new();
        for atom in &clause.alternatives {
            let mut a = atom.clone();
            for param in &mut a.parameters {
                if matches!(
                    param,
                    AtomParameter::Context {
                        value: ContextValue::Principal
                    }
                ) {
                    *param = AtomParameter::Principal {
                        value: Text::from(name),
                    };
                }
            }
            alternatives.push(
                commonfabric_core_exec::cfc::lower_atom(a)
                    .map_err(|_| "Invalid atom")?
                    .ok_or("Unbound policy atom")?,
            );
        }
        clauses.push(alternatives);
    }
    Ok(Label {
        confidentiality: clauses,
        integrity: vec![],
    })
}

fn private(name: &str) -> Label {
    Label {
        confidentiality: vec![vec![Atom::User(name.into())]],
        ..Default::default()
    }
}

fn claim(atom: IntegrityAtom) -> Label {
    Label {
        integrity: vec![atom],
        ..Default::default()
    }
}

fn key(plan: &ExecutablePlan, relation: RelationId) -> RelationKey {
    RelationKey {
        lineage: plan.header.lineage,
        relation,
    }
}

fn empty(id: [u8; 32], owner: [u8; 32], partition: u32, indexes: &[Index]) -> Row {
    Row {
        id,
        owner,
        partition,
        issuer: None,
        labels: Default::default(),
        expiry: None,
        version: 0,
        occurrence: None,
        fields: BTreeMap::new(),
        field_labels: BTreeMap::new(),
        reference_labels: BTreeMap::new(),
        visibility: indexes.iter().map(|&i| (i, 0)).collect(),
    }
}

fn stored(d: &Datum) -> HostResult<Stored> {
    Ok(match &*d.value {
        Value::Bool(v) => Stored::Bool(*v),
        Value::Int(v) | Value::Time(v) | Value::Date(v) => Stored::Int(*v),
        Value::Number(v) => Stored::Number(v.bits()),
        Value::Decimal { coefficient, scale } => Stored::Decimal {
            coefficient: *coefficient,
            scale: *scale,
        },
        Value::Principal(v) => Stored::Opaque(v.index_key().to_vec()),
        Value::Text(v) => Stored::text(v),
        Value::Enum(v) => Stored::Enum(*v),
        Value::Reference(Reference::Row(k)) => Stored::Ref(*k.id.as_bytes()),
        Value::Reference(Reference::Handle(k)) => Stored::Ref(*k.as_bytes()),
        Value::Record(fields) => Stored::Record(
            fields
                .iter()
                .filter(|(_, v)| !matches!(*v.value, Value::Undefined))
                .map(|(&i, v)| Ok((i, stored(v)?)))
                .collect::<HostResult<_>>()?,
        ),
        Value::Array(items) => Stored::Array(
            items
                .iter()
                .map(|v| {
                    (!matches!(*v.value, Value::Undefined))
                        .then(|| stored(v))
                        .transpose()
                })
                .collect::<HostResult<_>>()?,
        ),
        Value::Some(v) => stored(v)?,
        Value::Bytes(v) => Stored::Bytes(v.0.clone()),
        Value::Opaque(v) => Stored::Opaque(v.0.clone()),
        Value::Union { tag, payload } => Stored::Union(
            *tag,
            (!matches!(*payload.value, Value::Undefined))
                .then(|| stored(payload).map(Box::new))
                .transpose()?,
        ),
        _ => return Err("Value has no durable encoding".into()),
    })
}

impl BrowserBindings {
    fn new(assets: Arc<PlanAssets>, principals: Vec<PrincipalId>, seed: Bootstrap) -> Self {
        Self {
            assets,
            principals,
            seed,
            indexes: BTreeMap::new(),
            peers: BTreeMap::new(),
            identity: None,
            connections: SpaceIdentity::new(
                &crate::auth::random_key().expect("space entropy").to_bytes(),
            ),
        }
    }

    fn initialize(&mut self, store: &mut Store) -> HostResult<()> {
        self.identity = Some(store.space_identity()?);
        let mut initial = Vec::new();
        for asset in self.assets.entries.values() {
            for &principal in &self.principals {
                for def in asset.installed.verified().executable().policies.values() {
                    initial.push(confidentiality(def, &subject(principal))?);
                }
            }
        }
        let mut labels = LabelStore::open(store)?;
        labels.write(store, |tx| {
            tx.intern_class(Label::default())?;
            for label in initial {
                tx.intern_class(label)?;
            }
            for &principal in &self.principals {
                let name = subject(principal);
                tx.intern_class(private(&name))?;
                tx.intern_class(claim(IntegrityAtom::AuthoredBy {
                    sender: name.clone(),
                    message_id: None,
                }))?;
                tx.intern_class(claim(IntegrityAtom::RepresentsPrincipal { subject: name }))?;
            }
            Ok(())
        })?;
        let mut lineages = BTreeSet::new();
        for (hash, asset) in &self.assets.entries {
            let verified = asset.installed.verified();
            let plan = verified.executable();
            if !lineages.insert(plan.header.lineage) {
                return Err("Conflicting instance lineages".into());
            }
            for &relation in plan.relations.keys() {
                let k = key(plan, relation);
                self.indexes.insert(k, store.indexes(k)?);
            }
            let identity = self.identity.as_ref().ok_or("Missing mint")?;
            let state_id = |relation: RelationId, owner: Option<PrincipalId>| {
                let mut site = plan.header.lineage.0;
                site[..4].copy_from_slice(&relation.0.to_le_bytes());
                let name = owner.map(|p| subject(p).encode_utf16().collect::<Vec<_>>());
                *mint(
                    identity,
                    &Cause::State {
                        owner: Id::from_bytes(hash.0),
                        site: SiteId(site),
                        partition: name.as_deref().map_or(Partition::Space, Partition::User),
                    },
                )
                .as_bytes()
            };
            let mut seeds = BTreeMap::new();
            for [input, r, _] in &self.seed.inputs {
                if !plan.inputs.contains_key(&InputId(*input)) {
                    continue;
                }
                let relation = RelationId(*r);
                let def = plan
                    .relations
                    .get(&relation)
                    .ok_or("Missing state relation")?;
                let owners = match def.scope {
                    Scope::PerSpace => vec![None],
                    Scope::PerUser => self.principals.iter().copied().map(Some).collect(),
                    Scope::PerSession => continue,
                };
                for actor in owners {
                    let id = state_id(relation, actor);
                    let k = key(plan, relation);
                    if seeds.contains_key(&(k, id)) {
                        continue;
                    }
                    let mut row = empty(
                        id,
                        actor.map_or(hash.0, |p| p.0),
                        actor.map_or(0, partition),
                        &self.indexes[&k],
                    );
                    for (&col, f) in &def.fields {
                        if let Some(c) = f.default {
                            let Constant::Value { value, .. } = &plan.constants[c.0 as usize]
                            else {
                                return Err("Invalid state default".into());
                            };
                            row.fields.insert(
                                col.0,
                                stored(&commonfabric_core_exec::eval::constant_datum(
                                    value,
                                    &labels.dictionary().public(),
                                ))?,
                            );
                        }
                    }
                    if let Some(actor) = actor {
                        for spec in self.seed.identities.iter().filter(|s| s.selection[0] == *r) {
                            let name = subject(actor);
                            let target = RelationId(spec.relation);
                            let target_id = state_id(target, Some(actor));
                            let tk = key(plan, target);
                            let mut record = empty(
                                target_id,
                                actor.0,
                                0,
                                self.indexes.get(&tk).ok_or("Missing identity relation")?,
                            );
                            record.fields.insert(
                                spec.principal,
                                Stored::Opaque(Text::from(name.as_str()).index_key().to_vec()),
                            );
                            if let Some(field) = spec.display {
                                let display = self.seed.names.get(&name).unwrap_or(&name);
                                record
                                    .fields
                                    .insert(field, Stored::text(&Text::from(display.as_str())));
                            }
                            seeds.insert((tk, target_id), record);
                            row.fields.insert(spec.selection[1], Stored::Ref(target_id));
                            row.field_labels.insert(
                                spec.selection[1],
                                class(
                                    &labels,
                                    claim(IntegrityAtom::RepresentsPrincipal { subject: name }),
                                )?,
                            );
                        }
                    }
                    seeds.insert((k, id), row);
                }
            }
            store.reader()?.read(|s| {
                for &(relation, id) in &seeds.keys().copied().collect::<Vec<_>>() {
                    if s.get(relation, &id)?.is_some() {
                        seeds.remove(&(relation, id));
                    }
                }
                Ok(())
            })?;
            if !seeds.is_empty() {
                labels.write(store, |tx| {
                    for ((relation, _), row) in seeds {
                        tx.upsert_row(relation, &row)?;
                    }
                    Ok(())
                })?;
            }
        }
        Ok(())
    }

    fn policy(
        &self,
        plan: &ExecutablePlan,
        labels: &LabelStore,
        actor: ActingSession,
        time: i64,
    ) -> HostResult<BrowserPolicy> {
        let name = subject(actor.principal);
        let mut policy = BrowserPolicy {
            time: time.max(0) as u64 / 1000,
            position: labels.position(),
            partition: partition(actor.principal),
            ..Default::default()
        };
        for &[i, r, f] in &self.seed.inputs {
            if plan.inputs.contains_key(&InputId(i)) {
                policy.inputs.insert(
                    InputId(i),
                    FieldUse {
                        relation: RelationId(r),
                        field: FieldId(f),
                    },
                );
            }
        }
        for (&id, def) in &plan.policies {
            let binding = class(labels, confidentiality(def, &name)?)?;
            policy.bindings.insert(id, binding);
            if let IntegrityExpr::Atom { atom } = &def.integrity {
                let who = match atom.parameters.as_slice() {
                    [
                        AtomParameter::Context {
                            value: ContextValue::Principal,
                        },
                    ] => name.clone(),
                    [AtomParameter::Principal { value }] => String::from_utf16(&value.to_utf16())?,
                    _ => return Err("Unbound integrity subject".into()),
                };
                let floor = match atom.kind {
                    atom_kind::REPRESENTS_PRINCIPAL => {
                        IntegrityPattern::RepresentsPrincipal { subject: who }
                    }
                    atom_kind::AUTHORED_BY => IntegrityPattern::AuthoredBy {
                        sender: Some(who),
                        message_id: None,
                    },
                    _ => return Err("Unbound integrity atom".into()),
                };
                policy.floors.insert(id, vec![floor]);
            }
        }
        Ok(policy)
    }
}

fn checked<T>(result: Result<T, commonfabric_core_exec::Refusal>) -> HostResult<T> {
    result.map_err(|e| format!("Execution refused: {e:?}").into())
}

fn visible(plan: &ExecutablePlan, r: RelationId, row: &Row, p: PrincipalId) -> bool {
    match plan.relations[&r].scope {
        Scope::PerSpace => row.partition == 0,
        Scope::PerUser => row.partition == partition(p) && row.owner == p.0,
        Scope::PerSession => false,
    }
}

fn confirmed(plan: &ExecutablePlan, relation: RelationId, mut row: Row) -> ConfirmedRow {
    for (id, value) in &mut row.fields {
        let ty = plan.relations[&relation].fields[&FieldId(*id)].ty.ty;
        if matches!(plan.types[ty.0 as usize], TypeDef::Principal)
            && let Stored::Opaque(bytes) = value
        {
            *value = Stored::Text(std::mem::take(bytes));
        }
    }
    ConfirmedRow {
        relation,
        row: row.into(),
    }
}

fn table(
    labels: &LabelStore,
    policy: &BrowserPolicy,
    rows: &[ConfirmedRow],
) -> HostResult<BTreeMap<u32, Label>> {
    let mut classes: BTreeSet<_> = policy.bindings.values().copied().collect();
    for r in rows {
        classes.insert(r.row.labels.existence);
        classes.extend(r.row.field_labels.values());
        for f in r.row.fields.keys() {
            classes.insert(*r.row.field_labels.get(f).unwrap_or(&r.row.labels.derived));
        }
    }
    classes.remove(&0);
    classes
        .into_iter()
        .map(|id| {
            let shape = labels.class_shape(id).ok_or("Missing durable class")?;
            if !shape.exchange_units().is_empty() {
                return Err("Non-portable label".into());
            }
            Ok((
                id,
                Label {
                    confidentiality: shape.confidentiality().to_vec(),
                    integrity: shape.integrity().to_vec(),
                },
            ))
        })
        .collect()
}

fn image(store: &Store, plan: &ExecutablePlan, p: PrincipalId) -> HostResult<Vec<ConfirmedRow>> {
    Ok(store.reader()?.read(|snapshot| {
        let mut rows = Vec::new();
        for &r in plan.relations.keys() {
            for row in snapshot.scan_relation(key(plan, r))? {
                if visible(plan, r, &row, p) {
                    rows.push(confirmed(plan, r, row));
                }
            }
        }
        Ok(rows)
    })?)
}

fn browser(identity: &SpaceIdentity, actor: ActingSession) -> BrowserSession {
    let id = mint(
        identity,
        &Cause::Created {
            ingress: actor.id.0,
            site: SiteId(actor.principal.0),
            ordinal: 0,
        },
    );
    BrowserSession {
        id: id.as_bytes().to_vec(),
        principal: subject(actor.principal),
    }
}

fn window(request: &crate::protocol::ViewWindow) -> HostResult<ViewWindow> {
    Ok(ViewWindow {
        after: if request.cursor.is_empty() {
            None
        } else {
            Some(Id::from_bytes(request.cursor.as_slice().try_into()?))
        },
        count: Some(request.count),
    })
}

impl BrowserBindings {
    fn evaluate(
        &self,
        verified: commonfabric_core_exec::VerifiedPlan,
        request: &AdmittedRequest,
        overlay: &mut OverlayView,
        labels: &LabelStore,
    ) -> HostResult<EventOverlay> {
        let actor = request.session;

        let plan = verified.executable();
        let handler = plan
            .interface
            .verbs
            .get(&VerbId(request.target.verb))
            .ok_or("Unknown verb")?
            .handler;
        let policy = self.policy(plan, labels, actor, request.admitted_at_ms())?;
        let mut dictionary = LabelDictionary::new();
        dictionary.advance_positions(policy.position)?;
        let (session, _) =
            checked(policy.session(&browser(&self.connections, actor), 0, &dictionary))?;
        let mut before = BTreeMap::new();
        let mut rows = Vec::new();
        for &r in plan.relations.keys() {
            for row in overlay.read_derived(key(plan, r))? {
                if visible(plan, r, &row, actor.principal) {
                    before.insert((r, row.id), row.clone());
                    rows.push(confirmed(plan, r, row));
                }
            }
        }
        let mut classes = BTreeMap::new();
        for (id, label) in table(labels, &policy, &rows)? {
            classes.insert(id, dictionary.intern(label)?);
        }
        let mut world = checked(client::materialize(
            &policy,
            plan,
            rows,
            &mut dictionary,
            &classes,
        ))?;
        let bindings = BTreeMap::new();
        let authority = BTreeMap::new();
        let evaluator = Evaluator::new(
            &verified,
            &world,
            &session,
            self.identity.as_ref().ok_or("Missing mint")?,
            &bindings,
            &authority,
        );
        let event = commonfabric_core_abi::event_arguments(
            &request.message.arguments,
            &dictionary.public(),
        )
        .ok_or("Malformed arguments")?;
        let mut args = vec![event];
        for &input in plan.handlers[&handler].state.values() {
            args.push(checked(evaluator.input(input, &mut dictionary))?)
        }
        let run = checked(evaluator.run_handler(
            handler,
            args,
            request.ingress(),
            &mut dictionary,
            request.fuel(),
        ))?;
        let mut allocations = Vec::new();
        let mut edited = BTreeSet::new();

        for entry in &run.changes {
            match &entry.change {
                Change::Create(row, _) => {
                    let (site, ordinal) = run.observations.allocations[&row.id];
                    allocations.extend_from_slice(&site.0);
                    allocations.extend_from_slice(&ordinal.to_le_bytes());
                    allocations.extend_from_slice(row.id.as_bytes());
                    edited.insert(row.clone());
                }
                Change::Remove(row) | Change::Set(row, ..) => {
                    edited.insert(row.clone());
                }
                Change::MoveAfter(..) => {}
                _ => return Err("Unsupported effect destination".into()),
            }
        }
        let mut payload = u32::try_from(allocations.len() / 72)?
            .to_le_bytes()
            .to_vec();
        payload.extend(allocations);
        let mut result = EventOverlay::new(EventOutcome::Accepted(payload));
        apply_rows(&mut world, &run.changes, &policy.partition.to_le_bytes());
        for (k, (position, _)) in &world.row_order {
            if before
                .get(&(k.relation, *k.id.as_bytes()))
                .is_some_and(|row| {
                    row.occurrence.as_deref() != Some(position.to_be_bytes().as_slice())
                })
            {
                edited.insert(k.clone());
            }
        }
        for row_key in edited {
            let r = row_key.relation;
            let k = key(plan, r);
            let scope = &plan.relations[&r].scope;
            if *scope == Scope::PerSession {
                continue;
            }
            let id = *row_key.id.as_bytes();
            let Some(data) = world.rows.get(&row_key) else {
                if before.contains_key(&(r, id)) {
                    result.deletes.push((k, id));
                }
                continue;
            };
            let mut row = before.remove(&(r, id)).unwrap_or_else(|| {
                empty(
                    id,
                    actor.principal.0,
                    if *scope == Scope::PerSpace {
                        0
                    } else {
                        policy.partition
                    },
                    &self.indexes[&k],
                )
            });
            if row.issuer.is_none() && matches!(plan.relations[&r].kind, RowKind::Statement { .. })
            {
                row.issuer = Some(actor.principal.0);
            }
            let resolve = |l: &commonfabric_core_kernel::TimedLabel| -> HostResult<u32> {
                labels
                    .find_class(dictionary.resolve(l)?)
                    .ok_or_else(|| "Uninstalled write class".into())
            };
            row.labels.existence = resolve(&data.existence)?;
            row.occurrence = world
                .row_order
                .get(&row_key)
                .map(|(n, _)| n.to_be_bytes().to_vec());
            row.fields.clear();
            for (field, value) in &data.fields {
                row.field_labels.insert(field.0, resolve(&value.label)?);
                if !matches!(*value.value, Value::Undefined) {
                    row.fields.insert(field.0, stored(value)?);
                }
            }
            for (index, class) in &mut row.visibility {
                *class = match index {
                    Index::Inverse(f) => *row.field_labels.get(f).unwrap_or(&row.labels.existence),
                    _ => row.labels.existence,
                };
            }
            result.upserts.push((k, row));
        }
        Ok(result)
    }

    fn first(
        &mut self,
        read: CoreRead,
        actor: ActingSession,
        request: SubscribeMessage,
    ) -> HostResult<FirstMessage> {
        let hash = PlanHash(request.instance.as_slice().try_into()?);
        let verified = self
            .assets
            .entries
            .get(&hash)
            .ok_or("Unknown instance")?
            .installed
            .verified();
        let plan = verified.executable();
        let policy = self.policy(
            plan,
            read.labels,
            actor,
            read.sequencer.coarse_time_ms().max(
                i64::try_from(
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)?
                        .as_secs(),
                )? * 1000,
            ),
        )?;

        let subscription = BrowserSubscription {
            id: request.sub_id,
            space: request.space,
            instance: request.instance,
            plan: hash,
            view: ViewId(request.view),
            params: commonfabric_core_abi::view_parameters(&request.parameters)
                .ok_or("Invalid parameters")?,
            window: window(&request.window)?,
        };
        let rows = image(read.store(), plan, actor.principal)?;
        let classes = table(read.labels, &policy, &rows)?
            .into_iter()
            .collect::<Vec<_>>();
        let session = browser(&self.connections, actor);
        let peer = self.peers.entry(actor.id).or_insert_with(|| Peer {
            actor,
            recipient: Recipient::new(session.clone()),
            session,
            demand: BTreeMap::new(),
        });
        let plans = self
            .assets
            .entries
            .iter()
            .filter(|(id, _)| !request.held_plan_hashes.contains(&id.0))
            .map(|(&hash, a)| {
                Ok(client::PlanBytes {
                    hash,
                    bytes: encode_executable(a.installed.verified().executable())?,
                })
            })
            .collect::<HostResult<_>>()?;
        let pos = read.sequencer.durable();
        let first = client::First {
            policy: policy.clone(),
            request_id: request.request_id,
            sequence: 1,
            session: peer.session.clone(),
            subscription: subscription.clone(),
            space_position: pos.space_position,
            user_position: Some(*pos.partition_positions.get(&policy.partition).unwrap_or(&0)),
            rows,
            plans,
        };
        let release = Release {
            plan: &verified,
            session: &peer.session,
            policy: &policy,
        };
        let checked_first = checked(release.first(&first, &[], &classes, request.include_changes))?;
        let bytes =
            commonfabric_core_abi::encode_first(&checked_first).ok_or("Invalid first encoding")?;
        let ServerMessage::First(reply) = ServerMessage::decode(&bytes)? else {
            return Err("Expected first".into());
        };
        checked(peer.recipient.admit(&checked_first))?;
        peer.demand.insert(
            request.sub_id,
            Demand {
                subscription,
                rows: first.rows.into_iter().map(|r| (r.row.id, r)).collect(),
            },
        );
        Ok(reply)
    }

    fn refresh(
        &mut self,
        id: SessionId,
        seq: &Sequencer,
        labels: &LabelStore,
        request: Option<&WindowMessage>,
        settlements: Vec<client::Settlement>,
    ) -> HostResult<FrameDelivery> {
        let peer = &self.peers[&id];
        let mut classes = BTreeMap::new();
        let mut states = Vec::new();
        let mut frame = client::Frame {
            sequence: 1,
            deltas: vec![],
            plans: vec![],
            settlements,
        };
        for (&sub, demand) in &peer.demand {
            if request.is_some_and(|w| w.sub_id != sub) {
                continue;
            }
            let verified = self.assets.entries[&demand.subscription.plan]
                .installed
                .verified();
            let plan = verified.executable();
            let policy = self.policy(plan, labels, peer.actor, seq.coarse_time_ms())?;
            let rows = image(seq.store(), plan, peer.actor.principal)?;
            classes.extend(table(labels, &policy, &rows)?);
            let next = rows
                .into_iter()
                .map(|r| (r.row.id, r))
                .collect::<BTreeMap<_, _>>();
            let mut edits = Vec::new();
            for (id, prior) in &demand.rows {
                if !next.contains_key(id) {
                    edits.push(client::RowEdit::Remove {
                        relation: prior.relation,
                        id: *id,
                    })
                }
            }
            for (id, row) in &next {
                if demand.rows.get(id).is_none_or(|old| old.row != row.row) {
                    edits.push(client::RowEdit::Put(Box::new(row.clone())))
                }
            }
            let pos = seq.durable();
            frame.deltas.push(client::ConfirmedDelta {
                window: request.map(|w| window(&w.window)).transpose()?,
                subscription: sub,
                request_id: request.map(|w| w.request_id),
                space_position: pos.space_position,
                user_position: Some(*pos.partition_positions.get(&policy.partition).unwrap_or(&0)),
                policy: Some(policy.clone()),
                edits,
            });
            states.push((sub, verified, policy, next));
        }
        let releases = states
            .iter()
            .map(|(sub, plan, policy, _)| {
                (
                    *sub,
                    Release {
                        plan,
                        session: &peer.session,
                        policy,
                    },
                )
            })
            .collect();
        let classes = classes.into_iter().collect::<Vec<_>>();
        let delivery = checked(CheckedFrame::check(
            &frame,
            &classes,
            &peer.recipient,
            &releases,
        ))?;
        let bytes =
            commonfabric_core_abi::encode_frame(&delivery).ok_or("Invalid frame encoding")?;
        let ServerMessage::Frame(reply) = ServerMessage::decode(&bytes)? else {
            return Err("Expected frame".into());
        };
        let peer = self.peers.get_mut(&id).unwrap();
        peer.recipient = delivery.into_recipient();
        for (sub, _, _, rows) in states {
            peer.demand.get_mut(&sub).unwrap().rows = rows;
        }
        Ok(FrameDelivery {
            dictionaries: reply.dictionaries,
            deltas: reply.deltas,
        })
    }
}

impl Bindings for BrowserBindings {
    fn open(&mut self, store: &mut Store) -> HostResult<()> {
        self.initialize(store)
    }
    fn event_preparer(&self) -> EventPreparer {
        let assets = self.assets.clone();
        Box::new(move |_, message| {
            let plan_hash = message.instance.as_slice().try_into().ok()?;
            let verified = assets
                .entries
                .get(&PlanHash(plan_hash))?
                .installed
                .verified();
            verified
                .executable()
                .interface
                .verbs
                .get(&VerbId(message.verb))?;
            if !message.session_values.is_empty() || message.evidence.is_some() {
                return None;
            }
            Some(EventInput {
                plan_hash,
                arguments: vec![LoggedArgument {
                    value: message.arguments.clone(),
                    label: 0,
                }],
                fuel: NonZeroU64::new(1_000_000)?,
            })
        })
    }
    fn subscribe(
        &mut self,
        read: CoreRead,
        actor: ActingSession,
        request: SubscribeMessage,
    ) -> HostResult<ViewReply<FirstMessage>> {
        Ok(match self.first(read, actor, request) {
            Ok(reply) => ViewReply::Delivery(reply),
            Err(error) => {
                if self
                    .peers
                    .get(&actor.id)
                    .is_some_and(|peer| peer.demand.is_empty())
                {
                    self.peers.remove(&actor.id);
                }
                eprintln!("Subscription refused: {error}");
                ViewReply::Refusal(Refusal::Refused)
            }
        })
    }
    fn window(
        &mut self,
        read: CoreRead,
        actor: ActingSession,
        request: WindowMessage,
    ) -> HostResult<ViewReply<FrameDelivery>> {
        let Ok(value) = window(&request.window) else {
            return Ok(ViewReply::Refusal(Refusal::Refused));
        };
        let Ok(delivery) = self.refresh(
            actor.id,
            read.sequencer,
            read.labels,
            Some(&request),
            vec![],
        ) else {
            return Ok(ViewReply::Refusal(Refusal::Refused));
        };
        self.peers
            .get_mut(&actor.id)
            .unwrap()
            .demand
            .get_mut(&request.sub_id)
            .unwrap()
            .subscription
            .window = value;
        Ok(ViewReply::Delivery(delivery))
    }
    fn unsubscribe(&mut self, _: CoreRead, actor: ActingSession, sub: u32) {
        if let Some(peer) = self.peers.get_mut(&actor.id) {
            peer.demand.remove(&sub);
            peer.recipient.unsubscribe(sub);
            if peer.demand.is_empty() {
                self.peers.remove(&actor.id);
            }
        }
    }
    fn invoke(
        &mut self,
        verified: commonfabric_core_exec::VerifiedPlan<'_>,
        request: &AdmittedRequest,
        overlay: &mut OverlayView,
        labels: &LabelStore,
    ) -> binding::Result<EventOverlay> {
        Ok(self
            .evaluate(verified, request, overlay, labels)
            .unwrap_or_else(|error| {
                eprintln!("Event refused: {error}");
                EventOverlay::new(EventOutcome::Refused(RefusalReason::Refused(
                    "refused".into(),
                )))
            }))
    }

    fn release(
        &mut self,
        resources: SpaceResources,
        events: &[AdmittedRequest],
        report: BatchReport,
    ) -> HostResult<BatchDelivery> {
        let mut delivery = BatchDelivery::default();
        let mut images = BTreeMap::new();
        let mut replies = BTreeMap::<SessionId, Vec<client::Settlement>>::new();
        for (request, (ingress, decision)) in events.iter().zip(report.outcomes) {
            if request.ingress() != ingress {
                return Err("Mismatched ingress".into());
            }
            let mut outcome = Self::redeliver(decision)?;
            if let Some(peer) = self.peers.get_mut(&request.session.id)
                && let Some((&sub, _)) = peer
                    .demand
                    .iter()
                    .find(|(_, d)| d.subscription.plan.0 == request.target.instance)
            {
                let id = request.message.client_event_id.clone();
                checked(peer.recipient.pending(sub, id.clone()))?;
                let mut confirmed = Vec::new();
                let status = if let Outcome::Committed { allocations } = &mut outcome {
                    // Later writes in the batch can retire a just-created row.
                    let hash = PlanHash(request.target.instance);
                    let image_key = (hash, request.session.principal.0);
                    if allocations.len() > 4
                        && let std::collections::btree_map::Entry::Vacant(entry) =
                            images.entry(image_key)
                    {
                        let plan = self.assets.entries[&hash].installed.verified();
                        entry.insert(
                            image(
                                resources.sequencer.store(),
                                plan.executable(),
                                request.session.principal,
                            )?
                            .into_iter()
                            .map(|r| r.row.id)
                            .collect::<BTreeSet<_>>(),
                        );
                    }
                    let mut encoded = Vec::new();
                    for bytes in allocations[4..].chunks_exact(72) {
                        let row = bytes[40..].try_into()?;
                        if images[&image_key].contains(&row) {
                            confirmed.push(client::Allocation {
                                site: SiteId(bytes[..32].try_into()?),
                                ordinal: u64::from_le_bytes(bytes[32..40].try_into()?),
                                confirmed: row,
                            });
                            encoded.extend_from_slice(bytes);
                        }
                    }
                    allocations.clear();
                    allocations.extend_from_slice(&u32::try_from(confirmed.len())?.to_le_bytes());
                    allocations.extend(encoded);
                    client::Outcome::Committed
                } else {
                    client::Outcome::Refused
                };
                replies
                    .entry(request.session.id)
                    .or_default()
                    .push(client::Settlement {
                        id,
                        outcome: status,
                        allocations: confirmed,
                    });
            }
            delivery.outcomes.push(outcome);
        }
        for id in self.peers.keys().copied().collect::<Vec<_>>() {
            match self.refresh(
                id,
                resources.sequencer,
                resources.labels,
                None,
                replies.remove(&id).unwrap_or_default(),
            ) {
                Ok(frame) => {
                    delivery.frames.insert(id, frame);
                }
                Err(error) => {
                    eprintln!("Closing session after refused delivery: {error}");
                    delivery.disconnect.push(id);
                }
            }
        }
        Ok(delivery)
    }
}

/// A binding supplies the host environment for a verified plan. The space
/// owns admission, executable selection, ordered overlays and durable commit.
pub trait Bindings {
    fn open(&mut self, store: &mut Store) -> HostResult<()>;
    fn event_preparer(&self) -> EventPreparer;
    fn subscribe(
        &mut self,
        read: CoreRead,
        actor: ActingSession,
        request: SubscribeMessage,
    ) -> HostResult<ViewReply<FirstMessage>>;
    fn window(
        &mut self,
        read: CoreRead,
        actor: ActingSession,
        request: WindowMessage,
    ) -> HostResult<ViewReply<FrameDelivery>>;
    fn unsubscribe(&mut self, read: CoreRead, actor: ActingSession, sub: u32);
    fn invoke(
        &mut self,
        plan: commonfabric_core_exec::VerifiedPlan<'_>,
        event: &AdmittedRequest,
        overlay: &mut OverlayView,
        labels: &LabelStore,
    ) -> binding::Result<EventOverlay>;
    fn release(
        &mut self,
        resources: SpaceResources,
        events: &[AdmittedRequest],
        report: BatchReport,
    ) -> HostResult<BatchDelivery>;
    fn redeliver(outcome: EventOutcome) -> HostResult<Outcome> {
        Ok(match outcome {
            EventOutcome::Accepted(allocations) => Outcome::Committed { allocations },
            EventOutcome::Refused(_) => Outcome::Refused {
                reason: "refused".encode_utf16().collect(),
            },
        })
    }
}

/// A single writer with verified assets and recipient-specific delivery.
pub struct ExecSpaceCore<B = BrowserBindings> {
    assets: Arc<PlanAssets>,
    bindings: B,
}

impl ExecSpaceCore {
    pub fn new(assets: Arc<PlanAssets>, principals: Vec<PrincipalId>, seed: Bootstrap) -> Self {
        Self::bind(
            assets.clone(),
            BrowserBindings::new(assets, principals, seed),
        )
    }
}

impl<B: Bindings> ExecSpaceCore<B> {
    pub fn bind(assets: Arc<PlanAssets>, bindings: B) -> Self {
        Self { assets, bindings }
    }
}

impl<B: Bindings> SpaceCore for ExecSpaceCore<B> {
    fn open(&mut self, store: &mut Store) -> HostResult<()> {
        self.assets.install(store)?;
        self.bindings.open(store)
    }
    fn event_preparer(&self) -> EventPreparer {
        self.bindings.event_preparer()
    }
    fn subscribe(
        &mut self,
        read: CoreRead,
        actor: ActingSession,
        request: SubscribeMessage,
    ) -> HostResult<ViewReply<FirstMessage>> {
        self.bindings.subscribe(read, actor, request)
    }
    fn window(
        &mut self,
        read: CoreRead,
        actor: ActingSession,
        request: WindowMessage,
    ) -> HostResult<ViewReply<FrameDelivery>> {
        self.bindings.window(read, actor, request)
    }
    fn unsubscribe(&mut self, read: CoreRead, actor: ActingSession, sub: u32) {
        self.bindings.unsubscribe(read, actor, sub)
    }
    fn redeliver(
        _: ActingSession,
        _: &crate::protocol::EventMessage,
        outcome: &[u8],
    ) -> HostResult<Outcome> {
        B::redeliver(EventOutcome::decode(outcome)?)
    }
    fn batch(
        &mut self,
        resources: SpaceResources,
        events: &[AdmittedRequest],
    ) -> HostResult<BatchDelivery> {
        let requests = events
            .iter()
            .map(|e| (e.ingress(), e))
            .collect::<BTreeMap<_, _>>();
        let mut run = |queued: &QueuedEvent, overlay: &mut OverlayView<'_>| {
            let request = requests[&queued.ingress];
            let asset = self
                .assets
                .entries
                .get(&PlanHash(queued.plan_hash))
                .ok_or(binding::Error::Format("Missing executable"))?;
            self.bindings.invoke(
                asset.installed.verified(),
                request,
                overlay,
                resources.labels,
            )
        };
        resources.sequencer.store().take_work();
        let report = resources.sequencer.submit(
            events.iter().map(AdmittedRequest::queued).collect(),
            &mut run,
            BatchOptions {
                coarse_time_ms: events.last().ok_or("Empty turn")?.admitted_at_ms(),
                ..Default::default()
            },
        )?;
        self.bindings.release(resources, events, report)
    }
}
