//! Keeps one stream's images current.
//!
//! The task follows the space's route, opens a stream to the server it names,
//! and watches what the cache wants there. An image that arrives is shown only
//! once a renewal has confirmed it, together with every other image on the
//! stream, so that one turn never sees two positions of the space.

use super::{
    super::imports,
    Reader, Route, Shared, Writer,
    images::{Arrived, LEASE, RENEW, Start, StreamKey},
};
use crate::{
    directory::{
        application::exports::export_name,
        remote::{Cut, ExportImage, ImageKey},
    },
    interconnect::{MAX_FRAME_BYTES, read_frame, write_frame},
};
use commonfabric_core_abi::peer::{
    EndReason, Framed, Image, Open, Pending, ReadRole, Reply, Request, ViewerEvidence, Watch,
    beyond_limit,
};
use commonfabric_core_exec::space_instance::Role;
use commonfabric_core_ir::plan::{PlanHash, decode_executable};
use commonfabric_core_store::log::RemoteBasisEntry;
use commonfabric_core_verify::InstalledPlan;
use futures_util::{StreamExt, stream::BoxStream};
use std::{
    collections::{BTreeMap, BTreeSet, btree_map::Entry},
    convert::Infallible,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::AsyncWriteExt,
    sync::{Notify, mpsc},
    time::{Instant, sleep_until},
};

/// The delay after a first failure. It doubles with each further one.
const FIRST_DELAY: Duration = Duration::from_millis(100);

/// The longest delay between two attempts.
const MAX_DELAY: Duration = Duration::from_secs(5);

/// The failures in a row after which the space counts as unreachable.
const UNREACHABLE_AFTER: u32 = 3;

/// Limits the plans one stream may send, imports included.
const MAX_PLANS: usize = 256;

/// A name that an image of an interface without exports is watched under,
/// since a watch names at least one.
const NO_EXPORT: &str = "$";

/// Why a stream was given up.
#[derive(Debug, PartialEq)]
enum End {
    /// Nobody reads its images any more.
    Unused,
    /// The viewer may read nothing there, or no longer.
    Refused,
    /// It may work at once: the route changed, or this end learned what was
    /// wrong.
    Again,
    /// The space has to be woken first.
    Parked,
    /// The transport or the other server failed, or the space is on its way.
    Failed,
}

enum Event {
    Rerouted,
    /// The cache wants something else of this stream.
    Woken,
    Due,
}

struct Link {
    shared: Arc<Shared>,
    name: StreamKey,
    wake: Arc<Notify>,
    routes: BoxStream<'static, Route>,
    route: Option<Route>,
    /// The newest epoch a server of the space has named, ahead of its route.
    epoch: u64,
    failures: u32,
}

/// Runs `start`'s stream until nobody reads its images.
pub(super) async fn run(shared: Arc<Shared>, start: Start) {
    let mut link = Link {
        routes: shared.connector.routes(start.stream.space),
        shared,
        name: start.stream,
        wake: start.wake,
        route: None,
        epoch: 0,
        failures: 0,
    };
    loop {
        let route = link.route.clone();
        let end = match route {
            None | Some(Route::Moving) => link.pause(None).await,
            // This looks like a space the viewer may not read (ADDR-15).
            Some(Route::Unknown) => End::Refused,
            Some(Route::Down) => {
                link.unreachable();
                link.pause(None).await
            }
            Some(Route::Parked) => End::Parked,
            Some(Route::Serving { server, epoch }) => {
                let epoch = epoch.max(link.epoch);
                link.serve(server, epoch).await
            }
        };
        let end = match end {
            End::Parked => link.rouse().await,
            End::Failed => link.recover().await,
            end => end,
        };
        match end {
            End::Unused => return,
            End::Refused => {
                let now = Instant::now();
                link.shared.cache().refuse_stream(&link.name, now);
                link.shared.changed(link.name.space);
                return;
            }
            End::Again | End::Parked | End::Failed => (),
        }
    }
}

impl Link {
    /// What to watch, or `None` once nobody reads it. The stream then no
    /// longer exists.
    fn wanted(&self) -> Option<super::images::Wanted> {
        let (viewer, authority) = self.name.viewer;
        let watched = self
            .shared
            .arrivals
            .get()
            .is_some_and(|arrivals| arrivals.watched(self.name.space, viewer, authority));
        let mut cache = self.shared.cache();
        cache.wanted(&self.name, watched, Instant::now())
    }

