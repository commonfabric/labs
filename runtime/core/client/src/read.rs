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
    Dictionaries, ReadOptions, ServerMessage, SubscribeMessage, ViewWindow, catch_up,
};
use commonfabric_core_protocol::{
    administration::on_branch,
    describe::{Describe, Described, Export, ExportKind, row_binding},
    resolve::{Kind, Resolve, Resolved, ResolvedMessage, released_rows},
};

use crate::{
    Address, Client, Entity, Failure, Id, Json, Result, at, json,
    retry::{BusyKind, busy_after},
    space, usage, values,
};

pub(crate) type Cache = Arc<Mutex<BTreeMap<(Id, Id), Described>>>;

#[derive(Default)]
struct Storage {
    retained: Option<Retained>,
    #[cfg(feature = "replica")]
    hold: Option<crate::replica::Hold>,
    #[cfg(feature = "replica")]
    output: Option<(Arc<crate::replica::Tracking>, crate::replica::LiveOutput)>,
}

#[derive(Debug, thiserror::Error)]
#[error("Invalid retained row transfer")]
struct RetryBaseline;

pub(crate) struct Retained {
    pub offered_updates: bool,
    pub positions: commonfabric_core_protocol::protocol::Positions,
    pub generation: u64,
    pub projection: Vec<u8>,
    pub plan: PlanHash,
    pub address: String,
}

#[derive(Clone, Default)]
pub struct Read {
    pub count: Option<u32>,
    pub after: Option<Id>,
    pub projection: Option<Vec<u32>>,
    pub parameters: Vec<u8>,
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
        let reply = Described::decode(&bytes).ok_or("Expected described")?;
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

    /// Binds named arguments and the returned window to the same resolved
    /// export. The first delivery is the entire result for a one-time read.
    pub async fn read_export(
        &mut self,
        address: &Address,
        args: &Json,
        options: Read,
        once: bool,
    ) -> ClientResult<FollowHandle> {
        if !options.parameters.is_empty() {
            return Err(ClientError::Usage("Supply named arguments only".into()));
        }
        #[cfg(feature = "replica")]
        let mut hold = crate::replica::Hold::new(self, address, args, &options)
            .await
            .map_err(ClientError::classify)?;
        #[cfg(feature = "replica")]
        let retained = match &hold {
            Some(h) if !once && self.config.engine => h.resume().await,
            _ => None,
        };
        #[cfg(not(feature = "replica"))]
        let retained = None;
        let mut outage = self.outage(if once {
            BusyKind::Read
        } else {
            BusyKind::Follow
        });
        let mut retained = retained;
        loop {
            // Retry the resolution and its subscription as one operation.
            // Only the first attempt may offer the original retained image.
            let result = self
                .open_export(
                    address,
                    args,
                    options.clone(),
                    once,
                    Storage {
                        retained: retained.take(),
                        #[cfg(feature = "replica")]
                        hold: hold.clone(),
                        #[cfg(feature = "replica")]
                        output: None,
                    },
                )
                .await;
            #[cfg(feature = "replica")]
            if result.as_ref().is_err_and(|e| e.is::<RetryBaseline>())
                && let Some(hold) = &mut hold
            {
                timeout(self.config.request_timeout, hold.recover())
                    .await
                    .map_err(|_| ClientError::Timeout)?
                    .map_err(ClientError::classify)?;
                continue;
            }
            let result = result.map_err(ClientError::classify);
            let Err(error) = &result else { break result };
            if !error.is_busy() || !outage.wait(error.retry_after_ms().unwrap_or(0)).await {
                #[cfg(feature = "replica")]
                if let Some(hold) = &hold {
                    hold.open_failed(error);
                }
                break result;
            }
        }
    }

    /// Follow an exported row window with pre-encoded protocol parameters.
    /// A composed presentation takes a cursor, while its presenter's local
    /// function expects the resolved provider record.
    #[cfg(feature = "replica")]
    pub async fn follow_output(
        &self,
        address: &Address,
        options: Read,
    ) -> ClientResult<FollowHandle> {
        let hold = crate::replica::Hold::new(self, address, &Json::Null, &options)
            .await
            .map_err(ClientError::classify)?;
        self.follow_tracked(address, options, hold).await
    }

