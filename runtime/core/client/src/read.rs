//! Resolves names before binding reads and events to permanent instance IDs.

use crate::{
    ClientError, ClientResult, TypedDelivery,
    session::{Inbox, Key},
};
use commonfabric_core_ir::plan::PlanHash;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
};
use tokio::time::timeout;

use commonfabric_core_address::parse_strict;
use commonfabric_core_protocol::payload::{Changes, Edit, Field, RowBinding, decode_projection};
use commonfabric_core_protocol::protocol::{
    Dictionaries, ReadOptions, ServerMessage, SubscribeMessage, ViewWindow,
};
use commonfabric_core_protocol::{
    administration::on_branch,
    describe::{Answer, Describe, Described, Export, ExportKind, Type, row_binding},
    resolve::{Kind, Resolve, Resolved, ResolvedMessage, released_rows},
};

use crate::{
    Address, Client, Entity, Failure, Id, Json, Label, Result, at, json,
    retry::{BusyKind, busy_after},
    space, usage, values,
};

pub(crate) type Cache = Arc<Mutex<BTreeMap<(Id, Id), Described>>>;

#[derive(Clone, Default)]
pub struct Read {
    pub count: Option<u32>,
    pub after: Option<Id>,
    pub projection: Option<Vec<u32>>,
    pub parameters: Vec<u8>,
}

impl Read {
    /// A worker needs positive evidence of a removal before clearing Home.
    pub fn request_history() -> Self {
        use commonfabric_core_protocol::argument::{Argument, encode_parameters};
        Self {
            parameters: encode_parameters(&[Argument::Bool(true), Argument::Bool(true)])
                .expect("two booleans"),
            ..Self::default()
        }
    }

    /// Lists only the caller's request identifiers, spaces and states on this server.
    pub fn all_requests() -> Self {
        use commonfabric_core_protocol::argument::{Argument, encode_parameters};
        Self {
            parameters: encode_parameters(&[Argument::Bool(true)]).expect("one boolean"),
            ..Self::default()
        }
    }
}

/// One baseline or delta. `Edit::Existence` labels the view. Each
/// `Edit::Update` carries the row existence label and each field's labels.
/// An omitted row label on a delta leaves the prior label in force.
#[derive(Debug)]
pub struct Delivery {
    pub json: Json,
    pub changes: Changes<Field>,
}

pub(crate) struct Target {
    pub address: Address,
    pub instance: Id,
    pub description: Described,
    pub export: Export,
}

