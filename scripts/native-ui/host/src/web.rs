//! The application chooses the root. Page messages name only a current
//! paint, a local node and its input. They cannot supply a wire event.
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use commonfabric_core_abi::{Core, MountedEvent};
use commonfabric_core_client::{EngineMount, EngineStream};
use commonfabric_core_client::{RenderReceipts, StoredLease};
use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::watch;
use tokio::time::{Instant, MissedTickBehavior};

// A queued packet belongs to exactly one live lease. Dropping the page
// also retires its buffered paints, prompts and guest files.
type Packet = (std::sync::Weak<()>, J, Option<(Replica, StoredLease)>);

pub(super) struct Messages {
    input: Option<channel::Receiver<Packet>>,
    end: Option<EndSignal>,
}

#[derive(Clone)]
struct Publisher {
    channel: channel::Sender<Packet>,
    lease: Arc<()>,
}

fn messages(end: Option<EndSignal>) -> (Publisher, Messages) {
    let (channel, receiver) = channel::channel(4);
    (
        Publisher {
            channel,
            lease: Arc::new(()),
        },
        Messages {
            input: Some(receiver),
            end,
        },
    )
}

impl Publisher {
    fn try_send(&self, value: J) -> Result<()> {
        self.channel
            .try_send((Arc::downgrade(&self.lease), value, None))?;
        Ok(())
    }

    fn reset(&mut self) -> Result<()> {
        self.lease = Arc::new(());
        self.try_send(json!({"kind":"reset"}))
    }
}

impl Messages {
    pub(super) fn blocking_recv(&mut self) -> Option<J> {
        loop {
            let ended = || self.end.as_ref().is_some_and(|s| s.borrow().is_some());
            let pending = if ended() {
                None
            } else {
                self.input.as_mut()?.blocking_recv()
            };
            let valid = pending.as_ref().is_some_and(|(lease, _, held)| {
                lease.upgrade().is_some()
                    && held
                        .as_ref()
                        .is_none_or(|(store, version)| version.is_current(store))
            });
            // Dropping the receiver fences even a send reserved before
            // sign-out. The terminal reset needs no space in the queue.
            if ended() {
                self.input.take()?;
                return Some(json!({"kind":"reset"}));
            }
            let (_, value, _) = pending?;
            if valid {
                return Some(value);
            }
        }
    }
}

pub struct WebView {
    pub(super) _session: Session,
    pub(super) frames: Messages,
    pub(super) events: channel::Sender<J>,
    pub(super) stop: oneshot::Sender<()>,
}

impl Iterator for WebView {
    type Item = J;

    fn next(&mut self) -> Option<J> {
        self.frames.blocking_recv()
    }
}

impl WebView {
    pub fn report(&self, input: J) -> io::Result<()> {
        self._session.ensure_open()?;
        if !report(&input) {
            return Err(io::Error::other("Unknown page message"));
        }
        self.events
            .try_send(input)
            .map_err(|_| io::Error::other("Unavailable page"))
    }
}

pub(super) fn report(input: &J) -> bool {
    matches!(
        input["kind"].as_str(),
        Some("ready" | "visibility" | "gesture" | "applied" | "review" | "error" | "asset")
    )
}

impl Session {
    /// True only for an unexpired, public plain-text copy in this reader's store.
    pub fn has_stored_web(&self, address: &str) -> io::Result<bool> {
        let Some(replica) = &self.replica else {
            return Ok(false);
        };
        let address =
            parse_lenient(address, None).map_err(|_| io::Error::other("Invalid web address"))?;
        Ok(replica
            .store
            .passive_text(&address)
            .map_err(io::Error::other)?
            .is_some())
    }

    pub fn web(&self, address: &str) -> io::Result<WebView> {
        self.ensure_open()?;
        let address =
            parse_lenient(address, None).map_err(|_| io::Error::other("Invalid web address"))?;
        let (output, frames) = messages(self.end_signal());
        let (events, input) = channel::channel(32);
        let (stop, exit) = oneshot::channel();
        self.web
            .try_send(Page {
                replica: self.replica.as_ref().map(|r| r.store.clone()),
                address,
                input,
                output,
                exit,
            })
            .map_err(|_| io::Error::other("Session unavailable"))?;
        Ok(WebView {
            _session: self.clone(),
            frames,
            events,
            stop,
        })
    }
}

