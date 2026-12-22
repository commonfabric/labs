//! One ordered inbox feeds the native core for all rendered mounts on a lease.

use super::*;
#[cfg(any(feature = "engine", test))]
use crate::LabeledOutcome;
use crate::{Address, Read, at, space};
use commonfabric_core_ir::plan::PlanHash;
use commonfabric_core_protocol::{
    describe::matches_first,
    protocol::{
        EventMessage, EventOutcome, Outcome, ReadOptions, Reason, ReasonClass, RefusalMessage,
        SubscribeMessage, ViewWindow,
    },
};

/// A verified delivery in core order. Signed evidence uses the original wire sequence.
pub struct EngineDelivery {
    // A dequeued first owns its ordinal, even when the application drops
    // the subscription before feeding the message to the core.
    #[cfg(all(feature = "engine", feature = "replica"))]
    _held: Option<Arc<()>>,
    pub wire_seq: u64,
    pub bytes: Vec<u8>,
}

/// Receives all rendered changes once, even for a commit that also updates row clients.
pub struct EngineStream {
    routes: Arc<Routes>,
    rx: mpsc::Receiver<ServerMessage>,
    ordinal: u64,
}

/// Owns a subscription until explicit unmount or drop. The host releases the
/// corresponding local core mounts when it retires this handle.
pub struct EngineMount {
    id: u32,
    space: Id,
    plan: Id,
    #[cfg(any(feature = "engine", test))]
    address: Address,
    // One gesture at a time may occupy the signing slot. Acquire in
    // input order before checking the mount, including for reviewed input.
    #[cfg(any(feature = "engine", test))]
    pub(crate) submission: tokio::sync::Mutex<()>,
    #[cfg(all(feature = "engine", feature = "replica"))]
    held: bool,
    inbox: Inbox,
}

impl EngineMount {
    pub fn id(&self) -> u32 {
        self.id
    }

    pub fn space(&self) -> Id {
        self.space
    }

    /// The plan that the instance ran when this view was requested.
    pub fn plan(&self) -> Id {
        self.plan
    }

    /// Why the server ended this view, if it did. A view that arrives from
    /// another plan counts as refused. Mount it again to see the new plan.
    pub fn refusal(&self) -> Option<Refusal> {
        let state = self.inbox.routes.state.lock().unwrap();
        let mounts = &state.engine.as_ref()?.mounts;
        mounts.get(&self.id)?.refusal
    }

    /// Waits until the unsubscribe has left the host.
    pub async fn unmount(mut self) -> ClientResult<()> {
        self.inbox
            .unsubscribe()
            .await
            .map_err(ClientError::classify)
    }
}

pub(super) struct Mount {
    #[cfg(all(feature = "engine", feature = "replica"))]
    held: Option<Arc<()>>,
    space: Id,
    instance: Id,
    plan: PlanHash,
    view: u32,
    session: Option<Id>,
    signing: Option<Id>,
    refusal: Option<Refusal>,
}

pub(super) struct Queue {
    principal: Vec<u8>,
    sender: Option<mpsc::Sender<ServerMessage>>,
    mounts: BTreeMap<u32, Mount>,
}

fn gesture_mount(id: &[u8]) -> Option<u32> {
    let id: &[u8; 40] = id.try_into().ok()?;
    u32::from_le_bytes(id[36..].try_into().ok()?).checked_add(1)
}

impl Queue {
    fn owns(&self, id: &[u8]) -> bool {
        gesture_mount(id)
            .and_then(|sub| self.mounts.get(&sub))
            .and_then(|pin| pin.session)
            .is_some_and(|session| id[..32] == session)
    }

    fn invalidate(&mut self) {
        self.sender = None;
        self.mounts.clear();
    }

    fn push(&mut self, message: ServerMessage) {
        if let Some(tx) = &self.sender
            && tx.try_send(message).is_err()
        {
            // A missing delta invalidates every paint on the shared core.
            self.invalidate();
        }
    }

    pub(super) fn register(&mut self, id: u32, mount: Mount) -> Result<()> {
        if self.sender.as_ref().is_none_or(|tx| tx.is_closed()) {
            return Err(disconnected().into());
        }
        self.mounts.insert(id, mount);
        Ok(())
    }

    pub(super) fn remove(&mut self, id: u32) {
        self.mounts.remove(&id);
    }