    /// Waits for another route, for the cache, or until `until`.
    async fn event(&mut self, until: Instant) -> Event {
        loop {
            tokio::select! {
                route = self.routes.next() => {
                    if route.is_none() {
                        self.routes = futures_util::stream::pending().boxed();
                    }
                    // A connector that has stopped reaches nothing.
                    let route = Some(route.unwrap_or(Route::Down));
                    if route != self.route {
                        self.route = route;
                        return Event::Rerouted;
                    }
                }
                () = self.wake.notified() => return Event::Woken,
                () = sleep_until(until) => return Event::Due,
            }
        }
    }

    /// Waits for another route, or until `until`, while anybody reads the
    /// stream.
    async fn pause(&mut self, until: Option<Instant>) -> End {
        loop {
            let check = Instant::now() + RENEW;
            let next = until.unwrap_or(check).min(check);
            if matches!(self.event(next).await, Event::Rerouted) {
                return End::Again;
            }
            if self.wanted().is_none() {
                return End::Unused;
            }
            if until.is_some_and(|until| until <= Instant::now()) {
                return End::Again;
            }
        }
    }

    /// Runs `work` for at most a lease, unless the route changes first.
    async fn during<T>(&mut self, work: impl Future<Output = T>) -> Result<T, End> {
        let limit = Instant::now() + LEASE;
        tokio::select! {
            biased;
            done = work => Ok(done),
            end = self.pause(Some(limit)) => Err(match end {
                End::Again if limit <= Instant::now() => End::Failed,
                end => end,
            }),
        }
    }

    /// Waits before the next attempt, longer after each failure.
    async fn recover(&mut self) -> End {
        self.failures += 1;
        if self.failures >= UNREACHABLE_AFTER {
            self.unreachable();
        }
        let doublings = (self.failures - 1).min(16);
        let delay = (FIRST_DELAY * (1 << doublings)).min(MAX_DELAY);
        self.pause(Some(Instant::now() + delay)).await
    }

    /// Has the space opened, and waits for its route.
    async fn rouse(&mut self) -> End {
        let waking = self.shared.connector.wake(self.name.space);
        match self.during(waking).await {
            // A request that was lost is made again. Repeating one is harmless.
            Ok(Ok(())) => self.pause(Some(Instant::now() + RENEW)).await,
            Ok(Err(error)) => {
                crate::auth::log_error("Cannot wake a space on another server", error);
                self.recover().await
            }
            Err(End::Failed) => self.recover().await,
            Err(end) => end,
        }
    }

    fn unreachable(&self) {
        let news = self.shared.cache().unreachable(&self.name);
        if news {
            self.shared.changed(self.name.space);
        }
    }

    /// Watches the space on `server` until the stream ends.
    async fn serve(&mut self, server: String, epoch: u64) -> End {
        // This removes the stream if the viewer's last session has closed.
        if self.wanted().is_none() {
            return End::Unused;
        }
        let connecting = self.shared.connector.connect(server);
        let (reader, writer) = match self.during(connecting).await {
            Ok(Ok(streams)) => streams,
            Ok(Err(error)) => {
                crate::auth::log_error("Cannot reach another server", error);
                return End::Failed;
            }
            Err(end) => return end,
        };
        // Only an open session's evidence may be used, and connecting took time.
        let Some(evidence) = self.shared.cache().evidence(&self.name.viewer) else {
            return self.wanted().map_or(End::Unused, |_| End::Failed);
        };
        let open = Request::Open(Open {
            space: self.name.space,
            expected_epoch: epoch,
            viewer_evidence: ViewerEvidence::ForwardedSession(Box::new((*evidence).clone())),
            visited_path: self.name.path.to_vec(),
        });
        drop(evidence);
        let (requests, outgoing) = mpsc::unbounded_channel();
        let (incoming, replies) = mpsc::channel(8);
        let mut session = Session {
            link: self,
            epoch,
            requests,
            replies,
            watches: BTreeMap::new(),
            next_watch: 1,
            next_seq: 1,
            renewed_at: Instant::now(),
            outstanding: None,
            again: false,
            cut: None,
            confirmed: None,
            plans: Plans::default(),
        };
        // Both pumps run apart from the session, which could otherwise wait to
        // write while the source waits to be read.
        tokio::select! {
            Err(end) = session.run(open) => end,
            end = write(writer, outgoing) => end,
            end = read(reader, incoming) => end,
        }
    }
}