pub(super) struct Page {
    replica: Option<Replica>,
    address: Address,
    input: channel::Receiver<J>,
    output: Publisher,
    exit: oneshot::Receiver<()>,
}

#[derive(Clone, Default)]
pub(super) struct Engine {
    core: Rc<RefCell<Core>>,
    receipts: Rc<RefCell<RenderReceipts>>,
    dirty: watch::Sender<()>,
}

impl Engine {
    pub(super) async fn deliveries(&self, mut stream: EngineStream) -> Result<()> {
        loop {
            let entry = stream.next().await?;
            self.receipts.borrow_mut().delivered(&entry)?;
            self.core
                .borrow_mut()
                .native_deliver(&entry.bytes)
                .map_err(|_| "Engine delivery rejected")?;
            self.dirty.send_replace(());
        }
    }
}

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(f64::NAN, |d| d.as_millis() as f64)
}

struct Prompt {
    id: u64,
    receipt: u64,
    bytes: Vec<u8>,
    preview: MountedEvent,
    opened: Instant,
}

impl Mount {
    fn cancel(&self, id: u64) -> Result<()> {
        self.output
            .try_send(json!({"kind":"cancelled","seq":self.seq,"id":id}))?;
        Ok(())
    }

    fn prompt(&mut self, client: &Client, event: &J) -> Result<Option<Prompt>> {
        let id = event["id"].as_u64().ok_or("Missing review identifier")?;
        let bytes = STANDARD.decode(event["data"].as_str().ok_or("Missing gesture")?)?;
        // Bring time-sensitive labels up to date before reading the displayed
        // terms. If this paints, the previous control is no longer current.
        let paint_time = now();
        self.tick(paint_time)?;
        if self.awaiting {
            return Ok(None);
        }
        let Ok((_, Some(preview))) =
            self.engine
                .core
                .borrow_mut()
                .native_preview(self.mount.id(), paint_time, &bytes)
        else {
            self.cancel(id)?;
            return Ok(None);
        };
        client.check_mounted_event(&self.mount, &preview)?;
        let receipt = self
            .engine
            .receipts
            .borrow()
            .receipt(&preview)
            .ok_or("No confirmed review")?;
        let terms = preview.review().ok_or("Missing disclosure")?;
        let owner = if terms.view == terms.root_view {
            J::Null
        } else {
            json!(hex::encode(terms.owner))
        };
        if event["handler"] != terms.handler
            || event["node"] != terms.node
            || event["view"] != terms.view
            || event["windowId"] != terms.window_id
            || event["owningRow"] != owner
        {
            self.cancel(id)?;
            return Ok(None);
        }
        let mut lines = vec![format!("UI {:?}\nAction {:?}", terms.surface, terms.action)];
        for (name, (value, _, _)) in &terms.disclosed {
            lines.push(format!("{name:?} = {value:?}"));
        }
        for (name, value) in &terms.inputs {
            lines.push(format!("{name:?} = {value:?}"));
        }
        self.output
            .try_send(json!({"kind":"confirm","seq":self.seq,"id":id,"text":lines.join("\n")}))?;
        Ok(Some(Prompt {
            id,
            receipt,
            bytes,
            preview,
            opened: Instant::now(),
        }))
    }

    fn approve(&mut self, prompt: Prompt, activated: u64) -> Result<Option<Submission>> {
        if prompt.opened.elapsed() >= Duration::from_secs(60)
            || self.engine.receipts.borrow().receipt(&prompt.preview) != Some(prompt.receipt)
        {
            return Ok(None);
        }
        let paint_time = now();
        self.tick(paint_time)?;
        if self.awaiting {
            return Ok(None);
        }
        let (batch, proof) = self
            .engine
            .core
            .borrow_mut()
            .native_confirmed(
                self.mount.id(),
                paint_time,
                activated,
                &prompt.bytes,
                &prompt.preview,
            )
            .map_err(|_| "Stale reviewed control")?;
        let proof = proof.ok_or("Missing reviewed event")?;
        if proof.review() != prompt.preview.review() {
            return Err("Review changed".into());
        }
        self.publish(batch)?;
        self.engine.dirty.send_replace(());
        Ok(Some(Submission {
            event: proof,
            approved: Some((prompt.preview, prompt.receipt)),
        }))
    }
}