pub(crate) fn not_found(error: &(dyn std::error::Error + 'static)) -> bool {
    error
        .downcast_ref::<Failure>()
        .is_some_and(|f| f.0["status"] == "not-found")
}

impl Client {
    pub(crate) fn check_authority(&self, address: &Address) -> Result<()> {
        if address.authority() != &self.authority {
            return Err(usage("Address belongs to another deployment").into());
        }
        Ok(())
    }

    fn scoped(&self, bytes: Option<Vec<u8>>) -> Result<Vec<u8>> {
        let bytes = bytes.ok_or("Invalid request")?;
        Ok(match self.branch {
            Some(n) => on_branch(bytes, n).ok_or("Invalid branch")?,
            None => bytes,
        })
    }

    pub(crate) async fn lookup(&self, address: &Address) -> Result<(Address, Id, Kind)> {
        self.check_authority(address)?;
        let request = Resolve {
            request_id: self.request_id()?,
            address: address.to_string(),
        };
        let bytes = self
            .exchange(
                Key::Request(request.request_id),
                self.scoped(request.encode())?,
            )
            .await?;
        let Some(ResolvedMessage { result, .. }) = ResolvedMessage::decode(&bytes) else {
            return Err("Expected resolved".into());
        };

        match result {
            Resolved::Found {
                kind,
                space: found,
                entity,
                canonical,
            } => {
                let canonical = parse_strict(&canonical)?;
                self.check_authority(&canonical)?;
                if found != space(address)? || found != space(&canonical)? {
                    return Err("Resolution changed space".into());
                }
                Ok((canonical, entity, kind))
            }
            Resolved::NotFound => {
                self.clear_cache();
                let mut reply = json!({"status":"not-found","address":address.to_string()});
                if address.entity() == Some(&Entity::Root) {
                    reply["message"] =
                        json!("No root instance is visible. Open an instance address directly.");
                }
                Err(Failure(reply).into())
            }
            Resolved::Unknown(number) => Err(ClientError::unknown_answer(number).into()),
            Resolved::Unavailable { retry_after_ms } => {
                Err(Failure(json!({"status":"busy","retry_after_ms":retry_after_ms})).into())
            }
        }
    }

    /// Resolves an address, waiting out `busy` replies as the busy retry
    /// policy allows.
    pub async fn resolve(&mut self, address: &Address) -> Result<Json> {
        self.outage(BusyKind::Read)
            .retrying(|| self.resolution(address))
            .await
    }

    async fn resolution(&self, address: &Address) -> Result<Json> {
        let (address, id, kind) = self.lookup(address).await?;
        let detail = match kind {
            Kind::Space => json!({"kind":"space"}),
            Kind::Instance { lineage, plan } => {
                json!({"kind":"instance","lineage":hex::encode(lineage.0),"plan_hash":hex::encode(plan.0)})
            }
            Kind::Export { export, what } => {
                json!({"kind":format!("{what:?}").to_lowercase(),"id":export})
            }
            Kind::Row | Kind::OwnedRow { .. } => json!({"kind":"row"}),
            Kind::Field { path } => {
                json!({"kind":"field","path":path.iter().map(|f|f.0).collect::<Vec<_>>()})
            }
        };
        Ok(
            json!({"status":"found","address":address.to_string(),"entity":hex::encode(id),"target":detail}),
        )
    }

    /// Discards cached interfaces on all handles to this lease.
    pub fn clear_cache(&self) {
        self.cache.lock().unwrap().clear();
    }

    async fn interface(
        &self,
        address: &Address,
        instance: Id,
        plan: Option<PlanHash>,
    ) -> Result<Described> {
        let space = space(address)?;
        let key = (space, instance);
        // Resolve always rechecks visibility. A sender with no resolution
        // needs a fresh, restricted interface on every invocation.
        if let Some(plan) = plan
            && let Some(d) = self.cache.lock().unwrap().get(&key)
            && d.plan_hash == plan
        {
            return Ok(d.clone());
        }
        self.cache.lock().unwrap().remove(&key);
        let request = Describe {
            request_id: self.request_id()?,
            space,
            instance,
        };
        let bytes = self
            .exchange(
                Key::Request(request.request_id),
                self.scoped(request.encode())?,
            )
            .await?;
        let reply = match Answer::decode(&bytes).ok_or("Expected described")? {
            Answer::Known(described) => *described,
            Answer::Unknown { kind, .. } => return Err(ClientError::unknown_answer(kind).into()),
        };
        let (_, mut fields) = commonfabric_core_protocol::wire::Reader::message(&bytes)
            .map_err(|_| "Invalid description")?;
        fields.u64().map_err(|_| "Missing sequence")?;
        if let Some(public) = fields
            .optional_fields::<16>()
            .map_err(|_| "Invalid description fields")?[15]
        {
            if commonfabric_core_identity::did_from_public_key(public.try_into()?).digest() != space
            {
                return Err("Invalid described space key".into());
            }
            let mut keys = self.space_keys.lock().unwrap();
            if keys.len() >= 256 {
                keys.pop_first();
            }
            keys.insert(space, public.to_vec());
        }
        if let Some(plan) = plan {
            if reply.plan_hash != plan {
                return Err(Failure(json!({"status":"plan-changed"})).into());
            }
            if reply.origins.is_some() {
                return Ok(reply);
            }
            let mut cache = self.cache.lock().unwrap();
            if cache.len() >= 256 {
                cache.pop_first();
            }
            cache.insert(key, reply.clone());
        }
        Ok(reply)
    }

    /// Waits out `busy` replies as the busy retry policy allows.
    async fn description(&self, address: &Address) -> Result<(Address, Id, Described)> {
        self.outage(BusyKind::Read)
            .retrying(|| self.description_once(address))
            .await
    }

    async fn description_once(&self, address: &Address) -> Result<(Address, Id, Described)> {
        let (address, instance, kind) = self.lookup(address).await?;
        let plan = match kind {
            Kind::Instance { plan, .. } => Some(plan),
            Kind::Export { .. } => None,
            _ => return Err(usage("Expected instance address").into()),
        };
        let d = self.interface(&address, instance, plan).await?;
        Ok((address, instance, d))
    }

    /// Returns the interface with the instance's portable `existence.label`.
    pub async fn describe_labeled(&mut self, address: &Address) -> Result<Described> {
        Ok(self.description(address).await?.2)
    }

    /// The label of what the space of `address` governs because it has no
    /// label of its own: public where everyone may read the space, and
    /// confidential to its readers otherwise (D38). Membership can change
    /// under one plan, so this asks the server each time.
    pub async fn space_label(&mut self, address: &Address) -> Result<Label> {
        let base = at(address, Entity::SpaceInstance, vec![])?;
        let described = self
            .outage(BusyKind::Read)
            .retrying(async || {
                let (base, instance, _) = self.lookup(&base).await?;
                self.interface(&base, instance, None).await
            })
            .await?;
        Ok(described
            .existence
            .ok_or("The server does not state the label of the space")?
            .label)
    }

    pub async fn describe(&mut self, address: &Address) -> Result<Json> {
        let (address, instance, d) = self.description(address).await?;
        let exports = d
            .exports
            .iter()
            .map(|e| {
                let mut item = values::export(e);
                let origin = d.origins.as_ref().and_then(|o| o.get(&e.name));
                if let Some(origin) = origin {
                    item["origin"] = json!({
                        "instance": hex::encode(origin.instance),
                        "lineage": hex::encode(origin.lineage.0),
                        "plan_hash": hex::encode(origin.plan_hash.0)
                    });
                }
                item["address"] = json!(
                    at(
                        &address,
                        Entity::Row(origin.map_or(instance, |o| o.instance)),
                        vec![e.name.clone()]
                    )?
                    .to_string()
                );
                Ok(item)
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(json!({
            "status": "described", "address": address.to_string(),
            "lineage": hex::encode(d.lineage.0), "plan_hash": hex::encode(d.plan_hash.0),
            "existence":d.existence.as_ref().map(values::observation),
            "indexes": d.indexes.iter().map(|i|json!({
                "relation":i.relation,"index":i.index,"query":i.query,
                "expression":i.expression,"keys":i.keys
            })).collect::<Vec<_>>(),
            "exports": exports
        }))
    }

    pub(crate) async fn target(&self, address: &Address, verb: bool) -> Result<Target> {
        let [name] = address.tokens() else {
            return Err(usage("Expected one export name").into());
        };
        let instance_address = at(
            address,
            address.entity().ok_or("Missing entity")?.clone(),
            vec![],
        )?;
        let (base, instance, description) = match self.lookup(&instance_address).await {
            Ok((base, instance, Kind::Instance { plan, .. })) => {
                let description = self.interface(&base, instance, Some(plan)).await?;
                (base, instance, description)
            }
            Ok(_) => return Err(usage("Expected instance").into()),
            // A sender can describe callable verbs on a known instance ID
            // even when the server withholds address resolution.
            Err(error) if verb && not_found(&*error) => {
                let Some(Entity::Row(id)) = instance_address.entity() else {
                    return Err(error);
                };
                let description = match self.interface(&instance_address, *id, None).await {
                    Err(e)
                        if e.downcast_ref::<Failure>()
                            .is_some_and(|f| f.0["class"] == "not-found") =>
                    {
                        return Err(error);
                    }
                    result => result?,
                };
                (instance_address.clone(), *id, description)
            }
            Err(error) => return Err(error),
        };
        let mut candidates = description
            .exports
            .iter()
            .filter(|e| e.name == *name && (e.kind == ExportKind::Verb) == verb);
        let export = candidates
            .next()
            .ok_or_else(|| {
                Failure(json!({
                    "status": "not-found", "address": address.to_string(),
                    "message": "No such visible export"
                }))
            })?
            .clone();
        if candidates.next().is_some() {
            return Err(usage("Ambiguous export").into());
        }
        let (instance, description) =
            if let Some(origin) = description.origins.as_ref().and_then(|o| o.get(name)) {
                // Pin the event and delivery checks to the owner of these IDs.
                let owner = self
                    .interface(&base, origin.instance, Some(origin.plan_hash))
                    .await?;
                if owner.lineage != origin.lineage
                    || owner.origins.as_ref().is_some_and(|o| o.contains_key(name))
                    || !owner
                        .exports
                        .iter()
                        .any(|e| e.name == *name && e.kind == export.kind && e.id == export.id)
                {
                    return Err(Failure(json!({"status":"plan-changed"})).into());
                }
                (origin.instance, owner)
            } else {
                (instance, description)
            };
        Ok(Target {
            address: at(&base, Entity::Row(instance), vec![export.name.clone()])?,
            instance,
            description,
            export,
        })
    }

    pub async fn read(&mut self, address: &Address, options: Read) -> Result<Json> {
        Ok(self.read_labeled(address, options).await?.json)
    }

    /// Reads a window using declared field names and literal union values.
    pub async fn read_named(&self, address: &Address, options: Read) -> Result<Json> {
        let mut handle = self.open_view(address, options, true).await?;
        handle.next_named().await
    }

    /// Reads a single window with decoded kernel labels. Waits out `busy`
    /// replies as the busy retry policy allows.
    pub async fn read_labeled(&mut self, address: &Address, options: Read) -> Result<Delivery> {
        self.outage(BusyKind::Read)
            .retrying(|| async {
                let target = self.target(address, false).await?;
                self.subscribe_labeled(
                    &target.address,
                    target.instance,
                    target.export.id,
                    options.clone(),
                    true,
                )
                .await
            })
            .await
    }

    /// Reads the invitation before the recipient has access to resolve or describe.
    pub async fn preview(
        &mut self,
        address: &Address,
        id: [u8; 16],
        secret: Option<Vec<u8>>,
    ) -> Result<Json> {
        Ok(self.preview_labeled(address, id, secret).await?.json)
    }

    /// Reads an invitation with labels before the recipient has membership.
    pub async fn preview_labeled(
        &mut self,
        address: &Address,
        id: [u8; 16],
        secret: Option<Vec<u8>>,
    ) -> Result<Delivery> {
        self.check_authority(address)?;
        let Some(Entity::Row(instance)) = address.entity() else {
            return Err(
                usage("Supply the canonical space instance address from the issuer").into(),
            );
        };
        let parameters = values::preview(id, secret)?;
        let mut delivery = self
            .outage(BusyKind::Read)
            .retrying(|| {
                self.subscribe_labeled(
                    address,
                    *instance,
                    5,
                    Read {
                        parameters: parameters.clone(),
                        ..Default::default()
                    },
                    true,
                )
            })
            .await?;
        delivery.json["preview"] = preview_terms(&delivery.changes)?;
        Ok(delivery)
    }

    pub(crate) async fn subscribe(
        &mut self,
        address: &Address,
        instance: Id,
        view: u32,
        read: Read,
        once: bool,
    ) -> Result<Json> {
        Ok(self
            .subscribe_labeled(address, instance, view, read, once)
            .await?
            .json)
    }

    async fn subscribe_labeled(
        &self,
        address: &Address,
        instance: Id,
        view: u32,
        read: Read,
        once: bool,
    ) -> Result<Delivery> {
        let mut handle = self.open_read(address, instance, view, read, once).await?;
        handle.labeled().await
    }

    pub(crate) async fn open_read(
        &self,
        address: &Address,
        instance: Id,
        view: u32,
        read: Read,
        once: bool,
    ) -> Result<FollowHandle> {
        let (id, inbox, first) = self
            .start_read(address, instance, view, &read, once)
            .await?;
        Ok(FollowHandle {
            address: address.clone(),
            id,
            inbox,
            first: Some(first),
            export: None,
            plan: None,
            cache: self.cache.clone(),
            timeout: self.config.request_timeout,
            client: self.clone(),
            instance,
            view,
            read,
            once,
        })
    }

    /// Subscribes, returning the subscription's ID, its inbox and its first
    /// message.
    async fn start_read(
        &self,
        address: &Address,
        instance: Id,
        view: u32,
        read: &Read,
        once: bool,
    ) -> Result<(u32, Inbox, hyper::body::Bytes)> {
        let count = read.count.unwrap_or(100.min(self.limits.window));
        if count == 0 || count > self.limits.window {
            return Err(usage("Window outside session limits").into());
        }
        let id = self.request_id()?;
        let request = SubscribeMessage {
            sub_id: id,
            request_id: id,
            space: space(address)?.to_vec(),
            instance: instance.to_vec(),
            view,
            parameters: read.parameters.clone(),
            window: ViewWindow {
                cursor: read.after.map(Vec::from).unwrap_or_default(),
                count,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
            session_values: vec![],
        };
        let bytes = request.encode_scoped(
            &ReadOptions {
                once,
                projection: read.projection.clone(),
                ..Default::default()
            },
            self.branch,
        )?;
        let (inbox, first) = timeout(self.config.request_timeout, async {
            let mut inbox = self.start_request(Key::Request(id), bytes, !once).await?;
            let first = inbox.receive().await?;
            Ok::<_, Box<dyn std::error::Error + Send + Sync>>((inbox, first))
        })
        .await??;
        if let (ServerMessage::First(_), Some(generation)) =
            ServerMessage::decode_positioned(&first)?
        {
            self.generations
                .lock()
                .unwrap()
                .insert(space(address)?, generation);
        }
        Ok((id, inbox, first))
    }

    async fn read_handle(
        &self,
        address: &Address,
        options: Read,
        once: bool,
    ) -> Result<FollowHandle> {
        let target = self.target(address, false).await?;
        let mut handle = self
            .open_read(
                &target.address,
                target.instance,
                target.export.id,
                options,
                once,
            )
            .await?;
        handle.plan = Some(target.description.plan_hash);
        handle.export = Some(target.export);
        Ok(handle)
    }

    /// Reads a typed baseline without constructing the CLI wire dump.
    /// Waits out `busy` replies as the busy retry policy allows.
    pub async fn read_typed(
        &self,
        address: &Address,
        options: Read,
    ) -> ClientResult<TypedDelivery> {
        self.open_view(address, options, true)
            .await
            .map_err(ClientError::classify)?
            .next()
            .await
    }

    /// Opens a live view. The first call to `next` returns the baseline.
    /// Waits out `busy` replies as the busy retry policy allows, opening
    /// it and whenever the deployment ends it as busy.
    pub async fn follow_handle(
        &self,
        address: &Address,
        options: Read,
    ) -> ClientResult<FollowHandle> {
        self.open_follow(address, options)
            .await
            .map_err(ClientError::classify)
    }

    async fn open_follow(&self, address: &Address, options: Read) -> Result<FollowHandle> {
        self.open_view(address, options, false).await
    }

    /// Opens a view for one baseline or for all its changes.
    pub(crate) async fn open_view(
        &self,
        address: &Address,
        options: Read,
        once: bool,
    ) -> Result<FollowHandle> {
        let kind = if once {
            BusyKind::Read
        } else {
            BusyKind::Follow
        };
        self.outage(kind)
            .retrying(|| self.read_handle(address, options.clone(), once))
            .await
    }

    /// Streams the same edits as follow, using the subscription's field names.
    pub async fn follow_named(
        self,
        address: &Address,
        options: Read,
        mut emit: impl FnMut(Json) -> Result<()>,
    ) -> Result<()> {
        let mut stream = self.open_follow(address, options).await?;
        loop {
            emit(stream.next_named().await?)?;
        }
    }

    /// Streams the baseline and all subsequent changes to a JSON callback.
    pub async fn follow(
        self,
        address: &Address,
        options: Read,
        mut emit: impl FnMut(Json) -> Result<()>,
    ) -> Result<()> {
        self.follow_labeled(address, options, |delivery| emit(delivery.json))
            .await
    }

    /// Streams decoded labels alongside the baseline and each subsequent delta.
    pub async fn follow_labeled(
        self,
        address: &Address,
        options: Read,
        mut emit: impl FnMut(Delivery) -> Result<()>,
    ) -> Result<()> {
        let mut stream = self.open_follow(address, options).await?;
        loop {
            emit(stream.labeled().await?)?;
        }
    }
}

/// Owns one subscription. Dropping the handle queues an unsubscribe.
pub struct FollowHandle {
    address: Address,
    id: u32,
    inbox: Inbox,
    first: Option<hyper::body::Bytes>,
    export: Option<Export>,
    plan: Option<PlanHash>,
    cache: Cache,
    timeout: std::time::Duration,
    /// What it subscribed to, on which lease: to subscribe again when the
    /// deployment ends the subscription as busy.
    client: Client,
    instance: Id,
    view: u32,
    read: Read,
    once: bool,
}

impl FollowHandle {
    /// The description of the export, once it has arrived. It has the names and
    /// numbers of the fields. A delivery under another plan is an error.
    pub fn export(&self) -> Option<&Export> {
        self.export.as_ref()
    }

    /// The plan that the instance had when the view was opened. A delivery
    /// under another plan is an error.
    pub fn plan(&self) -> Option<Id> {
        self.plan.map(|plan| plan.0)
    }

    /// Waits for the next baseline or delta. Idle views have no deadline.
    pub async fn next(&mut self) -> ClientResult<TypedDelivery> {
        Ok(self.next_window().await?.0)
    }

    /// Also reports whether the view has rows after the window.
    pub async fn next_window(&mut self) -> ClientResult<(TypedDelivery, bool)> {
        let packet = self.packet().await.map_err(ClientError::classify)?;
        let more = packet.binding.is_some_and(|binding| binding.has_more);
        let export = self.packet_export(&packet)?;
        let delivery = TypedDelivery::decode(packet, export).map_err(ClientError::classify)?;
        Ok((delivery, more))
    }

    /// Renders a baseline or delta using the interface of this subscription.
    async fn next_named(&mut self) -> Result<Json> {
        let packet = self.packet().await?;
        // A directory row lookup returns the owning instance's columns
        // and plan. The opaque record placeholder describes none of them.
        let export = if matches!(self.export.as_ref().and_then(|e| e.rows.as_ref()), Some(Type::Record(fields))
            if matches!(fields.as_slice(),[field] if matches!(&field.ty,Type::Scalar(kind) if kind=="record")))
        {
            None
        } else {
            self.packet_export(&packet)
                .map_err(|_| Failure(json!({"status":"plan-changed"})))?
        };
        Ok(delivery(&self.address, self.id, self.plan, &packet, export)?.json)
    }

    fn packet_export(&self, packet: &Packet) -> ClientResult<Option<&Export>> {
        // A plan can change between resolution and subscription, or while
        // following. Never name a field using a different plan's interface.
        if let Some(plan) = self.plan
            && let Some(binding) = packet.binding
            && binding.plan_hash != plan
        {
            self.cache.lock().unwrap().clear();
            return Err(ClientError::Refused {
                class: Some("plan-changed".into()),
                message: "Plan changed. Reopen the subscription.".into(),
            });
        }
        Ok(self
            .export
            .as_ref()
            .filter(|e| packet.binding.is_none_or(|entry| entry.view == e.id)))
    }

    /// Waits for the socket task to send the unsubscribe. The protocol has no acknowledgment.
    pub async fn unfollow(mut self) -> ClientResult<()> {
        timeout(self.timeout, self.inbox.unsubscribe())
            .await
            .map_err(|_| ClientError::Timeout)?
            .map_err(ClientError::classify)
    }

    async fn labeled(&mut self) -> Result<Delivery> {
        let packet = self.packet().await?;
        delivery(&self.address, self.id, self.plan, &packet, None)
    }

    /// The next delivery. When the deployment ends the subscription as
    /// busy, waits as asked and subscribes again on the same lease, as the
    /// busy retry policy allows: the next delivery is then a fresh
    /// baseline.
    async fn packet(&mut self) -> Result<Packet> {
        let mut outage = self.client.outage(BusyKind::Follow);
        let mut result = self.packet_once().await;
        loop {
            let Some(after) = result.as_ref().err().and_then(|e| busy_after(e.as_ref())) else {
                return result;
            };
            if !outage.wait(after).await {
                return result;
            }
            result = match self.resubscribe().await {
                Ok(()) => self.packet_once().await,
                Err(error) => Err(error),
            };
        }
    }

    async fn resubscribe(&mut self) -> Result<()> {
        let (id, inbox, first) = self
            .client
            .start_read(
                &self.address,
                self.instance,
                self.view,
                &self.read,
                self.once,
            )
            .await?;
        // The old inbox unsubscribes from a subscription already ended.
        self.inbox = inbox;
        self.id = id;
        self.first = Some(first);
        Ok(())
    }

    async fn packet_once(&mut self) -> Result<Packet> {
        let initial = self.first.is_some();
        let bytes = match self.first.take() {
            Some(bytes) => bytes,
            None => self.inbox.receive().await?,
        };
        let (message, generation) = ServerMessage::decode_positioned(&bytes)?;
        match message {
            ServerMessage::First(m) if m.sub_id == self.id && m.request_id == self.id => {
                Ok(Packet {
                    binding: row_binding(
                        &m.dictionaries.identifiers,
                        std::iter::once(m.sub_id),
                        self.id,
                    )
                    .map_err(|_| "Invalid row binding")?,
                    rows: m.rows,
                    delta: false,
                    positions: m.positions,
                    generation,
                    dictionaries: m.dictionaries,
                })
            }
            ServerMessage::Frame(m) if !initial => {
                let binding = row_binding(
                    &m.dictionaries.identifiers,
                    m.deltas.iter().map(|d| d.sub_id),
                    self.id,
                )
                .map_err(|_| "Invalid row binding")?;
                let d = m
                    .deltas
                    .into_iter()
                    .find(|d| d.sub_id == self.id)
                    .ok_or("Missing subscription delta")?;
                Ok(Packet {
                    binding,
                    rows: d.delta,
                    delta: true,
                    positions: d.positions,
                    generation,
                    dictionaries: m.dictionaries,
                })
            }
            _ => Err("Unexpected subscription message".into()),
        }
    }
}

pub(crate) struct Packet {
    binding: Option<RowBinding>,
    pub rows: Vec<u8>,
    pub delta: bool,
    pub positions: commonfabric_core_protocol::protocol::Positions,
    pub generation: Option<u64>,
    dictionaries: Dictionaries,
}

/// Decodes the fixed SHARE-11 projection without a member-only description.
fn preview_terms(changes: &Changes<Field>) -> Result<Json> {
    use commonfabric_core_identity::MlDsa65Did;
    use commonfabric_core_protocol::outcome::Value;

    let mut rows = changes.values().flatten().filter_map(|edit| match edit {
        Edit::Update { fields, .. } => Some(fields),
        _ => None,
    });
    let (Some(fields), None) = (rows.next(), rows.next()) else {
        return Err("Expected one invitation".into());
    };
    let field = |id| fields.get(&id)?.as_ref()?.value.as_ref();
    let (
        Some(Value::Bytes(note)),
        Some(Value::Enum(role)),
        Some(Value::Int(expires)),
        Some(Value::Bytes(issuer)),
    ) = (field(1), field(2), field(3), field(4))
    else {
        return Err("Invalid invitation".into());
    };
    let role = match role {
        1 => "reader",
        2 => "writer",
        3 => "owner",
        _ => return Err("Invalid invitation role".into()),
    };
    let mut terms = json!({
        "issuer": MlDsa65Did::from_digest(issuer.as_slice().try_into()?).as_str(),
        "role":role, "expires_at_ms":expires, "note":std::str::from_utf8(note)?,
    });
    for (id, name) in [(5, "root_lineage"), (6, "space_name"), (7, "inviter_name")] {
        match field(id) {
            None => (),
            Some(Value::Bytes(bytes)) if id == 5 => terms[name] = json!(hex::encode(bytes)),
            Some(Value::Bytes(bytes)) => terms[name] = json!(std::str::from_utf8(bytes)?),
            _ => return Err("Invalid invitation field".into()),
        }
    }
    Ok(terms)
}

/// A reason belongs to a page, and this client does not ask for one.
pub(crate) const FAILED_LIST: &str = "A list of this view is not available";

/// Keeps the order of placements, removals and partial field updates on the wire.
fn edits(
    address: &Address,
    changes: &Changes<Field>,
    export: Option<&Export>,
) -> Result<Vec<Json>> {
    let mut edits = Vec::new();
    let mut names = values::NameBudget::default();
    for ((view, slot), changes) in changes {
        for change in changes {
            let (id, mut item) = match change {
                Edit::Existence(_) => continue,
                Edit::Reason(_) => return Err(FAILED_LIST.into()),
                Edit::Remove(id) => (id, json!({"op":"remove"})),
                Edit::Place { id, at } => (id, json!({"op":"place","at":at})),
                Edit::Update {
                    id,
                    fields,
                    support,
                    ..
                } => {
                    let schema = if support.is_none() {
                        crate::typed::row_schema(export, view.0, *slot)
                    } else {
                        None
                    };
                    let mut decoded = serde_json::Map::new();
                    let mut removed = Vec::new();
                    let mut unavailable = serde_json::Map::new();
                    let mut seen = BTreeSet::new();
                    for (key, field) in fields {
                        let (name, ty) = names.column(schema, *key)?;
                        if schema.is_some() && !seen.insert(name.clone()) {
                            return Err("Ambiguous field name".into());
                        }
                        if let Some(field) = field {
                            if let Some(reason) = field.reason {
                                let reason = format!("{reason:?}").to_lowercase();
                                unavailable.insert(name.clone(), json!(reason));
                            }
                            let value = field
                                .value
                                .as_ref()
                                .map(|v| names.output_as(v, address, ty))
                                .transpose()?
                                .unwrap_or_default();
                            decoded.insert(name, value);
                        } else {
                            removed.push(if ty.is_some() {
                                json!(name)
                            } else {
                                json!(key)
                            });
                        }
                    }
                    let mut item = json!({"op":"update","fields":decoded,"removed":removed});
                    if !unavailable.is_empty() {
                        item["unavailable"] = unavailable.into();
                    }
                    (id, item)
                }
            };
            item["address"] = json!(at(address, Entity::Row(*id.as_bytes()), vec![])?.to_string());
            item["view"] = json!(view.0);
            item["slot"] = json!(slot);
            edits.push(item);
        }
    }
    Ok(edits)
}

fn delivery(
    address: &Address,
    sub_id: u32,
    resolved: Option<PlanHash>,
    packet: &Packet,
    export: Option<&Export>,
) -> Result<Delivery> {
    let bytes = &packet.rows;
    let delta = packet.delta;
    let positions = &packet.positions;
    let generation = packet.generation;
    let dictionaries = &packet.dictionaries;
    let changes = decode_projection(bytes, delta).ok_or("Invalid view projection")?;
    let mut seen = BTreeSet::new();
    let rows = released_rows(bytes, delta)
        .ok_or("Invalid row projection")?
        .into_iter()
        .filter(|id| seen.insert(*id))
        .map(|id| Ok(at(address, Entity::Row(id), vec![])?.to_string()))
        .collect::<Result<Vec<_>>>()?;
    let mut json = json!({
        "status": if delta { "delta" } else { "first" },
        "sub_id": sub_id,
        "address": address.to_string(), "position": positions.space,
        "user_position": positions.user, "generation": generation, "rows": rows,
        "edits": edits(address, &changes, export)?,
        "projection": hex::encode(bytes), "identifiers": hex::encode(&dictionaries.identifiers),
        "labels": hex::encode(&dictionaries.labels)
    });
    // The rows end at the window's count, which is easily taken for the
    // whole view.
    if let Some(binding) = &packet.binding {
        json["more"] = binding.has_more.into();
    }
    // Field numbers are those of this plan alone. A window without a binding
    // is of the plan that the address was resolved with.
    if let Some(plan) = packet.binding.map(|binding| binding.plan_hash).or(resolved) {
        json["plan_hash"] = hex::encode(plan.0).into();
    }
    Ok(Delivery { json, changes })
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_identity::MlDsa65Did;
    use commonfabric_core_ir::plan::{RelationId, UnavailableReason, ViewId, WorkCounts};
    use commonfabric_core_protocol::{describe, outcome::Value, payload::id_from_bytes};

    const VIEW: u32 = 4;

    fn export(names: [&str; 2]) -> Export {
        let field = |id, name: &str| describe::Field {
            id,
            name: name.into(),
            optional: true,
            label: String::new(),
            ty: Type::Scalar("string".into()),
        };
        Export {
            id: VIEW,
            name: "entries".into(),
            kind: ExportKind::View,
            description: None,
            parameters: vec![],
            rows: Some(Type::Record(vec![field(7, names[0]), field(9, names[1])])),
            event: None,
            result: None,
            effects: vec![],
            requirements: vec![],
            work: WorkCounts {
                rows_returned: true,
                changes_since_read: true,
                relations_scanned: Default::default(),
                reference_hops: 0,
                other_spaces: 0,
                first_result_round_trips: 1,
            },
            needs_person: false,
            callable: None,
        }
    }

    fn update(support: Option<RelationId>) -> Edit<Field> {
        let text = Field {
            wrapped: false,
            reason: None,
            value: Some(Value::Text(b"Soup".to_vec())),
            labels: Default::default(),
            references: Default::default(),
        };
        Edit::Update {
            support,
            id: id_from_bytes(&[2; 32]),
            label: None,
            fields: [(7, Some(text)), (9, None)].into(),
        }
    }

    fn sent(slot: u32, edit: Edit<Field>, export: Option<&Export>) -> Result<Json> {
        let space = MlDsa65Did::from_digest([1; 32]);
        let base = crate::parse_lenient(&format!("cf://example.com/{}", space.as_str()), None)?;
        let changes = [((ViewId(VIEW), slot), vec![edit])].into();
        let mut edits = edits(&base, &changes, export)?;
        assert_eq!(edits.len(), 1);
        Ok(edits.remove(0))
    }

    #[test]
    fn an_update_names_only_the_fields_its_export_declares() -> Result<()> {
        let entries = export(["title", "note"]);
        let named = json!([{"title": "Soup"}, ["note"]]);
        let numbered = json!([{"7": "Soup"}, [9]]);
        let other = Export {
            id: VIEW + 1,
            ..entries.clone()
        };
        // A query sends the rows of a view with another ID.
        let query = Export {
            kind: ExportKind::Query,
            ..other.clone()
        };
        for (slot, support, export, expected) in [
            (0, None, Some(&entries), &named),
            (0, None, Some(&query), &named),
            (0, None, Some(&other), &numbered),
            (0, None, None, &numbered),
            (1, None, Some(&entries), &numbered),
            (0, Some(RelationId(3)), Some(&entries), &numbered),
        ] {
            let edit = sent(slot, update(support), export)?;
            assert_eq!(edit["op"], "update");
            assert_eq!(&json!([edit["fields"], edit["removed"]]), expected);
        }

        let repeated = export(["title", "title"]);
        assert!(sent(0, update(None), Some(&repeated)).is_err());
        Ok(())
    }

    #[test]
    fn a_failed_value_gives_its_reason_under_the_name_of_its_field() -> Result<()> {
        let mut failed = update(None);
        if let Edit::Update { fields, .. } = &mut failed {
            let field = fields.get_mut(&7).unwrap().as_mut().unwrap();
            (field.value, field.reason) = (None, Some(UnavailableReason::Error));
        }
        for (export, name) in [(Some(export(["title", "note"])), "title"), (None, "7")] {
            let edit = sent(0, failed.clone(), export.as_ref())?;
            assert_eq!(edit["fields"], json!({(name): null}));
            assert_eq!(edit["unavailable"], json!({(name): "error"}));
            // An absent field is only removed.
            assert_eq!(edit["removed"].as_array().map(Vec::len), Some(1));
        }
        assert_eq!(sent(0, update(None), None)?.get("unavailable"), None);
        Ok(())
    }

    #[test]
    fn an_edit_names_the_row_that_it_moves_or_removes() -> Result<()> {
        let id = id_from_bytes(&[2; 32]);
        let placed = sent(0, Edit::Place { id, at: 3 }, None)?;
        assert_eq!((&placed["op"], &placed["at"]), (&json!("place"), &json!(3)));
        let removed = sent(0, Edit::Remove(id), None)?;
        assert_eq!(removed["op"], "remove");
        for edit in [placed, removed] {
            let row = format!("cfrow1:{}", hex::encode([2; 32]));
            assert!(edit["address"].as_str().unwrap().ends_with(&row));
        }
        Ok(())
    }

    // VIEW-79. A list without a reason would look as if it had no rows.
    #[test]
    fn a_window_without_a_binding_names_the_plan_its_address_was_resolved_with() -> Result<()> {
        let space = MlDsa65Did::from_digest([1; 32]);
        let base = crate::parse_lenient(&format!("cf://example.com/{}", space.as_str()), None)?;
        let packet = Packet {
            binding: None,
            rows: [0u32; 2].map(u32::to_le_bytes).concat(),
            delta: false,
            positions: Default::default(),
            generation: None,
            dictionaries: Default::default(),
        };
        let window = delivery(&base, 1, Some(PlanHash([7; 32])), &packet, None)?;
        assert_eq!(window.json["plan_hash"], "07".repeat(32));
        Ok(())
    }

    #[test]
    fn a_list_that_failed_is_an_error_and_not_an_empty_list() {
        let reason = Edit::Reason(Some(UnavailableReason::Error));
        assert_eq!(sent(0, reason, None).unwrap_err().to_string(), FAILED_LIST);

        // One view with one edit: its tag, that it has a reason, and the reason.
        let [one, view, slot] = [1u32, VIEW, 0].map(u32::to_le_bytes);
        let baseline = 0u32.to_le_bytes();
        let edit = [5, 1, 3];
        let packet = Packet {
            binding: None,
            rows: [&baseline[..], &one, &view, &slot, &one, &edit].concat(),
            delta: false,
            positions: Default::default(),
            generation: None,
            dictionaries: Default::default(),
        };
        let typed = crate::typed::TypedDelivery::decode(packet, None);
        assert_eq!(typed.unwrap_err().to_string(), FAILED_LIST);
    }
}
