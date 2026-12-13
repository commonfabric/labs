//! Drives the durable outbox from host ticks and connector notifications.

pub mod http;
pub mod model;

use std::{
    collections::BTreeMap,
    panic::{AssertUnwindSafe, catch_unwind},
};

use commonfabric_core_exec::outbox::{
    Failure, OutboxCheck, OutboxResponse, RequestId, SinkId, SinkSpec, State, can_resume, recover,
};
use commonfabric_core_store::{
    binding::Store,
    events::{AdmissionConfig, EventAdmission},
    outbox::{Egress, Outbox, Request},
};
use tokio::sync::mpsc::{Receiver, error::TryRecvError};
use tokio_util::sync::CancellationToken;

use crate::{HostResult, auth::did, queue::journal};

/// The complete connector input. Credentials belong to connector configuration.
pub struct Delivery<'a> {
    pub sink_id: SinkId,
    pub idempotency_key: RequestId,
    pub bytes: &'a [u8],
    pub now_ms: i64,
    pub expires_at_ms: i64,
    pub cancellation: CancellationToken,
}

/// Deferred connectors send chunks in order, then one terminal frame.
/// Closing the channel before the terminal frame is a transport failure.
pub enum Frame {
    Chunk(Vec<u8>),
    End(Result<Vec<u8>, Failure>),
}

/// Result of advancing a deferred request on a host tick.
#[derive(Debug, Eq, PartialEq)]
pub enum Progress {
    Pending,
    Chunk(Vec<u8>, commonfabric_core_kernel::Label),
    End,
}

/// Immediate result or a bounded channel driven by an asynchronous connector.
pub enum Reply {
    Immediate(Result<Vec<u8>, Failure>),
    Deferred(Receiver<Frame>),
}

/// A connector is bound to one immutable destination. Parsing and decoding
/// run at the boundary before sending and before accepting a typed result.
pub trait Connector {
    fn sink_id(&self) -> SinkId;
    fn accepts(&self, bytes: &[u8]) -> bool;
    fn send(&mut self, delivery: Delivery<'_>) -> Reply;
    fn decodes(&self, bytes: &[u8]) -> bool;

    /// True when chunks are display previews of a complete encoded end frame.
    /// Otherwise the chunks and the end frame form one concatenated response.
    fn complete_end_frame(&self) -> bool {
        false
    }
}

/// Protocol boundaries for host instrumentation and crash testing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Step {
    Verified,
    Reserved,
    Sent,
    Recorded,
    Delivered,
}

struct InFlight {
    request: Request,
    cancellation: CancellationToken,
    frames: Receiver<Frame>,
    bytes: Vec<u8>,
    limit: usize,
    complete_end_frame: bool,
}

impl Drop for InFlight {
    fn drop(&mut self) {
        self.cancellation.cancel();
    }
}

/// One dispatcher per space writer. A tick releases eligible requests and
/// checks deadlines. The host drains deferred channels with `next_frame`.
pub struct OutboxDispatcher {
    outbox: Outbox,
    sinks: BTreeMap<SinkId, SinkSpec>,
    active: BTreeMap<RequestId, InFlight>,
}

impl OutboxDispatcher {
    /// Reconciles the journal before making pending work available. An
    /// interrupted non-idempotent attempt is fenced even if access was revoked.
    pub fn open(store: Store, sinks: BTreeMap<SinkId, SinkSpec>) -> HostResult<Self> {
        let (bound, append) = journal(&store)?;
        let admission = EventAdmission::open(store, AdmissionConfig::default(), bound, append)?;
        let mut outbox = Outbox::open(admission)?;
        for id in outbox.ready()? {
            recover(&mut outbox, id, &sinks)?;
        }
        Ok(Self {
            outbox,
            sinks,
            active: BTreeMap::new(),
        })
    }

    pub fn outbox(&self) -> &Outbox {
        &self.outbox
    }

    /// Provides the exclusive writer for sequencing and policy changes between turns.
    pub fn store_mut(&mut self) -> &mut Store {
        self.outbox.store_mut()
    }

    pub fn into_store(self) -> Store {
        self.outbox.into_store()
    }

    pub fn sinks_mut(&mut self) -> &mut BTreeMap<SinkId, SinkSpec> {
        &mut self.sinks
    }

    pub fn cancel(&mut self, id: RequestId) -> HostResult<bool> {
        if !self.outbox.cancel(id)? {
            return Ok(false);
        }
        if let Some(active) = self.active.get(&id) {
            active.cancellation.cancel();
        }
        Ok(true)
    }

    pub fn dispatch(&mut self, connector: &mut dyn Connector, now: i64) -> HostResult<()> {
        self.dispatch_with(connector, now, |_, _| {})
    }