// A mount has one bounded writer. Submissions leave in the same order the
// core predicted them, even when the page closes before settlement.
struct Submission {
    event: MountedEvent,
    approved: Option<(MountedEvent, u64)>,
}

async fn submit(
    mut client: Client,
    mount: Rc<MountedLease>,
    mut inputs: channel::Receiver<Submission>,
) -> Result<()> {
    while let Some(Submission { event, approved }) = inputs.recv().await {
        if let Some((preview, receipt)) = approved {
            client
                .submit_confirmed(&mount, &preview, &event, receipt)
                .await?;
        } else {
            client.submit_gesture(&mount, &event).await?;
        }
    }
    Ok(())
}

struct Mount {
    engine: Engine,
    mount: Rc<MountedLease>,
    seq: u64,
    revision: Option<u64>,
    visible: bool,
    awaiting: bool,
    // Pair a page-local display number with the event that the core chose.
    displays: Vec<(u64, Vec<u8>)>,
    output: Publisher,
}

// A submission may outlive the view that issued it. Its delivery must
// remain routable until both the UI and the writer release the mount.
struct MountedLease {
    engine: Engine,
    mount: EngineMount,
}

impl std::ops::Deref for MountedLease {
    type Target = EngineMount;
    fn deref(&self) -> &EngineMount {
        &self.mount
    }
}

impl Drop for MountedLease {
    fn drop(&mut self) {
        self.engine.receipts.borrow_mut().retire(self.mount.id());
        self.engine.core.borrow_mut().native_retire(self.mount.id());
        self.engine.dirty.send_replace(());
    }
}

// A stored page uses a private publisher generation. Retire it on expiry,
// revocation or connection before the live page can receive any activation.
async fn offline(
    address: &Address,
    store: &Replica,
    lease: &mut Lease,
    output: &mut Publisher,
    input: &mut channel::Receiver<J>,
) -> Result<()> {
    let source = store.clone();
    let key = address.clone();
    let load = super::while_offline(lease, async move {
        tokio::task::spawn_blocking(move || source.passive_text(&key)).await?
    });
    let Ok(Some((text, version))) = load.await else {
        return Ok(());
    };
    let mut announced = false;
    // Visibility updates can continue while disconnected. Drain them and
    // discard any late acknowledgments or gestures from the previous mount.
    let expires = data::expired(store, &version);
    tokio::pin!(expires);
    loop {
        tokio::select! {
            biased;
            _ = lease.changed() => break,
            _ = &mut expires => break,
            event = input.recv() => {
                let event = event.ok_or("Page closed")?;
                if event["kind"] == "error" { return Err("Page closed".into()); }
                if announced || event["kind"] != "ready" {continue;}
                announced = true;
                // The receiver rechecks the exact record in its blocking read.
                if lease.borrow().is_some() || version.expires_ms() <= data::now_ms() {
                    break;
                }
                output.channel.try_send((
                    Arc::downgrade(&output.lease),
                    json!({"kind":"stored", "text":text, "expires":version.expires_ms()}),
                    Some((store.clone(), version.clone())),
                ))?;
            }
        }
    }
    if !announced {
        return Ok(());
    }
    while input.try_recv().is_ok() {}
    output.reset()
}

// Do not accumulate visibility messages while a lease is unavailable. Only
// the latest visibility belongs to this page, never an activation.
async fn handshake(lease: &mut Lease, input: &mut channel::Receiver<J>) -> Result<(Live, bool)> {
    let mut visible = None;
    let connected = ready(lease);
    tokio::pin!(connected);
    loop {
        tokio::select! {
            biased;
            live = &mut connected, if visible.is_some() => {
                return Ok((live?, visible.ok_or("Missing visibility")?));
            }
            event = input.recv() => {
                let event = event.ok_or("Page closed")?;
                if event["kind"] == "error" { return Err("Page closed".into()); }
                if event["kind"] == "ready" || visible.is_some() && event["kind"] == "visibility" {
                    visible = Some(event["visible"].as_bool().ok_or("Missing visibility")?);
                }
            }
        }
    }
}

