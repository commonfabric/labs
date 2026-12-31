//! Serves one viewer's reads of one space.
//!
//! One task owns the stream. It reads the space in short turns, and holds no
//! turn, gate permit or lock while it writes to the consumer.

use super::{
    Reader, Writer,
    commits::Subscription,
    evidence::{self, Viewer},
    imports,
};
use crate::{
    HostResult,
    directory::{
        Shared,
        application::exports::{Basis, Exports, Missing, SourceRead},
    },
    http::{HttpState, ROUTED_HEADER_TIMEOUT},
    interconnect::{GateRefusal, InterconnectGate, SpaceLocation, read_frame, write_frame},
};
use commonfabric_core_abi::peer::{
    Cut, EndReason, Framed, Image, MAX_REQUEST_BYTES, MAX_VISITED_SPACES, Open, Pending, ReadRole,
    Reply, Request, SourceCut, Watch,
};
use commonfabric_core_abi::session::Closing;
use commonfabric_core_identity::MlDsa65Did;
use commonfabric_core_ir::{
    bundle::content_hash,
    plan::{PlanHash, decode_executable},
};
use commonfabric_core_kernel::Label;
use futures_util::{FutureExt, StreamExt, future::BoxFuture, stream::FuturesUnordered};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    sync::Arc,
};
use tokio::{
    io::AsyncWriteExt,
    sync::{mpsc, watch},
};
use tokio_util::sync::CancellationToken;

type SpaceId = [u8; 32];

const _: () = assert!(MAX_VISITED_SPACES == crate::directory::wave::MAX_DERIVATION_HOPS);

/// Limits the live watches of one stream, and so the images one turn makes.
pub(super) const MAX_WATCHES: usize = 64;

/// Why a stream stops.
enum Stop {
    /// The consumer gets this last message.
    Reply(Reply),
    /// The consumer broke the protocol, or the transport failed.
    Failed(io::Error),
}

type Step<T> = Result<T, Stop>;

impl From<io::Error> for Stop {
    fn from(error: io::Error) -> Self {
        Self::Failed(error)
    }
}

const REFUSED: Stop = Stop::Reply(Reply::Refused { watch_id: None });

const fn ended(reason: EndReason) -> Stop {
    Stop::Reply(Reply::Ended { reason })
}

