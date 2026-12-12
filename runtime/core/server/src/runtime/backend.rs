//! Adapts each kind of writer to the same exclusive turn and park boundary.

use super::*;
use crate::directory::Record;
use turn::Live;

pub struct Work<'a, R> {
    pub(super) id: SpaceId,
    pub(super) turn: &'a mut Turn,
    pub(super) root: Option<&'a R>,
    pub(super) limits: &'a Limits,
    pub(super) receipts: &'a mut Vec<Receipt>,
    pub(super) record: &'a mut Record,
    pub(super) worlds: &'a mut crate::exec_core::Worlds,
    pub(super) more: &'a mut bool,
}

pub trait Backend: Send + Sync + 'static {
    type Writer: Send;
    type Root: Send + Sync;
    /// Freezes the next service turn and selects the durable stage for writes.
    fn take_service(&self, _: &mut Self::Writer) -> bool {
        unreachable!()
    }
    fn open(&self, record: &Record, limits: &Limits) -> HostResult<Self::Writer>;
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

    fn open(&self, record: &Record, limits: &Limits) -> HostResult<Live> {
        Ok(Live::new(record.path.clone(), limits, record.generation))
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
        if matches!(work.turn, Turn::Wake) {
            let space = live.wake()?;
            let head = space.durable();
            work.record.generation = Some(head.generation);
            if let Some((batch, next)) = work.record.pending.take()
                && head.batch >= batch
            {
                work.record.next_due = next;
            }
            return self.root(id, space);
        }
        // The read lease already owns the restore journal callback.
        let space = live.lifecycle.open_space(0, |_| unreachable!())?;
        let events = match work.turn {
            Turn::Service => unreachable!(),
            Turn::Wake => unreachable!(),
            Turn::Due(at) => {
                let (mut event, deadline) = self.scheduled(id, *at, work.root.unwrap())?;
                check(work.limits, &event)?;
                if deadline.is_some_and(|t| t <= *at) {
                    return Err("Rule deadline must advance".into());
                }
                event.stamp(self.now())?;
                work.record.pending = Some((
                    space
                        .durable()
                        .batch
                        .checked_add(1)
                        .ok_or("Batch overflow")?,
                    deadline,
                ));
                work.record.save()?;
                vec![event]
            }
            Turn::Batch(events, _) => std::mem::take(events),
        };
        if !events.is_empty() {
            *work.receipts = turn::commit(self, id, space, events, &mut live.clock)?;
            if let Some((_, next)) = work.record.pending.take() {
                work.record.next_due = next;
            }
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
