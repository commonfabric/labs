//! Retention follows the session, independently of how often a host polls
//! its inbox. A queued frame owns its subscriptions through cancellation.

use super::*;
use crate::{
    OutputWindow,
    read::{Packet, Retained, Target, check_binding, restore_message},
};
use commonfabric_core_ir::plan::PlanHash;
use commonfabric_core_protocol::protocol::ServerMessage;
use hyper::body::Bytes;
use std::sync::atomic::{AtomicBool, Ordering};

struct Binding {
    address: Address,
    plan: PlanHash,
    view: u32,
    existence: Option<Label>,
}

pub(crate) struct Tracking {
    id: Id,
    space: Id,
    checkpoint: u64,
    lifetime: u64,
    until: u64,
    named: bool,
    binding: Binding,
    #[cfg(feature = "engine")]
    layout: Option<Arc<passive::Layout>>,
}

impl Hold {
    pub(crate) fn tracking(&self, target: &Target) -> Result<(Arc<Tracking>, LiveOutput)> {
        #[cfg(feature = "engine")]
        if let Some(layout) = &self.layout
            && !layout.matches(target)
        {
            self.remove();
            return Err("UI binding changed".into());
        }
        let tracking = Tracking {
            id: self.id,
            space: self.space,
            checkpoint: self.checkpoint,
            lifetime: self.lifetime,
            until: self.replica.until,
            named: self.named,
            binding: Binding {
                address: target.address.clone(),
                plan: target.description.plan_hash,
                view: target.export.id,
                existence: target
                    .description
                    .existence
                    .as_ref()
                    .map(|e| e.label.clone()),
            },
            #[cfg(feature = "engine")]
            layout: self.layout.clone(),
        };
        Ok((Arc::new(tracking), LiveOutput::new(&self.replica, self.id)))
    }
}

impl Tracking {
    pub(crate) fn subscribe(
        self: &Arc<Self>,
        hold: &Hold,
        retained: Option<Arc<Retained>>,
    ) -> Subscription {
        Subscription {
            id: self.id,
            ended: hold.ended.clone(),
            lost: Default::default(),
            reader: Arc::new(Mutex::new(Some(Reader {
                tracking: self.clone(),
                initial: true,
                retained,
                window: OutputWindow::default(),
            }))),
        }
    }
}

// Only the ordered replica writer touches this state. It owns no sender
// back to the writer and holds no session credentials.
struct Reader {
    tracking: Arc<Tracking>,
    initial: bool,
    retained: Option<Arc<Retained>>,
    window: OutputWindow,
}

#[derive(Clone)]
pub(crate) struct Subscription {
    id: Id,
    ended: Retirement,
    /// The backlog dropped an update. A later delta has no base.
    lost: Arc<AtomicBool>,
    reader: Arc<Mutex<Option<Reader>>>,
}

impl Subscription {
    fn withdraw(&self) -> OutputChange {
        self.ended.claim();
        OutputChange::Withdraw(self.id, None)
    }
}

pub(super) struct Frame {
    bytes: Bytes,
    confirmed: u64,
    updates: Vec<(u32, Subscription)>,
    removed: Vec<Subscription>,
}

impl Replica {
    pub(crate) fn frame(
        &self,
        bytes: Bytes,
        mut updates: Vec<(u32, Subscription)>,
        removed: Vec<Subscription>,
    ) {
        updates.retain(|(_, sub)| !sub.lost.load(Ordering::Relaxed));
        if updates.is_empty() && removed.is_empty() {
            return;
        }
        self.queue(Work::Frame(Frame {
            bytes,
            confirmed: now(),
            updates,
            removed,
        }));
    }
}

impl Frame {
    /// The memory that the frame holds until the writer applies it. A frame
    /// that only withdraws windows is always kept.
    pub(super) fn bytes(&self) -> usize {
        if self.updates.is_empty() {
            return 0;
        }
        self.bytes.len() + self.updates.len() * size_of::<(u32, Subscription)>()
    }

    /// Withdraws the windows that the frame would have updated.
    pub(super) fn dropped(mut self) -> Self {
        for (_, sub) in self.updates.drain(..) {
            sub.lost.store(true, Ordering::Relaxed);
            self.removed.push(sub);
        }
        self.bytes = Bytes::new();
        self
    }

    pub(super) fn changes(self) -> Result<Vec<OutputChange>> {
        let mut changes = Vec::with_capacity(self.updates.len() + self.removed.len());
        if !self.updates.is_empty() {
            self.apply(&mut changes)?;
        }
        changes.extend(self.removed.iter().map(Subscription::withdraw));
        Ok(changes)
    }

    fn apply(&self, changes: &mut Vec<OutputChange>) -> Result<()> {
        let (mut message, generation) = ServerMessage::decode_positioned(&self.bytes)?;
        for (id, sub) in &self.updates {
            let mut state = sub.reader.lock().map_err(|_| "Output unavailable")?;
            let Some(reader) = state.as_mut() else {
                continue;
            };
            let change = match reader.apply(*id, &mut message, generation, self.confirmed) {
                Ok(change) => change,
                Err(_) => {
                    // A malformed delta cannot be a base for the next one.
                    *state = None;
                    sub.withdraw()
                }
            };
            changes.push(change);
        }
        Ok(())
    }
}

impl Reader {
    fn apply(
        &mut self,
        id: u32,
        message: &mut ServerMessage,
        generation: Option<u64>,
        confirmed: u64,
    ) -> Result<OutputChange> {
        let first = std::mem::take(&mut self.initial);
        if let Some(held) = self.retained.take() {
            restore_message(id, message, generation, &held)?;
        }
        let packet = Packet::take_rows(id, message, generation, first)?;
        let b = &self.tracking.binding;
        check_binding(packet.binding, &b.address, Some(b.plan), Some(b.view), true)?;
        let delivery = packet.labeled(&b.address, id, true)?;
        let t = &self.tracking;
        let projection = (t.named && crate::output::complete_projection(&delivery))
            .then(|| delivery.json["projection"].clone());
        let mut snapshot = self.window.apply(delivery)?;
        snapshot["instanceExistence"] = crate::json!(&b.existence);
        if let Some(projection) = projection {
            snapshot["projection"] = projection;
        }
        #[cfg(feature = "engine")]
        if let Some(layout) = &t.layout
            && !layout.accept(&mut snapshot)
        {
            return Ok(OutputChange::Withdraw(t.id, withdrawal(t.space, &snapshot)));
        }
        prepare(
            &HoldKey {
                id: t.id,
                space: t.space,
                checkpoint: t.checkpoint,
                confirmed,
                until: t.until.min(confirmed.saturating_add(t.lifetime)),
                preload: None,
            },
            snapshot,
        )
    }
}