    pub(super) fn deliver(&mut self, message: &ServerMessage) -> bool {
        let id = match &message {
            ServerMessage::First(m) => m.sub_id,
            ServerMessage::Stream(m) => m.sub_id,
            ServerMessage::Refusal(m) => m.sub_id,
            ServerMessage::Frame(_) => unreachable!(),
        };
        let Some(pin) = self.mounts.get_mut(&id) else {
            return false;
        };
        let message = match message.clone() {
            ServerMessage::First(m) => {
                let metadata = &m.dictionaries.identifiers;
                let mut reader = Reader::payload(metadata);
                pin.signing = None;
                pin.session = None;
                if m.request_id == id
                    && matches_first(metadata, &pin.space, &pin.instance, pin.plan, pin.view)
                    && reader.u32().ok() == Some(32)
                    && let Ok(session) = reader.fixed()
                    && reader.text_bytes().ok() == Some(self.principal.as_slice())
                {
                    pin.session = Some(session);
                    pin.refusal = None;
                    ServerMessage::First(m)
                } else {
                    pin.refusal = Some(Refusal::Refused);
                    ServerMessage::Refusal(RefusalMessage {
                        seq: m.seq,
                        sub_id: id,
                        request_id: id,
                        reason: Refusal::Refused,
                    })
                }
            }
            ServerMessage::Refusal(mut m) => {
                pin.signing = None;
                pin.session = None;
                if matches!(m.reason, Refusal::Limit { .. }) {
                    m.reason = Refusal::Refused;
                }
                pin.refusal = Some(m.reason);
                ServerMessage::Refusal(m)
            }
            other => other,
        };
        self.push(message);
        true
    }

    pub(super) fn frame(&mut self, frame: &FrameMessage) {
        if self.mounts.is_empty() {
            return;
        }
        let deltas: Vec<_> = frame
            .deltas
            .iter()
            .filter(|d| {
                self.mounts
                    .get(&d.sub_id)
                    .is_some_and(|p| p.session.is_some())
            })
            .cloned()
            .collect();
        let replies: Vec<_> = frame
            .replies
            .iter()
            .filter(|item| self.owns(&item.client_event_id))
            .cloned()
            .collect();
        if deltas.is_empty() && replies.is_empty() {
            return;
        }
        // The policy dictionary can be shared across deltas. An outcome
        // without a surviving rendered delta needs no dictionary.
        let dictionaries = if deltas.is_empty() {
            Default::default()
        } else {
            frame.dictionaries.clone()
        };
        self.push(ServerMessage::Frame(FrameMessage {
            seq: frame.seq,
            dictionaries,
            deltas,
            replies,
            ..Default::default()
        }));
    }

    pub(super) fn failed(&mut self, seq: u64, event: &[u8]) {
        if event.len() == 40 {
            self.frame(&FrameMessage {
                seq,
                replies: vec![EventOutcome {
                    client_event_id: event.to_vec(),
                    kind: Outcome::Rejected {
                        reason: Reason::new(ReasonClass::Invalid),
                    },
                }],
                ..Default::default()
            });
        }
    }
}

impl Drop for EngineStream {
    fn drop(&mut self) {
        if let Some(queue) = self.routes.state.lock().unwrap().engine.as_mut() {
            queue.invalidate();
        }
    }
}

impl EngineStream {
    /// Stamps only deliveries consumed by the core. Descriptions and row
    /// reads advance the session sequence independently of this ordinal.
    pub async fn next(&mut self) -> ClientResult<EngineDelivery> {
        loop {
            let message = self.rx.recv().await;
            let state = self.routes.state.lock().unwrap();
            let Some(queue) = &state.engine else {
                return Err(ClientError::Unreachable("Engine session ended".into()));
            };
            let Some(mut message) = message.filter(|_| queue.sender.is_some()) else {
                return Err(ClientError::Protocol(
                    "Engine delivery queue overflow".into(),
                ));
            };
            let active = |id| queue.mounts.contains_key(&id);
            #[cfg(all(feature = "engine", feature = "replica"))]
            let held = match &message {
                ServerMessage::First(m) => {
                    queue.mounts.get(&m.sub_id).and_then(|pin| pin.held.clone())
                }
                _ => None,
            };
            let seq = match &mut message {
                ServerMessage::First(m) if active(m.sub_id) => &mut m.seq,
                ServerMessage::Stream(m) if active(m.sub_id) => &mut m.seq,
                ServerMessage::Refusal(m) if active(m.sub_id) => &mut m.seq,
                ServerMessage::Frame(m) => {
                    m.deltas.retain(|d| active(d.sub_id));
                    // Ownership was checked on arrival. A later refusal can
                    // retire the pin while a prior receipt is still queued.
                    m.replies
                        .retain(|item| gesture_mount(&item.client_event_id).is_some_and(active));
                    if m.deltas.is_empty() {
                        if m.replies.is_empty() {
                            continue;
                        }
                        m.dictionaries = Default::default();
                    }
                    &mut m.seq
                }
                _ => continue,
            };
            drop(state);
            let ordinal = self
                .ordinal
                .checked_add(1)
                .ok_or_else(|| ClientError::Protocol("Core ordinal exhausted".into()))?;
            let wire_seq = std::mem::replace(seq, ordinal);
            let bytes = message
                .encode()
                .map_err(|e| ClientError::Protocol(e.to_string()))?;
            self.ordinal = ordinal;
            return Ok(EngineDelivery {
                #[cfg(all(feature = "engine", feature = "replica"))]
                _held: held,
                wire_seq,
                bytes,
            });
        }
    }
}

