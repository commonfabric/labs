//! In-memory display of a pending response (EFFECT-31 through EFFECT-36).
//! Only the request owner receives a completion. The committed row replaces
//! the last display value through ordinary subscription delivery.

use std::collections::BTreeMap;

use commonfabric_core_ir::plan::HoleId;
use commonfabric_core_kernel::{Clearance, Label, LabelDictionary, TimedLabel};

use crate::{Refusal, render::InstanceRef};

/// The outbox request key or the corresponding derived request digest.
pub type StreamId = [u8; 32];

/// A mounted text hole in the host's subscription namespace.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct StreamTarget {
    pub subscription: u32,
    pub instance: InstanceRef,
    pub hole: HoleId,
}

/// Bounds and authority captured at issue time.
pub struct StreamRequest {
    pub id: StreamId,
    pub response_label: Label,
    pub max_response_bytes: usize,
    pub expires_at_ms: i64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StreamError {
    TooLarge,
    InvalidUtf8,
    LabelMismatch,
    Connector,
    Expired,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StreamState {
    Open,
    Ended,
    Canceled,
    Failed(StreamError),
}

/// One input for the owner's settlement transaction. Only a successful
/// end carries bytes, including any tail supplied by the terminal frame.
#[derive(Debug, Eq, PartialEq)]
#[must_use]
pub struct StreamCompletion {
    pub id: StreamId,
    pub response_label: Label,
    pub state: StreamState,
    pub bytes: Option<Vec<u8>>,
}

/// One eligible delivery. Kind 7 and BrowserCore::stream replace the hole
/// with `text`. An incremental renderer can instead use `chunk` when present.
/// A replay or reset always replaces the entire value.
pub struct StreamFrame<'a> {
    pub target: &'a StreamTarget,
    pub text: &'a str,
    pub chunk: Option<&'a str>,
}

/// The current release snapshot. Supply the space's dictionary advanced
/// to the current policy and grants, and fresh viewer and display clearances
/// for mounted subscriptions. Allocate session sequence numbers only in send.
pub struct Displays<'a> {
    pub now_ms: i64,
    pub labels: &'a mut LabelDictionary,
    pub clearances: &'a BTreeMap<u32, (Clearance, Clearance)>,
    pub send: &'a mut dyn FnMut(StreamFrame<'_>),
}

