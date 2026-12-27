//! Reads across servers over `cf-peer/1` (XSPACE-16 to XSPACE-28). [`consumer`]
//! reads other servers' spaces for this server's viewers. The rest of this
//! module is the source side, which lets another server read exports of this
//! server's spaces on behalf of its viewers.
//!
//! The protocol only reads. A stream serves one viewer in one space, and the
//! viewer's role is capped at reader whatever it is in the space. The embedding
//! server owns the transport: it authenticates the consumer server, bounds how
//! many streams that server opens, and passes each stream to a
//! [`PeerAcceptor`].
//!
//! The consumer forwards the evidence of the session its viewer opened. That
//! evidence names neither the consumer nor the space, and has no expiry of its
//! own. A delegated session's evidence works until the delegation ends. The
//! evidence of a session on the viewer's own key has no end, so a consumer that
//! keeps it can read whatever that viewer can read on this server. Accept
//! streams only from servers of the same deployment.

mod evidence;
mod stream;

pub(crate) mod commits;
pub mod consumer;

use crate::http::HttpState;
use commonfabric_core_identity::MlDsa65Did;
use commonfabric_core_ir::plan::{ExecutablePlan, PlanHash, SubPlanTarget};
use std::{collections::BTreeSet, io, sync::Arc};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::mpsc,
};

/// The receiving half of a peer stream.
pub type Reader = Box<dyn AsyncRead + Send + Unpin>;
/// The sending half of a peer stream. Dropping it ends the stream.
pub type Writer = Box<dyn AsyncWrite + Send + Unpin>;

/// Serves the streams of its [`PeerAcceptor`] once attached with
/// [`crate::auth::Auth::with_peer_source`].
pub struct PeerSource {
    /// The identity on which the deployment's sessions open.
    server: MlDsa65Did,
    streams: mpsc::Receiver<(Reader, Writer)>,
}

/// Hands a [`PeerSource`] the streams of authenticated consumer servers.
#[derive(Clone)]
pub struct PeerAcceptor(mpsc::Sender<(Reader, Writer)>);

impl PeerSource {
    /// Accepts the evidence of sessions that a client opened on `server`: the
    /// identity in the challenge that the client signed (IDENT-30).
    pub fn new(server: MlDsa65Did) -> (PeerAcceptor, Self) {
        let (send, streams) = mpsc::channel(32);
        (PeerAcceptor(send), Self { server, streams })
    }
}

impl PeerAcceptor {
    /// Serves one stream until either side ends it. Fails once the server has
    /// stopped.
    pub async fn accept(
        &self,
        reader: impl AsyncRead + Send + Unpin + 'static,
        writer: impl AsyncWrite + Send + Unpin + 'static,
    ) -> io::Result<()> {
        self.0
            .send((Box::new(reader), Box::new(writer)))
            .await
            .map_err(|_| io::ErrorKind::ConnectionAborted.into())
    }
}

/// Serves `source`'s streams until the server stops.
pub(crate) async fn serve(state: Arc<HttpState>, mut source: PeerSource) {
    while let Some(Some((reader, writer))) = state
        .stopping
        .run_until_cancelled(source.streams.recv())
        .await
    {
        let (served, server) = (state.clone(), source.server.clone());
        state.connections.spawn(async move {
            if let Err(error) = stream::serve(served, server, reader, writer).await {
                crate::auth::log_error("Peer stream failed", error);
            }
        });
    }
}

/// The plans that `plan` cannot be verified without.
fn imports(plan: &ExecutablePlan) -> BTreeSet<PlanHash> {
    let targets = plan.sub_plans.values().map(|sub| &sub.target);
    targets
        .filter_map(|target| match target {
            SubPlanTarget::Plan { hash } => Some(*hash),
            SubPlanTarget::Reference { .. } => None,
        })
        .collect()
}