/// Sends each request, and returns only if one cannot be sent.
async fn write(mut writer: Writer, mut requests: mpsc::UnboundedReceiver<Request>) -> End {
    while let Some(request) = requests.recv().await {
        // A request that does not fit its limit can never be asked.
        let Ok(frame) = Framed::from(request).encode() else {
            return End::Failed;
        };
        let sent = async {
            write_frame(&mut writer, &frame).await?;
            writer.flush().await
        };
        // Part of a frame may have gone out, so nothing can follow it. The
        // source may have said why before it stopped reading, and otherwise
        // its silence ends the session.
        if sent.await.is_err() {
            break;
        }
    }
    std::future::pending().await
}

/// Passes on each reply. The session ends once it has handled the last.
async fn read(mut reader: Reader, replies: mpsc::Sender<(Reply, usize)>) -> End {
    while let Ok(Some(frame)) = read_frame(&mut reader, MAX_FRAME_BYTES).await {
        let Ok(framed) = Framed::decode(&frame) else {
            break;
        };
        // The session outlives this.
        let _ = replies.send((framed.message, frame.len())).await;
    }
    drop(replies);
    std::future::pending().await
}

/// One live watch.
struct Watching {
    key: ImageKey,
    /// The newest image that arrived, and its size.
    next: Option<(Image, usize)>,
    /// The image that a renewal confirmed and that waits for a plan.
    ready: Option<(Image, usize)>,
    answered: bool,
    /// Whether the cache holds this watch's image as this stream sent it.
    shown: bool,
}

/// One connection of a [`Link`].
struct Session<'a> {
    link: &'a mut Link,
    epoch: u64,
    requests: mpsc::UnboundedSender<Request>,
    replies: mpsc::Receiver<(Reply, usize)>,
    watches: BTreeMap<u64, Watching>,
    next_watch: u64,
    next_seq: u64,
    /// When the last renewal was sent.
    renewed_at: Instant,
    /// The renewal that has no answer yet.
    outstanding: Option<u64>,
    /// Whether another renewal has to follow the outstanding one.
    again: bool,
    /// The newest cut the source confirmed.
    cut: Option<Cut>,
    /// The cut and the send time of the renewal whose images are to be shown.
    confirmed: Option<(Cut, Instant)>,
    plans: Plans,
}

