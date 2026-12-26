//! A mounted projection owns its verified ranges and translation state.
//! The directory supplies paths and arbitrates cold work with writer turns.

use super::*;
use crate::directory::{
    Directory,
    catalog::Catalog,
    create::{Shared, SpaceSlot},
    routing::Waves,
};
use std::sync::{Arc, Mutex};

fn busy() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::WouldBlock, "Projection writer busy")
}

pub(super) struct Reservation {
    waves: Arc<Mutex<Waves>>,
    space: SpaceId,
    epoch: u64,
}

impl Reservation {
    fn capture(host: &Shared, space: SpaceId) -> Option<Self> {
        let waves = host.waves.lock().unwrap();
        (!waves.reserved.contains_key(&space)).then(|| Self {
            waves: host.waves.clone(),
            space,
            epoch: waves.epoch,
        })
    }

    pub(super) fn validate(&self) -> HostResult<std::sync::MutexGuard<'_, Waves>> {
        let waves = self.waves.lock().unwrap();
        if waves.epoch != self.epoch || waves.reserved.contains_key(&self.space) {
            return Err(busy().into());
        }
        Ok(waves)
    }
}

trait Bound: Send {
    fn refresh(
        &mut self,
        live: Option<(SpaceId, &mut binding::Store)>,
        inputs: Option<&BTreeSet<SpaceId>>,
        reservation: Option<Reservation>,
    ) -> HostResult<()>;
    fn start(&mut self, reservation: Reservation) -> HostResult<Pending>;
}

struct Projection<E> {
    nodes: Arc<Vec<Node>>,
    state: Arc<Mutex<(ColdCatchup, E)>>,
}

impl<E: ColdEngine + Send + 'static> Bound for Projection<E> {
    fn refresh(
        &mut self,
        live: Option<(SpaceId, &mut binding::Store)>,
        inputs: Option<&BTreeSet<SpaceId>>,
        reservation: Option<Reservation>,
    ) -> HostResult<()> {
        let mut state = self.state.lock().unwrap();
        let (cold, engine) = &mut *state;
        // A ranked turn advances only the inputs reached from this cause.
        // Other inputs keep their previous watermarks until their own turn.
        let mut selected;
        let nodes = if let Some(inputs) = inputs {
            selected = self.nodes.as_ref().clone();
            let leaf = selected.last_mut().expect("mounted projection");
            let id = leaf.id;
            leaf.inputs.retain(|i| inputs.contains(&i.source.0));
            selected.retain(|n| n.id == id || inputs.contains(&n.id));
            &selected
        } else {
            self.nodes.as_ref()
        };
        cold.execute(
            nodes,
            Demand::Sustained,
            crate::lifecycle::now(),
            engine,
            Execution {
                live,
                reservation,
                turns: None,
            },
        )?;
        Ok(())
    }

    fn start(&mut self, reservation: Reservation) -> HostResult<Pending> {
        let state = self.state.clone();
        let nodes = self.nodes.clone();
        let (permit, permits) = mpsc::channel();
        let (results, result) = mpsc::channel();
        let turns = Turns { permits, results };
        let worker = thread::Builder::new()
            .name("parked-projection".into())
            .spawn(move || {
                if turns.wait().is_ok() {
                    let mut state = state.lock().unwrap();
                    let (cold, engine) = &mut *state;
                    let work = cold.execute(
                        &nodes,
                        Demand::Sustained,
                        crate::lifecycle::now(),
                        engine,
                        Execution {
                            turns: Some(&turns),
                            reservation: Some(reservation),
                            live: None,
                        },
                    );
                    let _ = turns.results.send(work.map(Some));
                }
            })?;
        Ok(Pending {
            worker: Some(worker),
            permit: Some(permit),
            result,
            running: false,
        })
    }
}

struct Pending {
    worker: Option<thread::JoinHandle<()>>,
    permit: Option<mpsc::Sender<Instant>>,
    result: mpsc::Receiver<HostResult<Option<CatchupWork>>>,
    running: bool,
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.permit.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct Hub {
    bound: Box<dyn Bound>,
    pending: Option<Pending>,
    metrics: ExportMetrics,
}

pub(in crate::directory) struct Mounted {
    pub(super) sweep: IdleSweep,
    inputs: BTreeMap<SpaceId, BTreeSet<SpaceId>>,
    downstream: BTreeMap<SpaceId, BTreeSet<SpaceId>>,
    hubs: BTreeMap<SpaceId, Arc<Mutex<Hub>>>,
}
impl Mounted {
    pub(in crate::directory) fn new() -> HostResult<Self> {
        Ok(Self {
            sweep: IdleSweep::configured(1, 1)?,
            inputs: Default::default(),
            downstream: Default::default(),
            hubs: Default::default(),
        })
    }

