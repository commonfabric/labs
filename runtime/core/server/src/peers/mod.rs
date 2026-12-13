//! Authenticated, multiplexed RPC between pinned native server principals.
//! The host owns space routing, admission, clocks and the single writer.

mod client;
pub mod host;
mod node;
mod wire;

pub use client::{Peer, Pending, RemoteMirror};
pub use host::{Node, PeerPool};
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