impl Client {
    /// Takes the single engine inbox before mounting any rendered views.
    pub fn engine_deliveries(&self) -> ClientResult<EngineStream> {
        let mut state = self.routes.state.lock().unwrap();
        if state.closed {
            return Err(ClientError::Unreachable("Session ended".into()));
        }
        if !self.config.engine || state.engine.is_some() {
            return Err(ClientError::Usage(
                "Expected an engine lease without an inbox".into(),
            ));
        }
        let (tx, rx) = mpsc::channel(32);
        state.engine = Some(Queue {
            principal: self
                .principal()
                .as_str()
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect(),
            sender: Some(tx),
            mounts: BTreeMap::new(),
        });
        Ok(EngineStream {
            routes: self.routes.clone(),
            rx,
            ordinal: 0,
        })
    }

    /// Resolves an instance or its UI export and pins the mount to its plan.
    pub async fn mount_view(&self, address: &Address, read: Read) -> ClientResult<EngineMount> {
        self.mount_inner(address, read, |_, _| std::future::ready((Vec::new(), None)))
            .await
            .map_err(ClientError::classify)
    }

    /// Attach a rendered subscription to the core which will receive its
    /// deliveries. Only claim the live root and its installed static imports.
    #[cfg(all(feature = "engine", feature = "replica"))]
    pub async fn mount_with_core(
        &self,
        address: &Address,
        read: Read,
        core: &std::cell::RefCell<commonfabric_core_abi::Core>,
        cache_wait: std::time::Duration,
    ) -> ClientResult<EngineMount> {
        self.mount_inner(address, read, |id, root| async move {
            let owner = Arc::new(());
            if let Some(held) = core.borrow().native_held(root) {
                return (held, Some(owner));
            }
            if let Some(store) = self.archive_store()
                && let Some(verified) = store.verified_archive(root, cache_wait).await
                && !store.locally_retired()
                && let Some(held) = core.borrow_mut().native_stage(id, root, verified, &owner)
            {
                return (held, Some(owner));
            }
            (Vec::new(), None)
        })
        .await
        .map_err(ClientError::classify)
    }

    #[cfg(all(feature = "engine", feature = "replica"))]
    fn archive_store(&self) -> Option<crate::Replica> {
        let state = self.routes.state.lock().unwrap();
        if state.closed {
            return None;
        }
        Some(state.replica.as_ref()?.store.clone())
    }

    /// Call once after the first paint to remember the verified executable.
    #[cfg(all(feature = "engine", feature = "replica"))]
    pub fn remember_plan(&self, mount: &EngineMount, core: &commonfabric_core_abi::Core) {
        if !mount.held
            && let Some(store) = self.archive_store()
        {
            store.archive_mount(self, mount, core);
        }
    }

