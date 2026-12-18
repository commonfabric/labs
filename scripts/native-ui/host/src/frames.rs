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

type Slot = Arc<Mutex<Option<Value>>>;

pub(crate) struct Publisher {
    slot: Slot,
    ready: mpsc::SyncSender<()>,
}

pub struct Frames {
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
        Frames { slot, ready: rx },
    )
}

impl Publisher {
    pub(crate) fn publish(&self, mut value: Value) -> Result<(), &'static str> {
        let mut slot = self.slot.lock().map_err(|_| "Frame unavailable")?;
        // Preserve an unread refusal if a live update wins the race to draw.
        if let Some(error) = slot.as_ref().and_then(|old| old.get("actionError"))
            && value.is_object()
            && value.get("actionError").is_none()
        {
            value["actionError"] = error.clone();
        }
        if slot.replace(value).is_none() {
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
        self.slot.lock().ok()?.take()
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
    fn withdrawn_stream_discards_pending_snapshot() {
        let (tx, frames) = channel();
        tx.publish(Value::from("private")).unwrap();
        drop(tx);
        assert_eq!(frames.try_recv(), Err(TryRecvError::Disconnected));
        assert_eq!(frames.recv(), Err(RecvError));
    }
}