impl Displays<'_> {
    fn allows(&mut self, target: &StreamTarget, label: &TimedLabel) -> bool {
        self.clearances
            .get(&target.subscription)
            .is_some_and(|(viewer, display)| {
                self.labels.can_access_id(viewer, label) == Ok(true)
                    && self.labels.can_access_id(display, label) == Ok(true)
            })
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Mount {
    // A disconnected or denied binding requires a fresh mount. Retaining
    // its address lets a superseding request find the old owner meanwhile.
    Inactive,
    Waiting,
    Showing,
}

struct Live {
    request: StreamRequest,
    label: TimedLabel,
    targets: BTreeMap<StreamTarget, Mount>,
    text: String,
    partial: Vec<u8>,
}

impl Live {
    fn mount(&mut self, target: StreamTarget, displays: &mut Displays<'_>) {
        let state = if !displays.allows(&target, &self.label) {
            Mount::Inactive
        } else if self.text.is_empty() {
            Mount::Waiting
        } else {
            (displays.send)(StreamFrame {
                target: &target,
                text: &self.text,
                chunk: None,
            });
            Mount::Showing
        };
        self.targets.insert(target, state);
    }

    /// Retains up to three bytes of an incomplete UTF-8 scalar between parts.
    fn append(&mut self, bytes: &[u8], end: bool) -> Result<(), StreamError> {
        let remaining = self.request.max_response_bytes - self.text.len() - self.partial.len();
        if bytes.len() > remaining {
            return Err(StreamError::TooLarge);
        }
        let mut joined;
        let bytes = if self.partial.is_empty() {
            bytes
        } else {
            joined = std::mem::take(&mut self.partial);
            joined.extend_from_slice(bytes);
            &joined
        };
        match std::str::from_utf8(bytes) {
            Ok(text) => self.text.push_str(text),
            Err(error) if !end && error.error_len().is_none() => {
                let (prefix, partial) = bytes.split_at(error.valid_up_to());
                self.text
                    .push_str(std::str::from_utf8(prefix).expect("validated prefix"));
                self.partial.extend_from_slice(partial);
            }
            Err(_) => return Err(StreamError::InvalidUtf8),
        }
        Ok(())
    }

    fn deliver(&mut self, start: usize, displays: &mut Displays<'_>) {
        for (target, mount) in &mut self.targets {
            if *mount == Mount::Inactive {
                continue;
            }
            if !displays.allows(target, &self.label) {
                *mount = Mount::Inactive;
                continue;
            }
            (displays.send)(StreamFrame {
                target,
                text: &self.text,
                chunk: Some(&self.text[start..]),
            });
            *mount = Mount::Showing;
        }
    }

    fn finish(self, state: StreamState, displays: &mut Displays<'_>) -> StreamCompletion {
        if state != StreamState::Ended {
            for (target, mount) in &self.targets {
                if *mount == Mount::Showing && displays.allows(target, &self.label) {
                    (displays.send)(StreamFrame {
                        target,
                        text: "",
                        chunk: None,
                    });
                }
            }
        }
        StreamCompletion {
            id: self.request.id,
            response_label: self.request.response_label,
            state,
            bytes: (state == StreamState::Ended).then(|| self.text.into_bytes()),
        }
    }
}

/// Active requests in one mount namespace. The host serializes connector
/// frames in channel order and assigns each new request a fresh ID.
#[derive(Default)]
pub struct Streams {
    active: BTreeMap<StreamId, Live>,
}

impl Streams {
    /// Returns the live state. Terminal states move into the completion.
    pub fn state(&self, id: StreamId) -> Option<StreamState> {
        self.active.contains_key(&id).then_some(StreamState::Open)
    }

    fn owner(&self, target: &StreamTarget) -> Option<StreamId> {
        self.active.iter().find_map(|(&id, live)| {
            live.targets
                .keys()
                .any(|other| other.instance == target.instance && other.hole == target.hole)
                .then_some(id)
        })
    }

    /// Supersedes the request for this hole only after validating the new
    /// binding. The owner can stop the old connector using the returned ID.
    pub fn open(
        &mut self,
        request: StreamRequest,
        target: StreamTarget,
        displays: &mut Displays<'_>,
    ) -> Result<Option<StreamCompletion>, Refusal> {
        if self.active.contains_key(&request.id) || displays.now_ms >= request.expires_at_ms {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            });
        }
        let label = displays
            .labels
            .intern(request.response_label.clone())
            .map_err(|_| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })?;
        let previous = self.owner(&target).map(|id| {
            let mut old = self.active.remove(&id).expect("active owner");
            // A reset caused by a confidential replacement can itself
            // reveal the replacement. Require clearance for both labels.
            old.targets.retain(|t, _| displays.allows(t, &label));
            old.finish(StreamState::Canceled, displays)
        });
        let mut live = Live {
            request,
            label,
            targets: BTreeMap::new(),
            text: String::new(),
            partial: Vec::new(),
        };
        live.mount(target, displays);
        self.active.insert(live.request.id, live);
        Ok(previous)
    }

    /// Binds a late or reconnected mount, replacing any previously displayed
    /// prefix. Repeat on policy changes to refresh eligibility (CLIENT-21).
    pub fn mount(
        &mut self,
        id: StreamId,
        target: StreamTarget,
        displays: &mut Displays<'_>,
    ) -> Result<(), Refusal> {
        if self.owner(&target).is_some_and(|owner| owner != id) {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            });
        }
        let live = self.active.get_mut(&id).ok_or_else(|| {
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::Missing
        })?;
        if displays.now_ms >= live.request.expires_at_ms {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            });
        }
        live.mount(target, displays);
        Ok(())
    }

    /// Accepts one connector part. Only terminal errors yield a settlement.
    pub fn chunk(
        &mut self,
        id: StreamId,
        bytes: &[u8],
        response_label: &Label,
        displays: &mut Displays<'_>,
    ) -> Option<StreamCompletion> {
        let live = self.active.get_mut(&id)?;
        let start = live.text.len();
        let error = if displays.now_ms >= live.request.expires_at_ms {
            StreamError::Expired
        } else if response_label != &live.request.response_label {
            StreamError::LabelMismatch
        } else if let Err(error) = live.append(bytes, false) {
            error
        } else {
            if live.text.len() != start {
                live.deliver(start, displays);
            }
            return None;
        };
        self.finish(id, StreamState::Failed(error), displays)
    }

    /// Consumes the terminal frame exactly once, including its final bytes.
    pub fn end(
        &mut self,
        id: StreamId,
        tail: Result<&[u8], StreamError>,
        displays: &mut Displays<'_>,
    ) -> Option<StreamCompletion> {
        let mut live = self.active.remove(&id)?;
        let state = if displays.now_ms >= live.request.expires_at_ms {
            StreamState::Failed(StreamError::Expired)
        } else {
            match tail.and_then(|bytes| live.append(bytes, true)) {
                Ok(()) => StreamState::Ended,
                Err(error) => StreamState::Failed(error),
            }
        };
        Some(live.finish(state, displays))
    }

    fn finish(
        &mut self,
        id: StreamId,
        state: StreamState,
        displays: &mut Displays<'_>,
    ) -> Option<StreamCompletion> {
        Some(self.active.remove(&id)?.finish(state, displays))
    }

    /// Discards partial bytes and resets still-cleared mounts.
    pub fn cancel(
        &mut self,
        id: StreamId,
        displays: &mut Displays<'_>,
    ) -> Option<StreamCompletion> {
        self.finish(id, StreamState::Canceled, displays)
    }

    /// Suspends delivery until remount, permanent close or the deadline.
    pub fn disconnect(&mut self, subscription: u32) {
        for live in self.active.values_mut() {
            for (target, mount) in &mut live.targets {
                if target.subscription == subscription {
                    *mount = Mount::Inactive;
                }
            }
        }
    }

    /// Cancels a request when its last consumer closes permanently.
    pub fn close(
        &mut self,
        subscription: u32,
        displays: &mut Displays<'_>,
    ) -> Vec<StreamCompletion> {
        self.active
            .extract_if(.., |_, live| {
                live.targets
                    .retain(|target, _| target.subscription != subscription);
                live.targets.is_empty()
            })
            .map(|(_, live)| live.finish(StreamState::Canceled, displays))
            .collect()
    }

    /// Enforces deadlines even when a connector sends no more parts.
    pub fn expire(&mut self, displays: &mut Displays<'_>) -> Vec<StreamCompletion> {
        let now = displays.now_ms;
        self.active
            .extract_if(.., |_, live| now >= live.request.expires_at_ms)
            .map(|(_, live)| live.finish(StreamState::Failed(StreamError::Expired), displays))
            .collect()
    }
}