    async fn mount_inner<F: std::future::Future<Output = (Vec<Id>, Option<Arc<()>>)>>(
        &self,
        address: &Address,
        read: Read,
        held: impl FnOnce(u32, Id) -> F,
    ) -> Result<EngineMount> {
        if !self.config.engine || read.projection.is_some() {
            return Err(usage("Rendered mounts require an engine and the full view").into());
        }
        let export = if address.tokens().is_empty() {
            at(
                address,
                address.entity().ok_or("Expected an instance")?.clone(),
                vec!["[UI]".into()],
            )?
        } else {
            address.clone()
        };
        let t = self.target(&export, false).await?;
        if t.export.name != "[UI]" {
            return Err(usage("Expected the UI export").into());
        }
        // A host that names no window shows the whole view, up to the
        // number of rows that the session allows.
        let count = read.count.unwrap_or(self.limits.window);
        if count == 0 || count > self.limits.window {
            return Err(usage("Window outside session limits").into());
        }
        let space = space(&t.address)?;
        let id = self.request_id()?;
        let (held_plan_hashes, mut owner) = held(id, t.description.plan_hash.0).await;
        let mut request = SubscribeMessage {
            sub_id: id,
            request_id: id,
            space: space.to_vec(),
            instance: t.instance.to_vec(),
            view: t.export.id,
            parameters: read.parameters,
            window: ViewWindow {
                cursor: read.after.map(Vec::from).unwrap_or_default(),
                count,
            },
            held_plan_hashes,
            positions: None,
            include_changes: false,
        };
        let bytes = self.encode_mount(&mut request)?;
        if request.held_plan_hashes.is_empty() {
            owner.take();
        }
        let pin = Mount {
            #[cfg(all(feature = "engine", feature = "replica"))]
            held: owner.clone(),
            space,
            instance: t.instance,
            plan: t.description.plan_hash,
            view: t.export.id,
            session: None,
            signing: None,
            refusal: None,
        };
        let inbox = self
            .start_routed(Key::Request(id), bytes, true, super::Route::Mount(pin))
            .await?;
        Ok(EngineMount {
            id,
            space,
            plan: t.description.plan_hash.0,
            #[cfg(any(feature = "engine", test))]
            address: t.address,
            #[cfg(any(feature = "engine", test))]
            submission: tokio::sync::Mutex::new(()),
            #[cfg(all(feature = "engine", feature = "replica"))]
            held: owner.is_some(),
            inbox,
        })
    }

    pub(in crate::session) fn encode_mount(
        &self,
        request: &mut SubscribeMessage,
    ) -> Result<Vec<u8>> {
        // A cache hint must not turn a valid subscription into an oversized
        // request. Include the session routing suffix in the size check.
        let mut encoded = request.encode_scoped(&ReadOptions::default(), self.branch);
        if !request.held_plan_hashes.is_empty()
            && !encoded
                .as_ref()
                .is_ok_and(|b| self.command(b.clone()).is_ok())
        {
            request.held_plan_hashes.clear();

            encoded = request.encode_scoped(&ReadOptions::default(), self.branch);
        }
        Ok(encoded?)
    }

    /// The journal is storage, not authority to sign an arbitrary event.
    /// Recheck the whole gesture and its mount at the point of signing.
    pub(crate) fn check_gesture(&self, event: &EventMessage) -> Result<u32> {
        let id = gesture_mount(&event.client_event_id).ok_or("Invalid gesture ID")?;
        let digest = event_digest(event)?;
        let state = self.routes.state.lock().unwrap();
        let pin = state
            .engine
            .as_ref()
            .and_then(|q| q.mounts.get(&id))
            .ok_or("Retired mount")?;
        if pin.signing != Some(digest) || pin.session.is_none() {
            return Err(usage("Expected a current mounted gesture").into());
        }
        Ok(id)
    }

    /// Recheck a guest asset request on both sides of the HTTP fetch.
    #[cfg(feature = "engine")]
    pub(crate) fn check_guest_mount(&self, mount: &EngineMount, plan: Id) -> Result<()> {
        let state = self.routes.state.lock().unwrap();
        if state.closed
            || !Arc::ptr_eq(&self.routes, &mount.inbox.routes)
            || !state
                .engine
                .as_ref()
                .and_then(|queue| queue.mounts.get(&mount.id))
                .is_some_and(|pin| {
                    pin.session.is_some() && pin.plan.0 == plan && pin.space == mount.space
                })
        {
            return Err(usage("Expected a guest asset on a confirmed mount").into());
        }
        Ok(())
    }

    /// Verifies the core's immutable input for either preview or submission.
    /// The target of a projected control can differ from its mounted root.
    #[cfg(feature = "engine")]
    pub fn check_mounted_event(
        &self,
        mount: &EngineMount,
        proof: &commonfabric_core_abi::MountedEvent,
    ) -> Result<EventMessage> {
        if proof.subscription() != mount.id {
            return Err(usage("Gesture belongs to another mount").into());
        }
        self.bound_event(mount, proof.root(), proof.bytes())
    }