impl Page {
    pub(super) async fn run(self, mut lease: Lease) {
        let Self {
            address,
            replica,
            mut input,
            mut output,
            exit,
        } = self;
        let run = async {
            loop {
                if let Some(store) = &replica
                    && lease.borrow_and_update().is_none()
                {
                    offline(&address, store, &mut lease, &mut output, &mut input).await?;
                }
                let (Live { client, engine, .. }, visible) =
                    handshake(&mut lease, &mut input).await?;
                let show = async {
                    let mount = Rc::new(MountedLease {
                        engine: engine.clone(),
                        mount: client
                            .mount_with_core(
                                &address,
                                Read::default(),
                                &engine.core,
                                Duration::from_millis(50),
                            )
                            .await?,
                    });
                    Mount {
                        engine,
                        mount,
                        seq: 0,
                        revision: None,
                        visible,
                        awaiting: false,
                        displays: Vec::new(),
                        output: output.clone(),
                    }
                    .run(client, &mut input, &address, replica.as_ref())
                    .await
                };
                tokio::select! {
                    biased;
                    _=lease.changed()=>(),
                    result=show=>{
                        if let Some(store)=&replica && let Err(error)=&result
                            && !Replica::transient_read(error.as_ref()) {
                            store.remove_passive(&address);
                        }
                        // A stale receipt needs a new mount and a new gesture.
                        // Drop the old prompt and queued input before handshaking.
                        if !matches!(&result, Err(error) if matches!(
                            error.downcast_ref::<ClientError>(),
                            Some(ClientError::Protocol(reason)) if reason == "StaleRender"
                        )) {
                            return result;
                        }
                    },
                }
                while input.try_recv().is_ok() {}
                output.reset()?;
            }
        };
        tokio::select! {
            biased;
            _=exit=>(),
            outcome = run => if let Err(error) = outcome
                && std::env::var_os("LAB_TRACE").is_some() {
                eprintln!("Page closed: {error}");
            }
        }
    }
}

// A writer may finish before the receipt reaches the core. End displays
// only when the core retires the event. A skipped capture also needs an
// answer so repeated no-op gestures cannot fill the page's capture map.
fn update_displays(
    active: &mut Vec<(u64, Vec<u8>)>,
    display: Option<u64>,
    event: Option<Vec<u8>>,
    pending: impl Fn(&[u8]) -> bool,
) -> (Option<u64>, Vec<u64>) {
    let mut ended = Vec::new();
    active.retain(|(number, id)| {
        if pending(id) {
            return true;
        }
        ended.push(*number);
        false
    });
    if let Some(number) = display
        && !active.iter().any(|(n, _)| *n == number)
    {
        if let Some(id) = event
            && active.len() < 32
            && pending(&id)
        {
            active.push((number, id));
            return (display, ended);
        }
        ended.push(number);
    }
    (None, ended)
}

impl Mount {
    fn publish(&mut self, bytes: Option<Vec<u8>>) -> Result<()> {
        self.paint(bytes, None, None)
    }

    fn paint(
        &mut self,
        bytes: Option<Vec<u8>>,
        display: Option<u64>,
        event: Option<Vec<u8>>,
    ) -> Result<()> {
        let core = self.engine.core.borrow();
        let (start, ended) = update_displays(&mut self.displays, display, event, |id| {
            core.native_pending(self.mount.id(), id)
        });
        if bytes.is_some() || start.is_some() || !ended.is_empty() {
            // Text previews don't replace a mount. Keep taps, prompts and
            // in-flight guest assets valid until an actual render changes it.
            let mut packet = if let Some(bytes) = bytes {
                self.seq += 1;
                self.awaiting = true;
                json!({"kind":"changes","seq":self.seq,"data":STANDARD.encode(bytes)})
            } else {
                json!({"kind":"display","seq":self.seq})
            };
            if let Some(display) = start {
                packet["start"] = json!(display);
            }
            if !ended.is_empty() {
                packet["ended"] = json!(ended);
            }
            self.output.try_send(packet)?;
        }
        Ok(())
    }