    #[cfg(feature = "replica")]
    pub(crate) async fn follow_tracked(
        &self,
        address: &Address,
        options: Read,
        hold: Option<crate::replica::Hold>,
    ) -> ClientResult<FollowHandle> {
        let mut handle = self
            .outage(BusyKind::Follow)
            .retrying(|| async {
                let storage = Storage {
                    hold: hold.clone(),
                    ..Default::default()
                };
                let target = self.target(address, false).await?;
                self.open_target(target, options.clone(), false, storage)
                    .await
            })
            .await
            .map_err(ClientError::classify)
            .inspect_err(|error| {
                if let Some(hold) = &hold {
                    hold.open_failed(error);
                }
            })?;
        handle.require_binding = true;
        Ok(handle)
    }

    async fn open_export(
        &mut self,
        address: &Address,
        args: &Json,
        mut options: Read,
        once: bool,
        storage: Storage,
    ) -> Result<FollowHandle> {
        let target = self.target(address, false).await?;
        options.parameters = self
            .parameters(&target.address, &target.export, args)
            .await?;
        let mut handle = self.open_target(target, options, once, storage).await?;
        handle.require_binding = true;
        Ok(handle)
    }

    pub async fn read(&mut self, address: &Address, options: Read) -> Result<Json> {
        Ok(self.read_labeled(address, options).await?.json)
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
        self.open_window(address, instance, view, read, once, Storage::default())
            .await
    }