    pub(in crate::directory) fn advanced(
        &mut self,
        source: SpaceId,
        catalog: &Catalog,
    ) -> HostResult<()> {
        for &id in self.downstream.get(&source).into_iter().flatten() {
            let mut hub = self.hubs[&id].lock().unwrap();
            hub.metrics.parked = catalog.parked_downstream(id)?;
            self.sweep.advanced(id, &mut hub.metrics, 1);
        }
        Ok(())
    }

    pub(in crate::directory) fn idle(&mut self, host: &Shared) -> HostResult<()> {
        let idle = || !host.stop.is_cancelled() && host.pending.lock().unwrap().is_empty();
        self.sweep.turn(idle, |id, deadline| {
            let Some(hub) = self.hubs.get(&id) else {
                return Ok(true);
            };
            let Some(reservation) = Reservation::capture(host, id) else {
                return Ok(false);
            };
            let Ok(turn) = host.available(id) else {
                return Ok(false);
            };
            // The worker reads every input's files: pin each for the slice,
            // as the turn pins the output, so that a space the gate refuses
            // is read no more once its writes drain. A job that reads one
            // the gate refuses ends, closing its reads.
            let mut pins = Vec::new();
            for &source in self.inputs.get(&id).into_iter().flatten() {
                match host.admit_local(source) {
                    Ok(pin) => pins.push(pin),
                    Err(_) => {
                        let pending = hub.lock().unwrap().pending.take();
                        drop(pending);
                        return Ok(false);
                    }
                }
            }
            let mut hub = hub.lock().unwrap();
            if turn.slot.live.is_some() {
                hub.pending = None;
                return Ok(true);
            }
            if hub.pending.is_none() {
                hub.pending = Some(hub.bound.start(reservation)?);
            }
            let step = hub.pending.as_mut().unwrap();
            let result = resume(
                step.permit.as_ref().unwrap(),
                &step.result,
                &mut step.running,
                deadline,
                idle,
            );
            if !matches!(result, Ok(None)) {
                hub.pending = None;
            }
            drop((turn, pins));
            Ok(result?.is_some())
        })
    }

    /// Ends the background jobs whose projection is `space` or reads it:
    /// each is interrupted at its next checkpoint and joined, closing every
    /// file it reads. The worker takes no lock of the directory's.
    pub(in crate::directory) fn end_jobs(&self, space: SpaceId) {
        let jobs: Vec<Pending> = self
            .hubs
            .iter()
            .filter(|(id, _)| **id == space || self.inputs[*id].contains(&space))
            .filter_map(|(_, hub)| hub.lock().unwrap().pending.take())
            .collect();
        drop(jobs);
    }
}

pub(super) struct Chain(Vec<(SpaceId, Arc<Mutex<Hub>>)>);

impl Shared {
    /// Whether `id` is bound as a cold projection.
    pub(in crate::directory) fn projects(&self, id: SpaceId) -> bool {
        self.cold.lock().unwrap().hubs.contains_key(&id)
    }

    pub(in crate::directory) fn catch_up(&self, id: SpaceId) -> HostResult<()> {
        self.refresh_chain(id, self.discover_chain(id)?)
    }

    #[cfg(test)]
    pub(in crate::directory) fn paused_catch_up(
        &self,
        id: SpaceId,
    ) -> HostResult<impl FnOnce() -> HostResult<()> + '_> {
        let chain = self.discover_chain(id)?;
        Ok(move || self.refresh_chain(id, chain))
    }