    fn tick(&mut self, time: f64) -> Result<()> {
        let batch = self
            .engine
            .core
            .borrow_mut()
            .native_tick(self.mount.id(), time)
            .map_err(|_| "Page rendering failed")?;
        self.revision = self.engine.receipts.borrow().sequence(self.mount.id());
        self.publish(batch)
    }

    async fn run(
        mut self,
        client: Client,
        input: &mut channel::Receiver<J>,
        address: &Address,
        replica: Option<&Replica>,
    ) -> Result<()> {
        let mut retention = tokio::task::JoinSet::new();
        let mut assets = tokio::task::JoinSet::new();
        let mut dirty = self.engine.dirty.subscribe();
        let mut prompt: Option<Prompt> = None;
        self.output.try_send(
            json!({"kind":"configure","features":["review"],"guests":guest::configuration()}),
        )?;
        let mut paint = true;
        let mut clock = tokio::time::interval(Duration::from_secs(1));
        clock.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let mut frame = Instant::now();
        let (send, events) = channel::channel(32);
        let mut writer =
            tokio::task::spawn_local(submit(client.clone(), self.mount.clone(), events));
        loop {
            tokio::select! {
                Some(result)=assets.join_next(), if !assets.is_empty()=>{
                    let (id,seq,revision,reply)=result?;
                    let current=self.engine.receipts.borrow().sequence(self.mount.id());
                    let valid=self.visible && seq==self.seq && current.is_some() && current==revision;
                    self.output.try_send(if valid {reply} else {json!({"kind":"result","id":id})})?;
                }
                outcome=&mut writer=>return outcome?,
                _=clock.tick()=>paint=true,
                _=dirty.changed()=>paint=true,
                _=tokio::time::sleep_until(frame),if paint && self.visible && !self.awaiting=>{
                    self.tick(now())?;
                    if self.awaiting && self.seq==1 {
                        client.remember_plan(&self.mount,&self.engine.core.borrow());
                    }
                    if self.awaiting && (self.seq == 1 || !retention.is_empty()) && let Some(store) = replica {
                        let layout = self.engine.core.borrow().native_passive(self.mount.id());
                        if let Some(layout) = layout {
                            if self.seq == 1 {
                                let client = client.clone();
                                let address = address.clone();
                                retention.spawn_local(async move {
                                    if let Err(error) = client.retain_passive(&address, layout).await
                                        && std::env::var_os("LAB_TRACE").is_some() {
                                        eprintln!("Passive view unavailable: {error}");
                                    }
                                });
                            }
                        } else {
                            retention.shutdown().await;
                            store.remove_passive(address);
                        }
                    }
                    if self.awaiting {prompt=None;}
                    paint=false;
                    frame=Instant::now()+Duration::from_millis(16);
                }
                event=input.recv()=>{
                    let Some(event)=event else{return Ok(())};
                    let current=self.seq!=0 && event["seq"].as_u64()==Some(self.seq);
                    match event["kind"].as_str(){
                        Some("visibility")=>{
                            if let Some(p)=prompt.take(){self.cancel(p.id)?;}
                            self.visible=event["visible"].as_bool().ok_or("Missing visibility")?;
                            paint=true;
                        }
                        Some("asset")=>{
                            let id=event["id"].as_u64().ok_or("Missing asset identifier")?;
                            let revision=self.revision;
                            if !current || !self.visible || assets.len()>=4 || revision.is_none()
                                || self.engine.receipts.borrow().sequence(self.mount.id())!=revision {
                                self.output.try_send(json!({"kind":"result","id":id}))?;
                                continue;
                            }
                            let seq=self.seq;
                            let client=client.clone();
                            let mount=self.mount.clone();
                            assets.spawn_local(async move {
                                let request=guest::asset(&client,&mount,&mount.engine.core,&event);
                                let reply=tokio::time::timeout(Duration::from_secs(5),request)
                                    .await.ok().and_then(Result::ok)
                                    .unwrap_or_else(||json!({"kind":"result","id":id}));
                                (id,seq,revision,reply)
                            });
                        }
                        Some("applied") if self.awaiting && current=>self.awaiting=false,
                        Some("review") if current && self.visible && !self.awaiting && prompt.is_none()=>{
                            prompt=self.prompt(&client,&event)?;
                        }
                        Some("decision") if current && self.visible && !self.awaiting=>{
                            if let Some(p)=prompt.take_if(|p|event["id"]==p.id){
                                self.cancel(p.id)?;
                                if event["confirmed"]==true
                                    && let Some(submission)=self.approve(p, client.gesture_time_ms())? {
                                    send.send(submission).await?;
                                }
                            }
                        }
                        Some("gesture") if current && self.visible && !self.awaiting && prompt.is_none()=>{
                            let display=event["display"].as_u64();
                            let bytes=STANDARD.decode(event["data"].as_str().ok_or("Missing input")?)?;
                            let (batch,event)=self.engine.core.borrow_mut().native_gesture(self.mount.id(),now(),&bytes)
                                .map_err(|_|"Input rejected")?;
                            if event.as_ref().is_some_and(|e|e.review().is_some()){
                                return Err("Reviewed action requires native confirmation".into());
                            }
                            self.engine.dirty.send_replace(());
                            let id=match (display, &event) {
                                (Some(_),Some(proof))=>Some(client.check_mounted_event(&self.mount,proof)?.client_event_id),
                                _=>None,
                            };
                            // The mounted core accepted this input. Publish its
                            // prediction before waiting for a writer slot.
                            let painted=self.paint(batch,display,id);
                            if let Some(event)=event {
                                send.send(Submission { event, approved: None }).await?;
                            }
                            // A full page inbox cannot cancel an accepted event.
                            painted?;
                        }
                        // A stale tap cannot apply to the replacement control.
                        Some("gesture"|"review"|"decision")=>(),
                        _=>return Err("Unexpected page report".into()),
                    }
                }
            }
        }
    }
}

