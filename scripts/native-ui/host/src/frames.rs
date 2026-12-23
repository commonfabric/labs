//! A renderer consumes complete snapshots. The session must remain able to
//! process revocation while the renderer is busy or suspended.
use serde_json::Value;
use std::{
    sync::{
        Arc, Mutex,
        mpsc::{self, RecvError, RecvTimeoutError, TryRecvError, TrySendError},
    },
    time::Duration,
};

struct Pending {
    value: Value,
    // Invalidation can race a renderer waking up from a background wait.
    retained: Option<(super::Replica, commonfabric_core_client::StoredLease, Value)>,
}

type Slot = Arc<Mutex<Option<Pending>>>;

pub(crate) struct Publisher {
    slot: Slot,
    ready: mpsc::SyncSender<()>,
}

pub struct Frames {
    pub(super) end: Option<super::EndSignal>,
    slot: Slot,
    ready: mpsc::Receiver<()>,
}

pub(crate) fn channel() -> (Publisher, Frames) {
    let slot = Slot::default();
    let (tx, rx) = mpsc::sync_channel(1);
    (
        Publisher {
            slot: slot.clone(),
            ready: tx,
        },
        Frames {
            slot,
            ready: rx,
            end: None,
        },
    )
}

impl Publisher {
    pub(crate) fn publish(&self, value: Value) -> Result<(), &'static str> {
        self.replace(value, None)
    }

    pub(crate) fn stored(
        &self,
        value: Value,
        replica: super::Replica,
        lease: commonfabric_core_client::StoredLease,
        fallback: Value,
    ) -> Result<(), &'static str> {
        self.replace(value, Some((replica, lease, fallback)))
    }

    fn replace(
        &self,
        mut value: Value,
        retained: Option<(super::Replica, commonfabric_core_client::StoredLease, Value)>,
    ) -> Result<(), &'static str> {
        let mut slot = self.slot.lock().map_err(|_| "Frame unavailable")?;
        if Arc::strong_count(&self.slot) == 1 {
            return Err("Renderer unavailable");
        }
        // Preserve an unread refusal if a live update wins the race to draw.
        if let Some(error) = slot.as_ref().and_then(|old| old.value.get("actionError"))
            && value["status"] != "reconnecting"
            && retained.is_none()
            && value.is_object()
            && value.get("actionError").is_none()
        {
            value["actionError"] = error.clone();
        }
        // An explicit `null` drops an unread notice. Renderers never see it.
        if value.get("actionError").is_some_and(Value::is_null)
            && let Some(frame) = value.as_object_mut()
        {
            frame.remove("actionError");
        }
        if slot.replace(Pending { value, retained }).is_none() {
            self.ready.try_send(()).map_err(|e| match e {
                TrySendError::Disconnected(_) => "Renderer unavailable",
                TrySendError::Full(_) => "Duplicate notification",
            })?;
        }
        Ok(())
    }
}

impl Drop for Publisher {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.slot.lock() {
            slot.take();
        }
    }
}

impl Frames {
    fn take(&self) -> Option<Value> {
        let pending = self.slot.lock().ok()?.take()?;
        if let Some((replica, lease, fallback)) = pending.retained
            && !lease.is_current(&replica)
        {
            return self.active().then_some(fallback);
        }
        self.active().then_some(pending.value)
    }

    fn active(&self) -> bool {
        !self.end.as_ref().is_some_and(|s| s.borrow().is_some())
    }

    pub fn recv(&self) -> Result<Value, RecvError> {
        self.ready.recv()?;
        self.take().ok_or(RecvError)
    }

    pub fn recv_timeout(&self, timeout: Duration) -> Result<Value, RecvTimeoutError> {
        self.ready.recv_timeout(timeout)?;
        self.take().ok_or(RecvTimeoutError::Disconnected)
    }

    pub fn try_recv(&self) -> Result<Value, TryRecvError> {
        self.ready.try_recv()?;
        self.take().ok_or(TryRecvError::Disconnected)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_renderer_gets_latest_then_can_keep_reading() {
        let (tx, frames) = channel();
        for i in 1..=32 {
            tx.publish(Value::from(i)).unwrap();
        }
        assert_eq!(frames.recv().unwrap(), 32);
        assert_eq!(frames.try_recv(), Err(TryRecvError::Empty));
        tx.publish(Value::from(33)).unwrap();
        assert_eq!(frames.recv_timeout(Duration::ZERO).unwrap(), 33);
    }

    #[test]
    fn renderer_closed_with_an_unread_frame() {
        let (tx, frames) = channel();
        tx.publish(Value::Null).unwrap();
        drop(frames);
        assert!(tx.publish(Value::Null).is_err());
    }

    #[test]
    fn refusal_survives_coalescing_once() {
        let (tx, frames) = channel();
        tx.publish(serde_json::json!({"actionError":"Action refused","root":1}))
            .unwrap();
        tx.publish(serde_json::json!({"root":2})).unwrap();
        assert_eq!(
            frames.recv().unwrap(),
            serde_json::json!({"root":2,"actionError":"Action refused"})
        );
        tx.publish(serde_json::json!({"root":3})).unwrap();
        assert!(frames.recv().unwrap().get("actionError").is_none());
    }

    #[test]
    fn null_drops_an_unread_notice_and_its_key() {
        let (tx, frames) = channel();
        tx.publish(serde_json::json!({"actionError":"Checking","root":1}))
            .unwrap();
        tx.publish(serde_json::json!({"actionError":null,"root":2}))
            .unwrap();
        assert_eq!(frames.recv().unwrap(), serde_json::json!({"root":2}));
    }

    #[test]
    fn disconnect_replaces_unread_controls_and_errors() {
        let (tx, frames) = channel();
        tx.publish(serde_json::json!({"actionError":"Action refused","root":{"action":"old"}}))
            .unwrap();
        let clear = serde_json::json!({"status":"reconnecting"});
        tx.publish(clear.clone()).unwrap();
        assert_eq!(frames.try_recv().unwrap(), clear);
    }

    #[test]
    fn withdrawn_stream_discards_pending_snapshot() {
        let (tx, frames) = channel();
        tx.publish(Value::from("private")).unwrap();
        drop(tx);
        assert_eq!(frames.try_recv(), Err(TryRecvError::Disconnected));
        assert_eq!(frames.recv(), Err(RecvError));
    }
}