    /// Advances each ready request for this connector at most once per tick.
    pub fn dispatch_with(
        &mut self,
        connector: &mut dyn Connector,
        now: i64,
        mut observe: impl FnMut(RequestId, Step),
    ) -> HostResult<()> {
        for id in self.outbox.ready()? {
            if let Some(active) = self.active.get(&id) {
                if active.request.sink_id == connector.sink_id()
                    && now >= active.request.expires_at_ms
                {
                    let active = self.active.remove(&id).unwrap();
                    active.cancellation.cancel();
                    self.finish(
                        &active.request,
                        Err(Failure::Timeout),
                        connector,
                        now,
                        &mut observe,
                    )?;
                }
                continue;
            }
            let Some(mut request) = recover(&mut self.outbox, id, &self.sinks)? else {
                continue;
            };
            if request.sink_id != connector.sink_id() {
                continue;
            }
            let check = OutboxCheck {
                sinks: &self.sinks,
                subject: did,
            };
            let verified = check
                .verify(self.outbox.store(), &request, now)
                .and_then(|_| {
                    catch_unwind(AssertUnwindSafe(|| {
                        connector.accepts(&request.payload_bytes)
                    }))
                    .unwrap_or(false)
                    .then_some(())
                    .ok_or(Failure::Destination)
                });
            if let Err(reason) = verified {
                self.outbox
                    .settle(&request, OutboxResponse::Error(reason))?;
                continue;
            }
            observe(id, Step::Verified);
            if request.state == State::Pending {
                self.outbox.reserve(&request, now)?;
                request.attempt += 1;
                request.state = State::Reserved;
            }
            observe(id, Step::Reserved);
            let cancellation = CancellationToken::new();
            let reply = catch_unwind(AssertUnwindSafe(|| {
                connector.send(Delivery {
                    sink_id: request.sink_id,
                    idempotency_key: id,
                    bytes: &request.payload_bytes,
                    now_ms: now,
                    expires_at_ms: request.expires_at_ms,
                    cancellation: cancellation.clone(),
                })
            }))
            .unwrap_or(Reply::Immediate(Err(Failure::Connector)));
            observe(id, Step::Sent);
            match reply {
                Reply::Immediate(result) => {
                    self.finish(&request, result, connector, now, &mut observe)?
                }
                Reply::Deferred(frames) => {
                    self.active.insert(
                        id,
                        InFlight {
                            cancellation,
                            frames,
                            bytes: Vec::new(),
                            limit: self.sinks[&request.sink_id].max_response_bytes,
                            complete_end_frame: connector.complete_end_frame(),
                            request,
                        },
                    );
                }
            }
        }
        Ok(())
    }

    /// Consumes at most one available frame without holding up the space
    /// writer. The response label applies to each chunk before publication.
    pub fn next_frame(
        &mut self,
        id: RequestId,
        connector: &dyn Connector,
        now: i64,
    ) -> HostResult<Progress> {
        let active = self.active.get_mut(&id).ok_or("No pending connector")?;
        if active.request.sink_id != connector.sink_id() {
            return Err("Wrong connector".into());
        }
        let result = if now >= active.request.expires_at_ms {
            active.cancellation.cancel();
            Err(Failure::Timeout)
        } else {
            match active.frames.try_recv() {
                Ok(Frame::Chunk(bytes) | Frame::End(Ok(bytes)))
                    if bytes.len() > active.limit.saturating_sub(active.bytes.len()) =>
                {
                    active.cancellation.cancel();
                    Err(Failure::Decode)
                }
                Ok(Frame::Chunk(chunk)) => {
                    active.bytes.extend_from_slice(&chunk);
                    return Ok(Progress::Chunk(
                        chunk,
                        active.request.binding.response_label.clone(),
                    ));
                }
                Ok(Frame::End(result)) if active.complete_end_frame => result,
                Ok(Frame::End(result)) => result.map(|tail| {
                    active.bytes.extend(tail);
                    std::mem::take(&mut active.bytes)
                }),
                Err(TryRecvError::Disconnected) => Err(Failure::Closed),
                Err(TryRecvError::Empty) => return Ok(Progress::Pending),
            }
        };
        let active = self.active.remove(&id).unwrap();
        self.finish(&active.request, result, connector, now, &mut |_, _| {})?;
        Ok(Progress::End)
    }

    fn finish(
        &mut self,
        request: &Request,
        result: Result<Vec<u8>, Failure>,
        connector: &dyn Connector,
        now: i64,
        observe: &mut impl FnMut(RequestId, Step),
    ) -> HostResult<()> {
        let id = request.request_id;
        let response = match result {
            Ok(bytes)
                if self
                    .sinks
                    .get(&request.sink_id)
                    .is_some_and(|sink| bytes.len() <= sink.max_response_bytes)
                    && catch_unwind(AssertUnwindSafe(|| connector.decodes(&bytes)))
                        .unwrap_or(false) =>
            {
                OutboxResponse::Ok(bytes)
            }
            Ok(_) => OutboxResponse::Error(Failure::Decode),
            Err(reason) => OutboxResponse::Error(reason),
        };
        let retry = matches!(
            response,
            OutboxResponse::Error(Failure::Timeout | Failure::Closed | Failure::Connector)
        ) && can_resume(request, &self.sinks)
            && now < request.expires_at_ms
            && request.attempt <= self.sinks[&request.sink_id].max_retries;
        self.outbox.record(
            request,
            Egress {
                response,
                recorded_at_ms: now,
                retry,
            },
        )?;
        observe(id, Step::Recorded);
        if !retry {
            recover(&mut self.outbox, id, &self.sinks)?;
            observe(id, Step::Delivered);
        }
        Ok(())
    }
}
