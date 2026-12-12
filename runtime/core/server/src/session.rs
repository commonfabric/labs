//! Connection identity, sequence numbering, and bounded outbound delivery.

use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
};

use commonfabric_core_abi::source::SourceMessage;
use commonfabric_core_store::events::PrincipalId;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};
use tokio_util::sync::CancellationToken;

use crate::protocol::{Identifier, ServerMessage};

/// A connection identifier unique within the space worker.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct SessionId(pub u64);

/// The authenticated identity passed into the core with each request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ActingSession {
    pub id: SessionId,
    pub principal: PrincipalId,
}

pub(crate) struct Session {
    pub acting: ActingSession,
    pub finished: CancellationToken,
    pub closed: CancellationToken,
    busy: Mutex<HashSet<Identifier>>,
    output: Mutex<Output>,
    _slot: OwnedSemaphorePermit,
}

struct Output {
    seq: u64,
    messages: mpsc::Sender<Outbound>,
    bytes: Arc<Semaphore>,
}

pub(crate) struct Outbound {
    pub bytes: Vec<u8>,
    _budget: OwnedSemaphorePermit,
}

impl Session {
    pub fn new(
        acting: ActingSession,
        max_messages: usize,
        max_bytes: usize,
        slot: OwnedSemaphorePermit,
    ) -> (Arc<Self>, mpsc::Receiver<Outbound>) {
        let (messages, receiver) = mpsc::channel(max_messages);
        let session = Arc::new(Self {
            acting,
            finished: CancellationToken::new(),
            closed: CancellationToken::new(),
            busy: Mutex::default(),
            output: Mutex::new(Output {
                seq: 0,
                messages,
                bytes: Arc::new(Semaphore::new(max_bytes)),
            }),
            _slot: slot,
        });
        (session, receiver)
    }

    pub fn depends_on_busy(&self, dependencies: &[Identifier]) -> bool {
        let busy = self.busy.lock().expect("busy event lock");
        dependencies.iter().any(|id| busy.contains(id))
    }

    pub fn clear_busy(&self, id: &[u8]) {
        self.busy.lock().expect("busy event lock").remove(id);
    }

    /// Records a busy outcome and reports when the session must reconnect.
    pub fn mark_busy(&self, id: &[u8], limit: usize) -> bool {
        let mut busy = self.busy.lock().expect("busy event lock");
        if busy.len() >= limit {
            return !busy.contains(id);
        }
        busy.insert(id.to_vec());
        false
    }

    pub fn send(&self, mut message: ServerMessage) {
        self.deliver(|seq| {
            message.set_sequence(seq);
            message.encode().ok()
        });
    }

    /// Source replies share the transport sequence and outbound limits with views.
    pub fn send_source(&self, mut message: SourceMessage) {
        self.deliver(|seq| {
            match &mut message {
                SourceMessage::SourceReply { seq: n, .. }
                | SourceMessage::SavePatternResult { seq: n, .. } => *n = seq,
                _ => return None,
            }
            message.encode()
        });
    }

    fn deliver(&self, encode: impl FnOnce(u64) -> Option<Vec<u8>>) {
        let mut output = self.output.lock().expect("session output lock");
        if self.closed.is_cancelled() {
            return;
        }
        let Some(seq) = output.seq.checked_add(1) else {
            self.closed.cancel();
            return;
        };
        let Some(bytes) = encode(seq) else {
            eprintln!(
                "Invalid delivery from the space core for session {}",
                self.acting.id.0
            );
            self.closed.cancel();
            return;
        };
        let Ok(budget) = output
            .bytes
            .clone()
            .try_acquire_many_owned(bytes.len() as u32)
        else {
            self.closed.cancel();
            return;
        };
        let outbound = Outbound {
            bytes,
            _budget: budget,
        };
        if output.messages.try_send(outbound).is_ok() {
            output.seq = seq;
        } else {
            // Reconnect resumes from the client's last confirmed positions.
            self.closed.cancel();
        }
    }
}