    pub(super) fn discover_chain(&self, id: SpaceId) -> HostResult<Chain> {
        // Each projection owns its own engine. Refresh shared ancestors once
        // before any consumer opens a snapshot of their output.
        let mut ordered = Vec::new();
        {
            let cold = self.cold.lock().unwrap();
            let waves = self.waves.lock().unwrap();
            let mut done = BTreeSet::new();
            let mut pending = vec![(id, 0, false)];
            while let Some((space, depth, visited)) = pending.pop() {
                if done.contains(&space) {
                    continue;
                }
                if depth > MAX_DERIVATION_HOPS {
                    return Err("Invalid cold chain".into());
                }
                // Check the whole chain before refreshing any ancestor,
                // including inputs whose engine has yet to reattach.
                if space != id && waves.reserved.contains_key(&space) {
                    return Err(busy().into());
                }
                let Some(hub) = cold.hubs.get(&space) else {
                    continue;
                };
                if visited {
                    ordered.push((space, hub.clone()));
                    done.insert(space);
                } else {
                    pending.push((space, depth, true));
                    pending.extend(cold.inputs[&space].iter().map(|&s| (s, depth + 1, false)));
                }
            }
        }
        Ok(Chain(ordered))
    }

    pub(super) fn refresh_chain(&self, id: SpaceId, chain: Chain) -> HostResult<()> {
        for (space, hub) in chain.0 {
            // The caller owns the leaf turn. Reserve each ancestor before
            // deciding which writer owns its projection.
            let mut ancestor = (space != id)
                .then(|| self.available(space).map_err(|_| busy()))
                .transpose()?;
            if !self
                .cold
                .lock()
                .unwrap()
                .hubs
                .get(&space)
                .is_some_and(|current| Arc::ptr_eq(current, &hub))
            {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::WouldBlock,
                    "Projection rebound during catch-up",
                )
                .into());
            }
            self.refresh_bound(
                space,
                &hub,
                ancestor.as_mut().map(|turn| &mut *turn.slot),
                None,
            )?;
        }
        Ok(())
    }

    // Engines are supplied by the host. Until one is attached, only a
    // committed watermark covering the entire required cut can stand in
    // for its refresh. Check each rank after its predecessors commit.
    fn projection_ready(&self, id: SpaceId, inputs: &BTreeSet<SpaceId>) -> HostResult<bool> {
        if self.cold.lock().unwrap().hubs.contains_key(&id) {
            return Ok(true);
        }
        let open = |space| -> HostResult<_> {
            let path =
                crate::directory::layout::locate(&self.space_root(space).join("data"), space)?;
            Ok(ParkedRead::open(path.join("space.sqlite"))?)
        };
        for (source, key) in self.catalog.mounted_exports(id)? {
            if !inputs.contains(&source) {
                continue;
            }
            let Some(mark) = open(id)?.snapshot().watermark(source, key)? else {
                return Ok(false);
            };
            for &(space, generation, policy, grant) in &mark.authority_deps {
                let Ok(authority) = open(space) else {
                    return Ok(false);
                };
                if authority.head().generation != generation
                    || !authority
                        .snapshot()
                        .authority_positions()
                        .is_ok_and(|p| p == (policy, grant))
                {
                    return Ok(false);
                }
            }
            let read = open(source)?;
            let head = read.head();
            if mark.source_gen != head.generation
                || mark.source_batch != head.batch
                || mark.source_space_pos != head.space_position
                || mark.export_rev != read.snapshot().export_rev(key)?
                || mark
                    .next_clock_ms
                    .is_some_and(|at| at <= crate::lifecycle::now())
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Waits for the direct inputs and acquires the writer turns. A fence
    /// anywhere upstream cancels both waits and releases any turns held.
    pub(in crate::directory) async fn wait_projection<T>(
        &self,
        id: SpaceId,
        mut inputs: Option<&BTreeSet<SpaceId>>,
        ancestors: &BTreeSet<SpaceId>,
        acquire: impl Future<Output = T>,
    ) -> HostResult<Option<T>> {
        let changed = self.projection_changed();
        // Keep our place in the writer queue across unrelated notifications.
        tokio::pin!(acquire);
        loop {
            let bound = changed.notified();
            if self.projection_fenced(id, ancestors) {
                return Ok(None);
            }
            if let Some(direct) = inputs {
                if self.projection_ready(id, direct)? {
                    inputs = None;
                } else {
                    #[cfg(test)]
                    self.awaiting_projection.notify_one();
                }
            }
            tokio::select! {
                _ = self.stop.cancelled() => return Ok(None),
                _ = bound => (),
                ready = &mut acquire, if inputs.is_none() => return Ok(Some(ready)),
            }
        }
    }

    pub(in crate::directory) fn refresh_open(
        &self,
        id: SpaceId,
        slot: &mut SpaceSlot,
        inputs: Option<&BTreeSet<SpaceId>>,
    ) -> HostResult<()> {
        let hub = self.cold.lock().unwrap().hubs.get(&id).cloned();
        if let Some(hub) = hub {
            self.refresh_bound(id, &hub, Some(slot), inputs)?;
        } else if let Some(inputs) = inputs
            && !self.projection_ready(id, inputs)?
        {
            return Err("Projection needs its engine".into());
        }
        Ok(())
    }

    fn refresh_bound(
        &self,
        space: SpaceId,
        hub: &Mutex<Hub>,
        slot: Option<&mut SpaceSlot>,
        inputs: Option<&BTreeSet<SpaceId>>,
    ) -> HostResult<()> {
        let mut hub = hub.lock().unwrap();
        let reservation = if inputs.is_none() {
            Some(Reservation::capture(self, space).ok_or_else(busy)?)
        } else {
            None
        };
        // Dropping the permit interrupts a paused worker. The state
        // mutex serializes the foreground read behind any in-flight unit.
        hub.pending = None;
        hub.metrics.wakes += 1;
        if let Some(slot) = slot.filter(|slot| slot.live.is_some()) {
            let mut conflict = None;
            slot.update(|mut live| {
                let mut store = live.core.into_store()?;
                if let Err(error) =
                    hub.bound
                        .refresh(Some((space, &mut store)), inputs, reservation)
                {
                    if !super::projection_busy(&*error) {
                        return Err(error);
                    }
                    // A lost reservation leaves the live writer intact.
                    conflict = Some(error);
                }
                live.core = commonfabric_core_exec::space_instance::SpaceInstance::open(
                    store,
                    self.policy.sender_role,
                )?;
                self.policy.configure(&mut live.core);
                live.application.clear_page();
                live.with_space_engine(|engine| engine.open_directory(live.core.store(), space))?;
                Ok(live)
            })?;
            if let Some(error) = conflict {
                return Err(error);
            }
        } else {
            hub.bound.refresh(None, inputs, reservation)?;
        }
        Ok(())
    }
}

impl Directory {
    /// Bind the verified range plan of a maintained export. A wake absorbs
    /// all inputs before publishing the space, even after an idle interruption.
    pub fn bind_cold_projection(
        &self,
        id: SpaceId,
        inputs: Vec<Input>,
        engine: impl ColdEngine + Send + 'static,
    ) -> HostResult<()> {
        let turn = self.shared.available(id).map_err(|_| busy())?;
        let sources = inputs.iter().map(|i| i.source.0).collect::<BTreeSet<_>>();
        if sources.is_empty() || sources.contains(&id) {
            return Err("Invalid cold inputs".into());
        }
        let exports = inputs.iter().map(|i| i.source).collect::<Vec<_>>();
        let path = |space| -> HostResult<PathBuf> {
            Ok(crate::directory::layout::locate(
                &self.shared.space_root(space).join("data"),
                space,
            )?
            .join("space.sqlite"))
        };
        let mut nodes = Vec::new();
        for &source in &sources {
            nodes.push(Node {
                id: source,
                path: path(source)?,
                inputs: Vec::new(),
            });
        }
        nodes.push(Node {
            id,
            path: path(id)?,
            inputs,
        });
        let bound = Box::new(Projection {
            nodes: Arc::new(nodes),
            state: Arc::new(Mutex::new((ColdCatchup::default(), engine))),
        });
        // Reattaching the same projection preserves its durable trigger
        // edges. A recovering wave still depends on the recorded exports.
        if self.shared.catalog.mounted_exports(id)? != exports.iter().copied().collect() {
            if self.shared.waves.lock().unwrap().reserved.contains_key(&id) {
                return Err(busy().into());
            }
            self.shared
                .catalog
                .replace_dependencies(id, &[], &exports)?;
        }
        let mut cold = self.shared.cold.lock().unwrap();
        if cold.hubs.contains_key(&id) {
            cold.downstream.retain(|_, ids| {
                ids.remove(&id);
                !ids.is_empty()
            });
        }
        cold.inputs.insert(id, sources.clone());
        for source in sources {
            cold.downstream.entry(source).or_default().insert(id);
        }
        cold.hubs.insert(
            id,
            Arc::new(Mutex::new(Hub {
                bound,
                pending: None,
                metrics: Default::default(),
            })),
        );
        drop(cold);
        drop(turn);
        self.shared.projection_changed().notify_waiters();
        Ok(())
    }
}