impl Session<'_> {
    /// Runs until the stream ends, and returns why.
    async fn run(&mut self, open: Request) -> Result<Infallible, End> {
        self.send(open);
        self.sync()?;
        loop {
            // An answer later than its own lease confirms nothing.
            let due = self.renewed_at
                + if self.outstanding.is_some() {
                    LEASE
                } else {
                    RENEW
                };
            tokio::select! {
                event = self.link.event(due) => match event {
                    Event::Woken => self.sync()?,
                    Event::Due if self.outstanding.is_some() => return Err(End::Failed),
                    Event::Due => {
                        self.sync()?;
                        self.renew();
                    }
                    Event::Rerouted => match &self.link.route {
                        Some(Route::Unknown) => return Err(End::Refused),
                        // A newer server has the space, and this one may not
                        // know.
                        Some(Route::Serving { epoch, .. }) if *epoch > self.epoch => {
                            return Err(End::Again);
                        }
                        // The source ends the stream itself.
                        _ => (),
                    },
                },
                reply = self.replies.recv() => {
                    let (reply, bytes) = reply.ok_or(End::Failed)?;
                    self.receive(reply, bytes).await?;
                }
            }
        }
    }

    fn send(&self, request: Request) {
        // The writer outlives the session.
        let _ = self.requests.send(request);
    }

    fn renew(&mut self) {
        if self.outstanding.is_some() {
            self.again = true;
            return;
        }
        let seq = self.next_seq;
        self.next_seq += 1;
        self.outstanding = Some(seq);
        self.renewed_at = Instant::now();
        self.send(Request::Renew { seq });
    }

    /// Watches what the cache wants, and no more.
    fn sync(&mut self) -> Result<(), End> {
        let wanted = self.link.wanted().ok_or(End::Unused)?;
        let mut keys = wanted.keys;
        let mut dropped = Vec::new();
        self.watches.retain(|&watch_id, watching| {
            let kept = keys.remove(&watching.key);
            if !kept {
                dropped.push(watch_id);
            }
            kept
        });
        for watch_id in dropped {
            self.send(Request::Unwatch { watch_id });
        }
        let watched = !keys.is_empty();
        for key in keys {
            let mut names = BTreeSet::clone(&key.exports);
            if names.is_empty() {
                names.insert(NO_EXPORT.into());
            }
            let watch_id = self.next_watch;
            self.next_watch += 1;
            self.send(Request::Watch(Watch {
                watch_id,
                instance: *key.instance.as_bytes(),
                export_names: names,
                last_cut: None,
                arguments: None,
                open_levels: Some(key.open_levels),
            }));
            self.watches.insert(
                watch_id,
                Watching {
                    key,
                    next: None,
                    ready: None,
                    answered: false,
                    shown: false,
                },
            );
        }
        // A new watch's image that comes after the outstanding renewal asks
        // for the next one itself.
        if wanted.renew || watched && self.outstanding.is_none() {
            self.renew();
        }
        Ok(())
    }

    async fn receive(&mut self, reply: Reply, bytes: usize) -> Result<(), End> {
        match reply {
            Reply::Image(image) => {
                if image.watch_id >= self.next_watch || image.cut.epoch != self.epoch {
                    return Err(End::Failed);
                }
                let labels = image.fields.values().flat_map(|field| &field.labels);
                let withheld = labels
                    .chain([&image.audience_label, &image.existence_label])
                    .any(|label| *label == beyond_limit());
                if withheld {
                    crate::auth::log_error(
                        "Withheld a value of another server",
                        "a label has more than 64 KiB, an unknown atom of more than 512 bytes, \
                         or unknown atoms of more than 16 KiB",
                    );
                }
                // The watch may have ended while the image was in flight.
                if let Some(watching) = self.watches.get_mut(&image.watch_id) {
                    watching.next = Some((*image, bytes));
                    watching.answered = true;
                    if self.outstanding.is_none() {
                        self.renew();
                    }
                }
                Ok(())
            }
            Reply::Renewed { seq, cut } => {
                if self.outstanding.take() != Some(seq) {
                    return Err(End::Failed);
                }
                let cut = Cut {
                    epoch: cut.epoch,
                    generation: cut.generation,
                    position: cut.position,
                };
                let follows = self.cut.is_none_or(|last| {
                    (last.epoch, last.generation) == (cut.epoch, cut.generation) && last <= cut
                });
                if cut.epoch != self.epoch || !follows {
                    return Err(End::Failed);
                }
                self.cut = Some(cut);
                self.confirmed = Some((cut, self.renewed_at));
                for watching in self.watches.values_mut() {
                    if watching.next.is_some() {
                        watching.ready = watching.next.take();
                    }
                }
                if std::mem::take(&mut self.again) {
                    self.renew();
                }
                self.show()
            }
            Reply::PlanData { plan_hash, bytes } => {
                let shared = self.link.shared.clone();
                for hash in self
                    .plans
                    .receive(&shared, plan_hash, bytes, self.next_watch)
                    .await?
                {
                    self.send(Request::Plan { plan_hash: hash });
                }
                self.show()
            }
            Reply::Refused {
                watch_id: Some(watch_id),
            } => {
                if watch_id >= self.next_watch {
                    return Err(End::Failed);
                }
                if let Some(watching) = self.watches.remove(&watch_id) {
                    let now = Instant::now();
                    self.link.shared.cache().refuse(&watching.key, now);
                    self.link.shared.changed(self.link.name.space);
                }
                Ok(())
            }
            Reply::Refused { watch_id: None } => {
                // The source also refuses a plan whose watch ended meanwhile.
                // The next stream learns which it was, and until then nothing
                // is shown.
                if self.plans.asked.is_empty() {
                    return Err(End::Refused);
                }
                self.link.shared.cache().withdraw(&self.link.name);
                self.link.shared.changed(self.link.name.space);
                Err(End::Failed)
            }
            Reply::Ended { reason } => Err(self.ended(reason)),
        }
    }

    fn ended(&mut self, reason: EndReason) -> End {
        match reason {
            EndReason::EvidenceExpired => End::Refused,
            EndReason::Parking => End::Parked,
            EndReason::EpochMismatch {
                current_epoch: Some(epoch),
            } if epoch > self.epoch.max(self.link.epoch) => {
                self.link.epoch = epoch;
                End::Again
            }
            EndReason::EpochMismatch { .. } => {
                // Go by the route again, in case an earlier answer was wrong.
                self.link.epoch = 0;
                End::Failed
            }
            EndReason::OverBudget => {
                let oversized = self.oversized();
                if oversized.is_empty() {
                    return End::Failed;
                }
                let now = Instant::now();
                let mut cache = self.link.shared.cache();
                for key in &oversized {
                    cache.fail(key, now);
                }
                drop(cache);
                self.link.shared.changed(self.link.name.space);
                End::Again
            }
            EndReason::Moving | EndReason::Closing => End::Failed,
        }
    }

    /// The images that the source could not send, or whose plans it could not.
    /// It answers requests in order, so it stopped at the first without an
    /// answer. If each has one, an image grew, and the next stream stops at it.
    fn oversized(&self) -> Vec<ImageKey> {
        let watch = self.watches.iter().find(|(_, watch)| !watch.answered);
        let plan = self.plans.asked.values().min();
        match (watch, plan) {
            (Some((id, watch)), plan) if plan.is_none_or(|next_watch| id < next_watch) => {
                vec![watch.key.clone()]
            }
            // An import does not say which image needs it.
            (_, Some(_)) => {
                let lacks = |watch: &&Watching| {
                    let image = watch.ready.as_ref().map(|(image, _)| image);
                    image.is_some_and(|image| {
                        let plan = image.provider_plan_hash;
                        !self.plans.installed.contains_key(&plan)
                    })
                };
                let waiting = self.watches.values().filter(lacks);
                waiting.map(|watch| watch.key.clone()).collect()
            }
            _ => vec![],
        }
    }

    /// The plans that confirmed images name and this server lacks.
    fn missing(&self) -> BTreeSet<PlanHash> {
        self.watches
            .values()
            .filter_map(|watching| Some(watching.ready.as_ref()?.0.provider_plan_hash))
            .collect()
    }

    /// Shows every image that the last renewal confirmed, once their plans are
    /// here.
    fn show(&mut self) -> Result<(), End> {
        // A plan is asked for only here, and until the last one has come the
        // confirmation stays.
        let (cut, sent) = self.confirmed.expect("A confirmation");
        let shared = self.link.shared.clone();
        for hash in self
            .plans
            .request(&shared, self.missing(), self.next_watch)?
        {
            self.send(Request::Plan { plan_hash: hash });
        }
        if !self.plans.asked.is_empty() {
            return Ok(());
        }
        self.confirmed = None;
        let now = Instant::now();
        let mut arrived = BTreeMap::<ImageKey, Arrived>::new();
        let (mut kept, mut failed) = (vec![], vec![]);
        for watching in self.watches.values_mut() {
            if let Some((image, bytes)) = watching.ready.take() {
                match self.plans.get(image.provider_plan_hash) {
                    Some(plan) => {
                        let image = received(image, plan, &watching.key.exports);
                        arrived.insert(watching.key.clone(), (image, bytes));
                        watching.shown = true;
                    }
                    None => failed.push(watching.key.clone()),
                }
            } else if watching.shown {
                kept.push(watching.key.clone());
            }
        }
        let changed = {
            let mut cache = shared.cache();
            for key in &failed {
                cache.fail(key, now);
            }
            cache.publish(&self.link.name, cut, sent + LEASE, arrived, kept, now)
        };
        let Ok(changed) = changed else {
            return Err(End::Failed);
        };
        self.link.failures = 0;
        if changed || !failed.is_empty() {
            shared.changed(self.link.name.space);
        }
        Ok(())
    }
}