    async fn open_window(
        &self,
        address: &Address,
        instance: Id,
        view: u32,
        read: Read,
        once: bool,
        storage: Storage,
    ) -> Result<FollowHandle> {
        let mut storage = storage;
        let (id, inbox, first) = self
            .start_read(address, instance, view, &read, once, &mut storage)
            .await?;
        Ok(FollowHandle {
            #[cfg(feature = "replica")]
            hold: if once { storage.hold.take() } else { None },
            storage,
            address: address.clone(),
            id,
            inbox,
            first: Some(first),
            export: None,
            plan: None,
            require_binding: false,
            instance_existence: None,
            stream: Arc::new(()),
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
        storage: &mut Storage,
    ) -> Result<(u32, Inbox, hyper::body::Bytes)> {
        let retained = storage.retained.take();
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
            positions: retained.as_ref().map(|r| r.positions),
            include_changes: false,
        };
        let mut options = ReadOptions {
            once,
            rows: self.config.engine,
            projection: read.projection.clone(),
            generation: retained.as_ref().map(|r| r.generation),
            row_image: retained
                .as_ref()
                .map(|r| commonfabric_core_identity::sha256(&r.projection)),
            row_offer: retained
                .as_ref()
                .filter(|_| self.branch.is_none())
                .and_then(|r| catch_up::RowOffer::new(r.plan, &r.projection)),
        };
        let bytes = self.encode_rows(request, &mut options)?;
        // Both consumers may use only the hints that fit the routed request.
        let retained = retained
            .filter(|_| options.row_image.is_some())
            .map(|mut held| {
                held.offered_updates = options.row_offer.is_some();
                Arc::new(held)
            });
        let (inbox, first) = timeout(self.config.request_timeout, async {
            #[cfg(feature = "replica")]
            let mut inbox = if let Some((output, _)) = &storage.output {
                let hold = storage.hold.as_ref().ok_or("Missing output hold")?;
                self.start_output(id, bytes, output.subscribe(hold, retained.clone()))
                    .await?
            } else {
                self.start_request(Key::Request(id), bytes, !once).await?
            };
            #[cfg(not(feature = "replica"))]
            let mut inbox = self.start_request(Key::Request(id), bytes, !once).await?;
            let first = inbox.receive().await?;
            Ok::<_, Box<dyn std::error::Error + Send + Sync>>((inbox, first))
        })
        .await??;
        let (first, generation) = restore_first(id, first, retained.as_deref())?;
        if let Some(generation) = generation {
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
        self.open_target(target, options, once, Storage::default())
            .await
    }

    async fn open_target(
        &self,
        target: Target,
        options: Read,
        once: bool,
        storage: Storage,
    ) -> Result<FollowHandle> {
        let mut storage = storage;
        #[cfg(feature = "replica")]
        if !once && let Some(hold) = &storage.hold {
            storage.output = Some(hold.tracking(&target)?);
        }
        storage.retained = storage.retained.filter(|r| {
            r.address == target.address.to_string() && r.plan == target.description.plan_hash
        });
        let mut handle = self
            .open_window(
                &target.address,
                target.instance,
                target.export.id,
                options,
                once,
                storage,
            )
            .await?;
        handle.instance_existence = target.description.existence.map(|entry| entry.label);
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
        self.outage(BusyKind::Read)
            .retrying(|| self.read_handle(address, options.clone(), true))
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
        self.outage(BusyKind::Follow)
            .retrying(|| self.read_handle(address, options.clone(), false))
            .await
            .map_err(ClientError::classify)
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
        let mut stream = self
            .outage(BusyKind::Follow)
            .retrying(|| self.read_handle(address, options.clone(), false))
            .await?;
        loop {
            emit(stream.labeled().await?)?;
        }
    }
}

/// Owns one subscription. Dropping the handle queues an unsubscribe.
pub struct FollowHandle {
    storage: Storage,
    address: Address,
    id: u32,
    inbox: Inbox,
    first: Option<hyper::body::Bytes>,
    export: Option<Export>,
    plan: Option<PlanHash>,
    require_binding: bool,
    pub(crate) instance_existence: Option<crate::Label>,
    pub(crate) stream: Arc<()>,
    #[cfg(feature = "replica")]
    pub(crate) hold: Option<crate::replica::Hold>,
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
    /// Waits for the next baseline or delta. Idle views have no deadline.
    pub async fn next(&mut self) -> ClientResult<TypedDelivery> {
        let packet = self.checked_packet().await.map_err(ClientError::classify)?;
        let export = self
            .export
            .as_ref()
            .filter(|e| packet.binding.is_none_or(|entry| entry.view == e.id));
        TypedDelivery::decode(packet, export).map_err(ClientError::classify)
    }

    async fn checked_packet(&mut self) -> Result<Packet> {
        let packet = self.packet().await?;
        if let Err(error) = check_binding(
            packet.binding,
            &self.address,
            self.plan,
            self.export.as_ref().map(|e| e.id),
            self.require_binding,
        ) {
            self.cache.lock().unwrap().clear();
            return Err(error);
        }
        Ok(packet)
    }

    /// Waits for the socket task to send the unsubscribe. The protocol has no acknowledgment.
    pub async fn unfollow(mut self) -> ClientResult<()> {
        timeout(self.timeout, self.inbox.unsubscribe())
            .await
            .map_err(|_| ClientError::Timeout)?
            .map_err(ClientError::classify)
    }

    /// Receive one labeled delivery with its subscription and review metadata.
    pub async fn labeled(&mut self) -> Result<Delivery> {
        let packet = self.checked_packet().await?;
        packet.labeled(&self.address, self.id, self.require_binding)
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

    #[cfg(all(feature = "replica", feature = "engine"))]
    pub(crate) fn output_hold(&self) -> Option<&crate::replica::Hold> {
        self.storage.hold.as_ref()
    }

    async fn resubscribe(&mut self) -> Result<()> {
        #[cfg(feature = "replica")]
        if let Some(hold) = &mut self.storage.hold {
            hold.restart();
        }
        let (id, inbox, first) = self
            .client
            .start_read(
                &self.address,
                self.instance,
                self.view,
                &self.read,
                self.once,
                &mut self.storage,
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
        Packet::decode(self.id, &bytes, initial)
    }
}

fn restore_first(
    id: u32,
    first: hyper::body::Bytes,
    retained: Option<&Retained>,
) -> Result<(hyper::body::Bytes, Option<u64>)> {
    let (mut incoming, generation) = ServerMessage::decode_positioned(&first)?;
    let first = if let Some(held) = retained
        && (matches!(incoming, ServerMessage::Frame(_))
            || matches!(&incoming, ServerMessage::First(page) if catch_up::compressed(page)))
    {
        restore_message(id, &mut incoming, generation, held, &first).map_err(|_| RetryBaseline)?;
        commonfabric_core_protocol::protocol::with_restore(incoming.encode()?, held.generation, 0)?
            .into()
    } else {
        first
    };
    Ok((first, generation))
}

pub(crate) fn restore_message(
    id: u32,
    message: &mut ServerMessage,
    generation: Option<u64>,
    held: &Retained,
    wire: &[u8],
) -> Result<()> {
    if let ServerMessage::First(page) = message
        && catch_up::compressed(page)
    {
        if !held.offered_updates
            || page.sub_id != id
            || page.request_id != id
            || generation != Some(held.generation)
            || ServerMessage::decode_restore(wire)?
                .1
                .journal_gap_gen
                .is_some()
        {
            return Err("Unexpected compressed window".into());
        }
        let rows = catch_up::expand(page, held.plan, held.positions, &held.projection)
            .map_err(|_| RetryBaseline)?;
        if wire.len() - page.rows.len() + rows.len() > commonfabric_core_protocol::MAX_FRAME_BYTES {
            return Err(RetryBaseline.into());
        }
        page.rows = rows;
    } else if let ServerMessage::Frame(frame) = message {
        let [part] = frame.deltas.as_slice() else {
            return Err("Invalid resumed window".into());
        };
        if part.sub_id != id
            || part.request_id != Some(id)
            || !part.delta.is_empty()
            || part.positions != held.positions
            || generation != Some(held.generation)
        {
            return Err("Unexpected resumed window".into());
        }
        *message = ServerMessage::First(commonfabric_core_protocol::protocol::FirstMessage {
            seq: frame.seq,
            sub_id: id,
            request_id: id,
            positions: part.positions,
            dictionaries: std::mem::take(&mut frame.dictionaries),
            rows: held.projection.clone(),
            support_rows: vec![],
            changes: None,
        });
    }
    Ok(())
}

pub(crate) fn check_binding(
    binding: Option<RowBinding>,
    address: &Address,
    plan: Option<PlanHash>,
    view: Option<u32>,
    require_binding: bool,
) -> Result<()> {
    // A plan can change between resolution and subscription, or while
    // following. Never name a field using a different plan's interface.
    if let Some(plan) = plan
        && let Some(binding) = binding
        && binding.plan_hash != plan
    {
        return Err(ClientError::Refused {
            class: Some("plan-changed".into()),
            message: "Plan changed. Reopen the subscription.".into(),
        }
        .into());
    }
    if require_binding
        && !binding.is_some_and(|b| {
            address.entity() == Some(&Entity::Row(b.instance)) && view == Some(b.view)
        })
    {
        return Err(ClientError::Protocol("Unexpected export binding".into()).into());
    }
    Ok(())
}

impl Packet {
    pub(crate) fn labeled(
        self,
        address: &Address,
        id: u32,
        require_binding: bool,
    ) -> Result<Delivery> {
        let packet = self;
        let mut result = delivery(
            address,
            id,
            &packet.rows,
            packet.delta,
            packet.positions,
            packet.generation,
            &packet.dictionaries,
        )?;
        result.json["render_seq"] = json!(packet.seq);
        if let Some(binding) = packet.binding {
            result.json["has_more"] = json!(binding.has_more);
            if require_binding {
                result.json["view"] = json!(binding.view);
                result.json["plan"] = json!(hex::encode(binding.plan_hash.0));
            }
        }
        Ok(result)
    }

    fn decode(id: u32, bytes: &[u8], initial: bool) -> Result<Self> {
        let (mut message, generation) = ServerMessage::decode_positioned(bytes)?;
        let mut packet = Self::take_rows(id, &mut message, generation, initial)?;
        packet.dictionaries = match message {
            ServerMessage::First(m) => m.dictionaries,
            ServerMessage::Frame(m) => m.dictionaries,
            _ => return Err("Unexpected subscription message".into()),
        };
        Ok(packet)
    }

    // Keep the complete list of IDs in place while taking each projection.
    // Bindings in a mixed frame use the original delivery order. Only a
    // live receipt needs the dictionary bytes after binding.
    pub(crate) fn take_rows(
        id: u32,
        message: &mut ServerMessage,
        generation: Option<u64>,
        initial: bool,
    ) -> Result<Self> {
        match message {
            ServerMessage::First(m) if m.sub_id == id && m.request_id == id => Ok(Packet {
                binding: row_binding(&m.dictionaries.identifiers, std::iter::once(m.sub_id), id)
                    .map_err(|_| "Invalid row binding")?,
                seq: m.seq,
                rows: std::mem::take(&mut m.rows),
                delta: false,
                positions: m.positions,
                generation,
                dictionaries: Dictionaries::default(),
            }),
            ServerMessage::Frame(m) if !initial => {
                let binding = row_binding(
                    &m.dictionaries.identifiers,
                    m.deltas.iter().map(|d| d.sub_id),
                    id,
                )
                .map_err(|_| "Invalid row binding")?;
                let d = m
                    .deltas
                    .iter_mut()
                    .find(|d| d.sub_id == id)
                    .ok_or("Missing subscription delta")?;
                Ok(Packet {
                    binding,
                    seq: m.seq,
                    rows: std::mem::take(&mut d.delta),
                    delta: true,
                    positions: d.positions,
                    generation,
                    dictionaries: Dictionaries::default(),
                })
            }
            _ => Err("Unexpected subscription message".into()),
        }
    }
}

pub(crate) struct Packet {
    pub(crate) binding: Option<RowBinding>,
    seq: u64,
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

/// Keeps the order of placements, removals and partial field updates on the wire.
fn edits(address: &Address, changes: &Changes<Field>) -> Result<Vec<Json>> {
    let mut edits = Vec::new();
    for ((view, slot), changes) in changes {
        for change in changes {
            let (id, mut item) = match change {
                Edit::Existence(_) => continue,
                Edit::Remove(id) => (id, json!({"op":"remove"})),
                Edit::Place { id, at } => (id, json!({"op":"place","at":at})),
                Edit::Update { id, fields, .. } => {
                    let mut decoded = serde_json::Map::new();
                    let mut removed = Vec::new();
                    for (key, field) in fields {
                        if let Some(field) = field {
                            let value = field
                                .value
                                .as_ref()
                                .map(|v| values::output(v, address))
                                .transpose()?
                                .unwrap_or_default();
                            decoded.insert(key.to_string(), value);
                        } else {
                            removed.push(key);
                        }
                    }
                    (
                        id,
                        json!({"op":"update","fields":decoded,"removed":removed}),
                    )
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
    bytes: &[u8],
    delta: bool,
    positions: commonfabric_core_protocol::protocol::Positions,
    generation: Option<u64>,
    dictionaries: &Dictionaries,
) -> Result<Delivery> {
    let changes = decode_projection(bytes, delta).ok_or("Invalid view projection")?;
    let mut seen = BTreeSet::new();
    let rows = released_rows(bytes, delta)
        .ok_or("Invalid row projection")?
        .into_iter()
        .filter(|id| seen.insert(*id))
        .map(|id| Ok(at(address, Entity::Row(id), vec![])?.to_string()))
        .collect::<Result<Vec<_>>>()?;
    let json = json!({
        "status": if delta { "delta" } else { "first" },
        "sub_id": sub_id,
        "address": address.to_string(), "position": positions.space,
        "user_position": positions.user, "generation": generation, "rows": rows,
        "edits": edits(address, &changes)?,
        "projection": hex::encode(bytes), "identifiers": hex::encode(&dictionaries.identifiers),
        "labels": hex::encode(&dictionaries.labels)
    });
    Ok(Delivery { json, changes })
}
