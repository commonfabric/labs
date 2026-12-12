//! Adapts each kind of writer to the same exclusive turn and park boundary.

use super::*;
use std::path::PathBuf;
use turn::Live;

pub struct Work<'a, R> {
    pub(super) id: SpaceId,
    pub(super) turn: &'a mut Turn,
    pub(super) root: Option<&'a R>,
    pub(super) limits: &'a Limits,
    pub(super) receipts: &'a mut Vec<Receipt>,
    pub(super) next: &'a mut Option<SystemTime>,
    pub(super) more: &'a mut bool,
}

pub trait Backend: Send + Sync + 'static {
    type Writer: Send;
    type Root: Send + Sync;
    fn open(&self, id: SpaceId, path: PathBuf, limits: &Limits) -> HostResult<Self::Writer>;
    fn process(
        &self,
        live: &mut Self::Writer,
        work: &mut Work<Self::Root>,
    ) -> HostResult<Self::Root>;
    fn park(&self, live: &mut Option<Self::Writer>, schedule: &ParkSchedule) -> HostResult<()>;
    fn idle(&self, _: &Self::Root) -> Option<Duration> {
        None
    }
}

impl<C: Core> Backend for C {
    type Root = C::Root;
    type Writer = Live;

    fn open(&self, _: SpaceId, path: PathBuf, limits: &Limits) -> HostResult<Live> {
        Ok(Live::new(path, limits))
    }

    fn park(&self, live: &mut Option<Live>, schedule: &ParkSchedule) -> HostResult<()> {
        live.as_mut()
            .unwrap()
            .lifecycle
            .park(schedule, |_| Ok(()))?;
        *live = None;
        Ok(())
    }

    fn process(&self, live: &mut Live, work: &mut Work<Self::Root>) -> HostResult<Self::Root> {
        let id = work.id;
        let space = live.open()?;
        let events = match work.turn {
            Turn::Service => unreachable!(),
            Turn::Wake => Vec::new(),
            Turn::Due(at) => {
                let (event, deadline) = self.scheduled(id, *at, work.root.unwrap())?;
                check(work.limits, &event)?;
                if deadline.is_some_and(|t| t <= *at) {
                    return Err("Rule deadline must advance".into());
                }
                *work.next = deadline;
                vec![event]
            }
            Turn::Batch(events, _) => std::mem::take(events),
        };
        if !events.is_empty() {
            *work.receipts = turn::commit(self, id, space, events)?;
        }
        self.root(id, space)
    }
}

pub(super) fn check(limits: &Limits, event: &Event) -> HostResult<()> {
    if event.bytes() > limits.max_queue_bytes
        || event.fuel.get() > limits.max_batch_fuel
        || event.bytes() > limits.max_batch_bytes.min(limits.max_sequencer_bytes)
    {
        return Err("Event exceeds batch limits".into());
    }
    Ok(())
}