/// Reads an image as the plan that declares its exports names them.
fn received(image: Image, plan: Arc<InstalledPlan>, wanted: &BTreeSet<String>) -> ExportImage {
    let ReadRole::Reader = image.role;
    let current = |requested: &str| {
        let requested = export_name(requested);
        let verified = plan.verified();
        let outputs = verified.interface.outputs.values();
        let mut names = outputs.map(|output| &output.name);
        let name = names.find(|name| name.accepts(&requested))?;
        String::from_utf16(&name.current.to_utf16()).ok()
    };
    // The source names a field as the watch did.
    let fields = image
        .fields
        .into_iter()
        .filter(|(name, _)| wanted.contains(name))
        .filter_map(|(name, field)| Some((current(&name)?, field)))
        .collect();
    let pending = image
        .pending
        .iter()
        .filter(|(_, reason)| **reason == Pending::Waiting)
        .filter_map(|(name, _)| current(name))
        .collect();
    ExportImage {
        cut: Cut {
            epoch: image.cut.epoch,
            generation: image.cut.generation,
            position: image.cut.position,
        },
        role: Role::Reader,
        audience: image.audience_label,
        existence: image.existence_label,
        fields: Arc::new(fields),
        pending,
        members: None,
        sources: image
            .sources
            .iter()
            .map(|(&space_id, cut)| RemoteBasisEntry {
                space_id,
                generation: cut.generation,
                position: cut.position,
            })
            .collect(),
        levels: image.height.into(),
        plan,
    }
}

