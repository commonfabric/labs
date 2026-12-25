//! Authenticated, multiplexed RPC between pinned native server principals.
//! The host owns space routing, admission, clocks and the single writer.

mod client;
mod federation;
pub mod membership;
pub mod topology;
pub mod watch;
pub use federation::Control;
mod node;
mod wire;

pub(crate) use client::WeakPeer;
pub use client::{Peer, Pending, RemoteMirror};
pub use node::{
    Access, Incoming, Notice, Publication, Query, Reply, Request, RevocationLease,
    RevocationMirror, Revoked,
};
pub use wire::Kind;

use commonfabric_core_exec::remote::{Failure, Missing};

commonfabric_core_store::fence_mldsa65!(Identity);

fn disconnected<T>(_: T) -> Failure {
    Failure::Unavailable(Missing::Unreachable)
}

fn invalid<T>(_: T) -> Failure {
    Failure::Refusal
}

/// Topology errors mark a mounted input Unavailable(Error). They are
/// distinct from the authority denying a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeerError {
    Refusal,
    Limit(&'static str),
    Unavailable(Missing),
    TopologyError,
}
pub type PeerResult<T> = Result<T, PeerError>;

impl From<Failure> for PeerError {
    fn from(error: Failure) -> Self {
        match error {
            Failure::Refusal => Self::Refusal,
            Failure::Limit(limit) => Self::Limit(limit),
            Failure::Unavailable(m) => Self::Unavailable(m),
        }
    }
}

impl From<commonfabric_core_ir::plan::UnavailableReason> for PeerError {
    fn from(_: commonfabric_core_ir::plan::UnavailableReason) -> Self {
        Self::TopologyError
    }
}

// Single-stage executor APIs only distinguish unavailable bindings from denials.
impl From<PeerError> for Failure {
    fn from(error: PeerError) -> Self {
        match error {
            PeerError::Refusal => Self::Refusal,
            PeerError::Limit(limit) => Self::Limit(limit),
            PeerError::Unavailable(m) => Self::Unavailable(m),
            PeerError::TopologyError => Self::Unavailable(Missing::Binding),
        }
    }
}