    #[cfg(any(feature = "engine", test))]
    fn bound_event(
        &self,
        mount: &EngineMount,
        root: (Id, PlanHash),
        bytes: &[u8],
    ) -> Result<EventMessage> {
        let (ClientMessage::Event(event), _, None) = ClientMessage::decode_scoped(bytes)? else {
            return Err(usage("Expected an engine event").into());
        };
        if !Arc::ptr_eq(&self.routes, &mount.inbox.routes)
            || event.evidence.is_some()
            || gesture_mount(&event.client_event_id) != Some(mount.id)
        {
            return Err(usage("Expected a gesture on this lease").into());
        }
        let state = self.routes.state.lock().unwrap();
        let pin = state
            .engine
            .as_ref()
            .and_then(|q| q.mounts.get(&mount.id))
            .ok_or("Retired mount")?;
        if (pin.instance, pin.plan) != root
            || event.space != pin.space
            || pin
                .session
                .is_none_or(|session| event.client_event_id[..32] != session)
        {
            return Err(usage("Gesture outside the confirmed mount").into());
        }
        Ok(event)
    }

    /// An ordinary submission requires an event from the mounted core.
    #[cfg(feature = "engine")]
    pub async fn submit_gesture(
        &mut self,
        mount: &EngineMount,
        proof: &commonfabric_core_abi::MountedEvent,
    ) -> Result<LabeledOutcome> {
        if proof.is_preview() || proof.review().is_some() {
            return Err(usage("Expected an ordinary gesture").into());
        }
        let _turn = mount.submission.lock().await;
        let event = self.check_mounted_event(mount, proof)?;
        self.submit_bound(mount, event).await
    }

    #[cfg(test)]
    pub(crate) async fn submit_fixture(
        &mut self,
        mount: &EngineMount,
        bytes: &[u8],
    ) -> Result<LabeledOutcome> {
        let ClientMessage::Event(event) = ClientMessage::decode(bytes)? else {
            return Err("Expected a test event".into());
        };
        let root = (
            event.instance.as_slice().try_into()?,
            PlanHash(event.plan.ok_or("Missing plan")?),
        );
        let _turn = mount.submission.lock().await;
        let event = self.bound_event(mount, root, bytes)?;
        self.submit_bound(mount, event).await
    }

    #[cfg(any(feature = "engine", test))]
    pub(crate) async fn submit_bound(
        &mut self,
        mount: &EngineMount,
        event: EventMessage,
    ) -> Result<LabeledOutcome> {
        let digest = event_digest(&event)?;
        {
            let mut state = self.routes.state.lock().unwrap();
            let pin = state
                .engine
                .as_mut()
                .and_then(|q| q.mounts.get_mut(&mount.id))
                .ok_or("Retired mount")?;
            if pin
                .session
                .is_none_or(|session| event.client_event_id[..32] != session)
            {
                return Err(usage("Gesture session changed").into());
            }
            if pin.signing.is_some() {
                return Err(usage("A gesture is already pending on this mount").into());
            }
            pin.signing = Some(digest);
        }
        let _pending = Pending(mount);
        let id = commonfabric_core_identity::sha256(&event.client_event_id);
        // A child control journals the target the core selected, while
        // the signed gesture stays pinned to its own parent subscription.
        let target = at(
            &mount.address,
            crate::Entity::Row(event.instance.as_slice().try_into()?),
            vec!["[UI]".into()],
        )?;
        let bytes = ClientMessage::Event(event).encode_scoped(self.branch)?;
        // A retry after a wait could outlive the mount that authorized this input.
        self.submit_once(id, &target, "[UI]", (Json::Null, vec![]), bytes, false)
            .await
    }
}

fn event_digest(event: &EventMessage) -> Result<Id> {
    Ok(commonfabric_core_identity::sha256(
        &ClientMessage::Event(event.clone()).encode()?,
    ))
}

// Cancellation must also close the signing window.
#[cfg(any(feature = "engine", test))]
struct Pending<'a>(&'a EngineMount);

#[cfg(any(feature = "engine", test))]
impl Drop for Pending<'_> {
    fn drop(&mut self) {
        let mut state = self.0.inbox.routes.state.lock().unwrap();
        if let Some(pin) = state
            .engine
            .as_mut()
            .and_then(|q| q.mounts.get_mut(&self.0.id))
        {
            pin.signing = None;
        }
    }
}