/// The plans one connection knows. A plan is verified against the plans it
/// imports, so those are fetched first.
#[derive(Default)]
struct Plans {
    /// Each plan the source sent, or `None` for one that does not verify.
    installed: BTreeMap<PlanHash, Option<Arc<InstalledPlan>>>,
    /// Requested and not yet here, with the ID of the next watch at the time.
    asked: BTreeMap<PlanHash, u64>,
    /// Here, but with imports that are not.
    held: BTreeMap<PlanHash, (Vec<u8>, BTreeSet<PlanHash>)>,
}

impl Plans {
    fn get(&self, hash: PlanHash) -> Option<Arc<InstalledPlan>> {
        self.installed.get(&hash)?.clone()
    }

    /// Returns which of `wanted` the caller has to ask the source for.
    fn request(
        &mut self,
        shared: &Shared,
        wanted: BTreeSet<PlanHash>,
        next_watch: u64,
    ) -> Result<Vec<PlanHash>, End> {
        let mut request = Vec::new();
        for hash in wanted {
            if self.installed.contains_key(&hash) || self.held.contains_key(&hash) {
                continue;
            }
            if let Some(plan) = shared.cache().plan(hash) {
                self.installed.insert(hash, Some(plan));
            } else if let Entry::Vacant(slot) = self.asked.entry(hash) {
                slot.insert(next_watch);
                request.push(hash);
            }
        }
        if self.installed.len() + self.held.len() + self.asked.len() > MAX_PLANS {
            return Err(End::Failed);
        }
        Ok(request)
    }

    /// Takes in one plan, and installs what it completes. Returns the imports
    /// to ask for next.
    async fn receive(
        &mut self,
        shared: &Shared,
        hash: PlanHash,
        bytes: Vec<u8>,
        next_watch: u64,
    ) -> Result<Vec<PlanHash>, End> {
        // Decoding the message has checked that the bytes have this hash.
        if self.asked.remove(&hash).is_none() {
            return Err(End::Failed);
        }
        let imports = match decode_executable(&bytes) {
            Ok(plan) => imports(&plan),
            Err(_) => {
                self.installed.insert(hash, None);
                BTreeSet::new()
            }
        };
        let request = self.request(shared, imports.clone(), next_watch)?;
        if !self.installed.contains_key(&hash) {
            self.held.insert(hash, (bytes, imports));
        }
        while let Some(hash) = self.complete() {
            let (bytes, imports) = self.held.remove(&hash).expect("A held plan");
            let imports: Option<Vec<_>> = imports.iter().map(|&hash| self.get(hash)).collect();
            let plan = match imports {
                Some(imports) => install(hash, bytes, imports).await,
                None => None,
            };
            if let Some(plan) = &plan {
                shared.cache().install(hash, plan);
            }
            self.installed.insert(hash, plan);
        }
        Ok(request)
    }

    /// A held plan whose imports have all been settled.
    fn complete(&self) -> Option<PlanHash> {
        self.held
            .iter()
            .find(|(_, (_, imports))| imports.iter().all(|hash| self.installed.contains_key(hash)))
            .map(|(&hash, _)| hash)
    }
}

/// Verifies a plan away from the async threads.
async fn install(
    hash: PlanHash,
    bytes: Vec<u8>,
    imports: Vec<Arc<InstalledPlan>>,
) -> Option<Arc<InstalledPlan>> {
    let installed = tokio::task::spawn_blocking(move || {
        let imports: Vec<_> = imports.iter().map(Arc::as_ref).collect();
        InstalledPlan::install_with_imports(&bytes, hash, &imports)
    });
    let error = match installed.await {
        Ok(Ok(plan)) => return Some(Arc::new(plan)),
        Ok(Err(error)) => format!("{error:?}"),
        // The runtime is stopping, or the verifier panicked.
        Err(error) => error.to_string(),
    };
    crate::auth::log_error("Refused a plan from another server", error);
    None
}
