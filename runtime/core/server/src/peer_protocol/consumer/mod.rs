//! The consumer side of `cf-peer/1`: reads exports of spaces on other servers
//! for this server's viewers.
//!
//! A space turn looks images up in memory and never waits. What it lacks is
//! fetched by one task for each stream, which holds no turn, permit or lock
//! while it waits for the network. The embedding server supplies the streams,
//! and says which server has each space, through a [`PeerConnector`].

mod images;
mod link;

use super::{Reader, Writer};
use crate::directory::remote::{Arrivals, ImageKey, RemoteLookup, RemoteView};
use commonfabric_core_abi::peer::ForwardedSession;
use commonfabric_core_exec::space_instance::PrincipalId;
use futures_util::{future::BoxFuture, stream::BoxStream};
use images::{Cache, Start};
use std::{
    io,
    sync::{Arc, Mutex, MutexGuard, OnceLock},
};
use tokio::{runtime::Handle, time::Instant};
use tokio_util::sync::{CancellationToken, DropGuard};

pub use images::{LEASE, Limits};

type SpaceId = [u8; 32];

/// Where a space is served, as far as this server knows. It is a hint: only
/// the server it names decides whether it serves the space at that epoch.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Route {
    /// The deployment knows no such space.
    Unknown,
    Serving {
        /// The server's name, which [`PeerConnector::connect`] gets back.
        server: String,
        epoch: u64,
    },
    /// The space is changing servers.
    Moving,
    /// No server has the space open until [`PeerConnector::wake`] asks for it.
    Parked,
    /// The space cannot be served for now.
    Down,
}

/// Reaches the other servers of the deployment.
pub trait PeerConnector: Send + Sync + 'static {
    /// Yields where `space` is served now, and again after each change. While
    /// it cannot tell yet, for instance because its own source trails, it
    /// yields nothing: [`Route::Unknown`] refuses the viewer at once, as a
    /// server that has the space does (ADDR-15).
    fn routes(&self, space: SpaceId) -> BoxStream<'static, Route>;

    /// Opens a `cf-peer/1` stream to `server` over a connection on which both
    /// servers have authenticated each other (XSPACE-16). Anyone at the other
    /// end receives the evidence of this server's viewers.
    fn connect(&self, server: String) -> BoxFuture<'static, io::Result<(Reader, Writer)>>;

    /// Asks for `space` to be opened on some server. Its new route follows in
    /// [`routes`](Self::routes). A repeated request changes nothing.
    fn wake(&self, space: SpaceId) -> BoxFuture<'static, io::Result<()>>;
}

/// Holds images of exports on other servers, and keeps the ones in use current.
/// It stops when it is dropped.
pub struct RemoteExports {
    shared: Arc<Shared>,
    _stop: DropGuard,
}

struct Shared {
    cache: Mutex<Cache>,
    connector: Arc<dyn PeerConnector>,
    arrivals: OnceLock<Arrivals>,
    runtime: Handle,
    stopping: CancellationToken,
}

impl RemoteExports {
    /// Fetches through `connector` on the current runtime.
    pub fn new(connector: Arc<dyn PeerConnector>, limits: Limits) -> Self {
        let stopping = CancellationToken::new();
        let shared = Arc::new(Shared {
            cache: Mutex::new(Cache::new(limits)),
            connector,
            arrivals: OnceLock::new(),
            runtime: Handle::current(),
            stopping: stopping.clone(),
        });
        shared.spawn(expire(shared.clone()));
        Self {
            shared,
            _stop: stopping.drop_guard(),
        }
    }
}

impl RemoteView for RemoteExports {
    fn get(&self, key: &ImageKey) -> RemoteLookup {
        let (lookup, start) = self.shared.cache().get(key, Instant::now());
        self.shared.start(start);
        lookup
    }

    fn need(&self, key: ImageKey) {
        let start = self.shared.cache().need(&key, Instant::now());
        self.shared.start(start);
    }

    fn attach(&self, arrivals: Arrivals) {
        // A second directory would never hear of its answers.
        assert!(self.shared.arrivals.set(arrivals).is_ok(), "One directory");
    }

    fn admit(&self, viewer: PrincipalId, authority: [u8; 32], evidence: &Arc<ForwardedSession>) {
        self.shared.cache().admit((viewer, authority), evidence);
    }
}

impl Shared {
    /// Locks the cache for a short time. Nothing may wait or call the directory
    /// while it holds this, because space turns take it.
    fn cache(&self) -> MutexGuard<'_, Cache> {
        self.cache.lock().unwrap()
    }

    fn spawn(self: &Arc<Self>, task: impl Future<Output = ()> + Send + 'static) {
        let stopping = self.stopping.clone();
        self.runtime.spawn(async move {
            stopping.run_until_cancelled(task).await;
        });
    }

    fn start(self: &Arc<Self>, start: Option<Start>) {
        if let Some(start) = start {
            self.spawn(link::run(self.clone(), start));
        }
    }

    /// Tells the directory that lookups in `space` may have new answers.
    fn changed(&self, space: SpaceId) {
        if let Some(arrivals) = self.arrivals.get() {
            arrivals.changed(space);
        }
    }
}

/// Removes answers as they lapse, whatever their streams are doing.
async fn expire(shared: Arc<Shared>) {
    let lapsing = shared.cache().lapsing.clone();
    loop {
        let (changed, next) = shared.cache().expire(Instant::now());
        eprintln!(
            "TRACE expire {:?}",
            changed
                .iter()
                .map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
                .collect::<Vec<_>>()
        );
        for space in changed {
            shared.changed(space);
        }
        let lapse = async {
            match next {
                Some(at) => tokio::time::sleep_until(at).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            () = lapse => (),
            () = lapsing.notified() => (),
        }
    }
}

#[cfg(test)]
mod tests;