#[test]
fn skipped_displays_release_captures_and_settlement_frees_a_slot_before_start() {
    let mut active: Vec<_> = (0..32).map(|n| (u64::from(n), vec![n])).collect();
    for n in 32..65 {
        assert_eq!(
            update_displays(&mut active, Some(n), Some(vec![99]), |_| true),
            (None, vec![n])
        );
    }
    assert_eq!(
        update_displays(&mut active, Some(65), Some(vec![99]), |id| id != [7]),
        (Some(65), vec![7])
    );
    assert_eq!(active.len(), 32);
    assert_eq!(
        update_displays(&mut active, Some(66), None, |id| id != [99]),
        (None, vec![65, 66])
    );
}

#[test]
fn a_reserved_send_cannot_publish_after_the_terminal_reset() {
    let (signal, ended) = watch::channel(None);
    let (output, mut page) = messages(Some(ended));
    let pending = output.channel.try_reserve().unwrap();
    output.try_send(json!({"kind":"changes"})).unwrap();
    signal.send_replace(Some(End::SignedOut));
    assert_eq!(page.blocking_recv(), Some(json!({"kind":"reset"})));
    pending.send((
        Arc::downgrade(&output.lease),
        json!({"kind":"confirm"}),
        None,
    ));
    assert_eq!(page.blocking_recv(), None);
}

#[test]
fn sign_out_resets_a_full_page_queue_once_after_shutdown() {
    let (signal, ended) = watch::channel(None);
    let (output, mut page) = messages(Some(ended));
    for _ in 0..4 {
        output.try_send(json!({"kind":"confirm"})).unwrap();
    }
    signal.send_replace(Some(End::SignedOut));
    drop(output);
    assert_eq!(page.blocking_recv(), Some(json!({"kind":"reset"})));
    assert_eq!(page.blocking_recv(), None);
}

#[test]
fn closing_a_page_retires_every_queued_message() {
    let (mut output, mut page) = messages(None);
    output.try_send(json!({"kind":"changes"})).unwrap();
    output.reset().unwrap();
    assert_eq!(page.blocking_recv(), Some(json!({"kind":"reset"})));
    output.try_send(json!({"kind":"confirm"})).unwrap();
    drop(output);
    assert_eq!(page.blocking_recv(), None);
}