fn malformed(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

fn request(frame: &[u8]) -> io::Result<Request> {
    Framed::decode(frame)
        .map(|framed| framed.message)
        .map_err(|_| malformed("Invalid peer request"))
}

/// What has to hold for the stream to go on: the server runs, the gate admits
/// the space at the stream's epoch, and the viewer's evidence stands.
struct Guard {
    stopping: CancellationToken,
    gate: Arc<dyn InterconnectGate>,
    changes: watch::Receiver<()>,
    ended: watch::Receiver<Option<Closing>>,
    space: String,
    epoch: u64,
}

impl Guard {
    fn check(&self) -> Step<()> {
        if self.stopping.is_cancelled() {
            return Err(ended(EndReason::Closing));
        }
        match *self.ended.borrow() {
            None => (),
            Some(Closing::Restart) => return Err(ended(EndReason::Closing)),
            Some(_) => return Err(ended(EndReason::EvidenceExpired)),
        }
        self.gate
            .check(&self.space, self.epoch)
            .map_err(|refusal| gate_stop(&*self.gate, &self.space, self.epoch, refusal))
    }

    /// Resolves once a check fails, and with why.
    async fn broken(&mut self) -> Stop {
        loop {
            if let Err(stop) = self.check() {
                return stop;
            }
            let lost = tokio::select! {
                _ = self.stopping.cancelled() => false,
                changed = self.ended.changed() => changed.is_err(),
                changed = self.changes.changed() => changed.is_err(),
            };
            if lost {
                return ended(EndReason::Closing);
            }
        }
    }
}

/// Translates a gate's refusal. A space the cluster does not know gets the
/// refusal that a deleted or withheld one does (ADDR-15).
fn gate_stop(gate: &dyn InterconnectGate, space: &str, epoch: u64, refusal: GateRefusal) -> Stop {
    let mismatch = |current| {
        ended(EndReason::EpochMismatch {
            current_epoch: Some(current),
        })
    };
    match refusal {
        GateRefusal::StaleEpoch { current } => mismatch(current),
        GateRefusal::GateClosed { current: Some(at) } if at != epoch => mismatch(at),
        GateRefusal::GateClosed { current: Some(_) } => ended(EndReason::Moving),
        GateRefusal::GateClosed { current: None } => match gate.space_location(space) {
            SpaceLocation::Here | SpaceLocation::Elsewhere => ended(EndReason::Moving),
            SpaceLocation::Parked => ended(EndReason::Parking),
            SpaceLocation::Unknown => REFUSED,
        },
    }
}

/// One live watch.
struct Watched {
    instance: [u8; 32],
    names: BTreeSet<String>,
    open_levels: usize,
    basis: Option<Basis>,
    /// The digest of the last image sent, apart from its cut.
    sent: Option<[u8; 32]>,
    /// The plans named by the images sent, and by the plans sent for them.
    plans: BTreeSet<PlanHash>,
}

impl Watched {
    fn new(watch: Watch) -> Self {
        Self {
            instance: watch.instance,
            names: watch.export_names,
            open_levels: watch.open_levels.unwrap_or(0).into(),
            basis: None,
            sent: None,
            plans: BTreeSet::new(),
        }
    }

    /// RULING-PENDING(XSPACE-22) A change pushes the watched exports and
    /// their labels together. The consumer needs no further read for the values.
    ///
    /// Encodes `exports` as this watch's next image, or returns `None` when
    /// the consumer already has the same one. Fails if it is too large.
    fn image(&mut self, watch_id: u64, cut: Cut, exports: Exports) -> Result<Option<Vec<u8>>, ()> {
        let mut image = Image {
            watch_id,
            cut: Cut {
                epoch: 0,
                generation: 0,
                position: 0,
            },
            provider_plan_hash: exports.plan,
            role: ReadRole::Reader,
            audience_label: exports.audience,
            // An instance whose existence is protected is refused instead.
            existence_label: Label::default(),
            fields: exports.fields,
            pending: exports
                .missing
                .into_iter()
                .map(|(name, missing)| {
                    let reason = match missing {
                        Missing::Waiting => Pending::Waiting,
                        Missing::Separate => Pending::Separate,
                        Missing::Unavailable => Pending::Unavailable,
                    };
                    (name, reason)
                })
                .collect(),
            sources: exports
                .sources
                .into_iter()
                .map(|(space, (generation, position))| {
                    (
                        space,
                        SourceCut {
                            generation,
                            position,
                        },
                    )
                })
                .collect(),
            height: exports.levels.try_into().map_err(|_| ())?,
        };
        self.basis = Some(exports.basis);
        let encode = |image: &Image| {
            Framed::from(Reply::Image(Box::new(image.clone())))
                .encode()
                .map_err(|_| ())
        };
        let content = content_hash(&encode(&image)?);
        if self.sent.replace(content) == Some(content) {
            return Ok(None);
        }
        self.plans.insert(image.provider_plan_hash);
        image.cut = cut;
        encode(&image).map(Some)
    }
}

/// What one turn found out about every watch.
struct Update {
    cut: Cut,
    /// The images and refusals to send, in order.
    frames: Vec<Vec<u8>>,
    over_budget: bool,
}

/// Reads each watch whose last read is out of date, and drops the refused.
fn update(
    shared: &Shared,
    source: &SourceRead<'_>,
    epoch: u64,
    watches: &mut BTreeMap<u64, Watched>,
) -> Update {
    let (generation, position) = source.position();
    let mut update = Update {
        cut: Cut {
            epoch,
            generation,
            position,
        },
        frames: vec![],
        over_budget: false,
    };
    watches.retain(|&watch_id, watched| {
        if watched
            .basis
            .as_ref()
            .is_some_and(|basis| basis.current(shared))
        {
            return true;
        }
        let exports = source.exports(watched.instance, &watched.names, watched.open_levels);
        let Some(exports) = exports else {
            update.frames.push(encode(Reply::Refused {
                watch_id: Some(watch_id),
            }));
            return false;
        };
        match watched.image(watch_id, update.cut, exports) {
            Ok(frame) => update.frames.extend(frame),
            Err(()) => update.over_budget = true,
        }
        true
    });
    update
}

/// Encodes a message that has no variable part to exceed a limit.
fn encode(reply: Reply) -> Vec<u8> {
    Framed::from(reply).encode().expect("A bounded reply")
}

struct Stream {
    state: Arc<HttpState>,
    guard: Guard,
    viewer: Viewer,
    space: SpaceId,
    path: Arc<[SpaceId]>,
    watches: BTreeMap<u64, Watched>,
    commits: Subscription,
    /// Resolve when a busy source may be read again, or a result expires.
    ready: FuturesUnordered<BoxFuture<'static, ()>>,
    writer: Writer,
}

/// Serves one stream. An error means the consumer got no last message.
pub(super) async fn serve(
    state: Arc<HttpState>,
    server: MlDsa65Did,
    mut reader: Reader,
    mut writer: Writer,
) -> io::Result<()> {
    let stopping = state.stopping.clone();
    let opening = tokio::time::timeout(
        ROUTED_HEADER_TIMEOUT,
        read_frame(&mut reader, MAX_REQUEST_BYTES),
    );
    let Some(opening) = stopping.run_until_cancelled(opening).await else {
        return Ok(());
    };
    let Some(frame) = opening?? else {
        return Ok(());
    };
    let Request::Open(open) = request(&frame)? else {
        return Err(malformed("A peer stream starts with an open"));
    };
    let mut stream = match Stream::open(state, server, open).await {
        Ok(guarded) => guarded(writer),
        Err(stop) => return finish(&stopping, &mut writer, stop).await,
    };
    // A partial frame outlives any one wait of the serving loop.
    let (send, mut requests) = mpsc::channel(8);
    let pump = async move {
        while let Some(frame) = read_frame(&mut reader, MAX_REQUEST_BYTES).await? {
            if send.send(request(&frame)?).await.is_err() {
                break;
            }
        }
        io::Result::Ok(())
    };
    let served = tokio::select! {
        served = stream.run(&mut requests) => served,
        Err(error) = pump => Err(error.into()),
    };
    match served {
        Ok(()) => Ok(()),
        Err(stop) => finish(&stopping, &mut stream.writer, stop).await,
    }
}

/// Sends the last message and closes the stream. A stopping server does not
/// wait for a consumer that has stopped reading.
async fn finish(stopping: &CancellationToken, writer: &mut Writer, stop: Stop) -> io::Result<()> {
    let reply = match stop {
        Stop::Reply(reply) => encode(reply),
        Stop::Failed(error) => return Err(error),
    };
    let mut closing = std::pin::pin!(async {
        write_frame(writer, &reply).await?;
        writer.shutdown().await
    });
    if let Some(closed) = (&mut closing).now_or_never() {
        return closed;
    }
    stopping
        .run_until_cancelled(closing)
        .await
        .unwrap_or_else(|| Err(io::ErrorKind::ConnectionAborted.into()))
}

impl Stream {
    /// Admits the viewer, then the epoch, then the viewer's access.
    async fn open(
        state: Arc<HttpState>,
        server: MlDsa65Did,
        open: Open,
    ) -> Step<impl FnOnce(Writer) -> Self> {
        let shared = state.directory.shared.clone();
        let gate = shared.gate().ok_or(ended(EndReason::Closing))?;
        let (space, epoch) = (open.space, open.expected_epoch);
        let path: Arc<[SpaceId]> = open.visited_path.as_slice().into();
        let viewer = {
            let admitting = state.clone();
            state
                .lookup(move || evidence::admit(&admitting, &server, epoch, &open))
                .await
                .map_err(|_| ended(EndReason::Closing))?
                .ok_or(REFUSED)?
        };
        let name = crate::auth::did(&space);
        // Subscribe between two checks. Each sees a refusal on its own side,
        // and an unknown space gains no subscription.
        let check = || {
            gate.check(&name, epoch)
                .map_err(|refusal| gate_stop(&*gate, &name, epoch, refusal))
        };
        check()?;
        let changes = gate.changes(&name);
        check()?;
        let mut commits = Subscription::new(shared.commits.clone());
        commits.read([space].into());
        Ok(move |writer| Self {
            guard: Guard {
                stopping: state.stopping.clone(),
                gate,
                changes,
                ended: viewer.lease.ended.clone(),
                space: name,
                epoch,
            },
            state,
            viewer,
            space,
            path,
            watches: BTreeMap::new(),
            commits,
            ready: FuturesUnordered::new(),
            writer,
        })
    }

    async fn run(&mut self, requests: &mut mpsc::Receiver<Request>) -> Step<()> {
        // Refuses a viewer without access before any watch names an instance.
        self.refresh().await?;
        loop {
            tokio::select! {
                stop = self.guard.broken() => return Err(stop),
                request = requests.recv() => match request {
                    Some(request) => self.handle(request).await?,
                    None => return Ok(self.writer.shutdown().await?),
                },
                () = self.commits.changed() => {
                    self.refresh().await?;
                }
                Some(()) = self.ready.next() => {
                    self.refresh().await?;
                }
            }
        }
    }

    async fn handle(&mut self, request: Request) -> Step<()> {
        match request {
            Request::Open(_) => Err(malformed("A peer stream opens once").into()),
            Request::Watch(watch) => {
                let watch_id = watch.watch_id;
                if self.watches.contains_key(&watch_id) {
                    return Err(malformed("Repeated peer watch").into());
                }
                // Selected results need query support in the source read.
                if watch.arguments.is_some() {
                    return self
                        .send(&encode(Reply::Refused {
                            watch_id: Some(watch_id),
                        }))
                        .await;
                }
                if self.watches.len() == MAX_WATCHES {
                    return Err(ended(EndReason::OverBudget));
                }
                self.watches.insert(watch_id, Watched::new(watch));
                self.refresh().await.map(drop)
            }
            Request::Renew { seq } => {
                let cut = self.refresh().await?;
                self.send(&encode(Reply::Renewed { seq, cut })).await
            }
            // The watch may have ended while this request was in flight.
            Request::Unwatch { watch_id } => {
                self.watches.remove(&watch_id);
                Ok(())
            }
            Request::Plan { plan_hash } => self.plan(plan_hash).await,
        }
    }

    /// Reads every watch at the space's current position, and sends what
    /// changed. Returns that position.
    async fn refresh(&mut self) -> Step<Cut> {
        let epoch = self.guard.epoch;
        let mut watches = std::mem::take(&mut self.watches);
        let (update, watches) = self
            .read(move |shared, source| {
                let update = update(shared, source, epoch, &mut watches);
                (update, watches)
            })
            .await?;
        self.watches = watches;
        for frame in &update.frames {
            self.send(frame).await?;
        }
        if update.over_budget {
            return Err(ended(EndReason::OverBudget));
        }
        let shared = &self.state.directory.shared;
        let bases = || self.watches.values().filter_map(|w| w.basis.as_ref());
        self.commits.read(
            bases()
                .flat_map(Basis::spaces)
                .chain([self.space])
                .collect(),
        );
        // A source can have changed after its read and before the call above.
        if bases().any(|basis| !basis.unchanged(shared)) {
            self.commits.again();
        }
        self.ready = bases()
            .flat_map(|basis| &basis.busy)
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .map(|space| {
                let shared = shared.clone();
                async move { shared.source_ready(space).await }.boxed()
            })
            .chain(
                bases()
                    .filter_map(Basis::remaining)
                    .min()
                    .map(|remaining| tokio::time::sleep(remaining).boxed()),
            )
            .collect();
        Ok(update.cut)
    }

    /// Sends a plan that an image on this stream named, or that such a plan
    /// imports, since the consumer verifies a plan against its imports. Any
    /// other hash gets the uniform refusal, so the reply never shows which
    /// plans exist here.
    async fn plan(&mut self, plan_hash: PlanHash) -> Step<()> {
        if !self
            .watches
            .values()
            .any(|watched| watched.plans.contains(&plan_hash))
        {
            return Err(REFUSED);
        }
        let bytes = self
            .read(move |_, source| source.plan(plan_hash))
            .await?
            .ok_or(REFUSED)?;
        let imports = decode_executable(&bytes).map_or_else(|_| BTreeSet::new(), |p| imports(&p));
        for watched in self.watches.values_mut() {
            if watched.plans.contains(&plan_hash) {
                watched.plans.extend(&imports);
            }
        }
        let reply = Framed::from(Reply::PlanData { plan_hash, bytes })
            .encode()
            .map_err(|_| ended(EndReason::OverBudget))?;
        self.send(&reply).await
    }

    /// Runs `read` in one turn of the space.
    async fn read<T: Send + 'static>(
        &mut self,
        read: impl FnOnce(&Shared, &SourceRead<'_>) -> T + Send + 'static,
    ) -> Step<T> {
        let shared = self.state.directory.shared.clone();
        let turn = tokio::select! {
            biased;
            stop = self.guard.broken() => return Err(stop),
            turn = shared.source_turn(self.space) => turn,
        };
        let mut turn = turn.map_err(|refusal| {
            gate_stop(
                &*self.guard.gate,
                &self.guard.space,
                self.guard.epoch,
                refusal,
            )
        })?;
        let (peer, path) = (self.viewer.routing.peer.clone(), self.path.clone());
        let result: HostResult<Option<T>> = self
            .state
            .lookup(move || {
                shared.read_source(&mut turn, &peer, &path, |source| read(&shared, source))
            })
            .await
            .map_err(|_| ended(EndReason::Closing))?;
        match result {
            Ok(Some(result)) => Ok(result),
            Ok(None) => {
                // Evidence revoked during the turn also reads as no access.
                self.guard.check()?;
                Err(REFUSED)
            }
            // The reader keeps what it has and asks again (XSPACE-1).
            Err(error) => {
                crate::auth::log_error("Cannot read a space for a peer", error);
                self.guard.check()?;
                Err(ended(EndReason::Closing))
            }
        }
    }

    /// Sends one message if the stream may still go on.
    async fn send(&mut self, frame: &[u8]) -> Step<()> {
        self.guard.check()?;
        self.guard
            .stopping
            .run_until_cancelled(async {
                write_frame(&mut self.writer, frame).await?;
                self.writer.flush().await
            })
            .await
            .unwrap_or_else(|| Err(io::ErrorKind::ConnectionAborted.into()))
            .map_err(Stop::Failed)
    }
}
