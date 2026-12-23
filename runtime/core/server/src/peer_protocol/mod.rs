//! The source side of `cf-peer/1`: lets another server read exports of this
//! server's spaces on behalf of its viewers (XSPACE-16 to XSPACE-28).
//!
//! The protocol only reads. A stream serves one viewer in one space, and the
//! viewer's role is capped at reader whatever it is in the space. The embedding
//! server owns the transport: it authenticates the consumer server, bounds how
//! many streams that server opens, and passes each stream to a
//! [`PeerAcceptor`].
//!
//! The consumer forwards the evidence of the session its viewer opened. That
//! evidence names neither the consumer nor the space, and does not expire, so
//! a consumer can read whatever its viewers can read on this server for as long
//! as it keeps the evidence. Accept streams only from servers of the same
//! deployment.

mod evidence;
mod stream;

pub(crate) mod commits;

use crate::http::HttpState;
use commonfabric_core_identity::MlDsa65Did;
use std::{io, sync::Arc};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::mpsc,
};

type Reader = Box<dyn AsyncRead + Send + Unpin>;
type Writer = Box<dyn AsyncWrite + Send + Unpin>;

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
