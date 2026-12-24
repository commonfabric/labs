//! One channel to the person's browser host, through the row server (agent
//! browsing, "The link"). It opens a row session of its own with the
//! provider's key and the person's chain, reaches the host, says `hello`
//! for one browsing scope, and matches each result to its request.

use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use commonfabric_core_client::{Client, Credentials, Journal};
use commonfabric_core_identity::{Delegation, MlDsa65Did, SigningKey};
use commonfabric_core_protocol::browser::Message;
use serde::Deserialize;
use tokio::sync::{mpsc, oneshot};

use crate::{
    message::{Answer, Operation, Received, Request, Status, ToHarness, ToHost},
    wire::MAX_MESSAGE,
};

/// The features this end of the browser protocol implements.
pub const FEATURES: [&str; 5] = ["sessions", "scopes", "display", "keep", "audience"];

/// The features a host must list before the harness sends it a request: a
/// session's label lives in what the host keeps with it, and the person's
/// state goes only where the host checks the audience as it delivers.
const NEEDED: [&str; 3] = ["sessions", "keep", "audience"];

/// What a request carries beside its operation.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Sent {
    /// Whether the session holds the person's account data.
    pub holds_account: bool,
    /// Whether the operation goes only to a page that loaded over verified
    /// TLS, since it sends the person's state.
    pub audience: bool,
    /// Bytes the host adds to what it keeps with the session first.
    pub keep: Option<Vec<u8>>,
}

/// Where the provider's row session goes, and with what authority. The key
/// and the chain are files, so that neither enters the session's snapshot.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Connect {
    /// The row server, as `ws://` or `wss://` and its authority.
    pub server: String,
    /// The deployment's DID, which the server's description must name.
    pub deployment: String,
    /// The file of the provider's signing seed.
    pub identity: PathBuf,
    /// The files of the person's chain to the provider's key, in order;
    /// none where the key is the person's own.
    pub delegation: Vec<PathBuf>,
    /// The directory of the client's journal.
    pub journal: PathBuf,
}

/// Why a channel could not be used.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Unusable {
    /// The settings or the chain could not be read.
    Configuration(String),
    /// The server, the host or the channel is not there.
    Unreachable(String),
    /// The host does not implement what the harness needs.
    Unsupported,
    /// The message is larger than a channel carries.
    TooLarge,
}

type Pending = BTreeMap<u64, oneshot::Sender<Answer>>;

/// A message for the host, and, where its sender waits for it to go, what is
/// told whether it went.
type Outgoing = (Vec<u8>, Option<oneshot::Sender<Result<(), Unusable>>>);

/// What carries a channel's messages: one message of the browser protocol
/// at a time, each way.
pub trait Link: Send + Sync {
    /// Sends one message to the host.
    fn send(&self, bytes: Vec<u8>) -> harness_loop::BoxFuture<'_, Result<(), Unusable>>;

    /// Ends the link, once the channel over it is gone.
    fn end(&self) -> harness_loop::BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}

/// A channel that views one browsing scope. One task of the channel sends
/// its messages on the link, in the order they were made, so that the
/// withdrawal of a request follows the request, and no message is cut off
/// where its sender stops waiting.
pub struct Channel {
    outgoing: mpsc::UnboundedSender<Outgoing>,
    next: AtomicU64,
    pending: Arc<Mutex<Option<Pending>>>,
    /// Whether the channel ended because its link did, rather than because
    /// the host ended the scope or sent what the harness cannot read.
    lost: Arc<AtomicBool>,
    /// The features the host listed.
    pub features: Vec<String>,
}

/// The row server's relay, as a [`Link`].
struct Relay {
    client: Client,
    channel: u64,
}

impl Link for Relay {
    fn send(&self, bytes: Vec<u8>) -> harness_loop::BoxFuture<'_, Result<(), Unusable>> {
        Box::pin(async move {
            self.client
                .send_browser(&Message::Relay {
                    channel: self.channel,
                    bytes,
                })
                .await
                .map_err(|_| Unusable::Unreachable("the channel".into()))
        })
    }

    fn end(&self) -> harness_loop::BoxFuture<'_, ()> {
        Box::pin(async move {
            let channel = self.channel;
            let _ = self
                .client
                .send_browser(&Message::Unrelay { channel })
                .await;
        })
    }
}

fn read_credentials(connect: &Connect) -> Result<(Credentials, MlDsa65Did), Unusable> {
    let fail = |what: &str| Unusable::Configuration(what.into());
    let key = fs::read(&connect.identity).map_err(|_| fail("the identity file"))?;
    let seed: [u8; 32] = if key.len() == 32 {
        key.as_slice()
            .try_into()
            .map_err(|_| fail("the identity seed"))?
    } else {
        commonfabric_core_client::fixed(
            std::str::from_utf8(&key)
                .map_err(|_| fail("the identity seed"))?
                .trim(),
        )
        .map_err(|_| fail("the identity seed"))?
    };
    let chain = connect
        .delegation
        .iter()
        .map(|path| {
            Delegation::decode(&fs::read(path).map_err(|_| fail("a delegation file"))?)
                .map_err(|_| fail("a delegation"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    // The session's principal is the issuer of its chain's first link, and
    // a session with no chain is the person's own key, which may reach too.
    let signer = SigningKey::from_seed(&seed);
    let person = chain
        .first()
        .map_or_else(|| signer.did(), |link| &link.issuer)
        .clone();
    Ok((
        Credentials {
            signer,
            chain,
            scope: None,
            deployment: Some(
                connect
                    .deployment
                    .parse()
                    .map_err(|_| fail("the deployment"))?,
            ),
        },
        person,
    ))
}

impl Connect {
    /// The person whose host the chain reaches, and the DID of the
    /// provider's key, without connecting.
    pub fn identities(&self) -> Result<(MlDsa65Did, MlDsa65Did), Unusable> {
        let (credentials, person) = read_credentials(self)?;
        Ok((person, credentials.signer.did().clone()))
    }

    /// Reaches the person's host through the row server and opens a channel
    /// on it for `scope`.
    pub async fn open(
        &self,
        journal: &str,
        scope: [u8; 16],
        reading: bool,
    ) -> Result<Channel, Unusable> {
        let (credentials, _) = read_credentials(self)?;
        let unreachable = |what: &str| Unusable::Unreachable(what.into());
        let client = Client::connect(
            &self.server,
            Arc::new(credentials),
            Journal(self.journal.join(journal)),
            None,
        )
        .await
        .map_err(|_| unreachable("the row server"))?;
        let mut receiver = client
            .browser()
            .map_err(|_| unreachable("the row server's relay of browser hosts"))?;
        client
            .send_browser(&Message::Reach {
                request: 1,
                host: None,
            })
            .await
            .map_err(|_| unreachable("the row server"))?;
        let channel = loop {
            match receiver.recv().await {
                Some(Message::Reached {
                    request: 1,
                    channel,
                    ..
                }) => break channel,
                Some(Message::Unreached { .. }) | None => {
                    return Err(unreachable("the person's browser host"));
                }
                Some(_) => {}
            }
        };
        let (forward, incoming) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Some(message) = receiver.recv().await {
                match message {
                    Message::Relay { channel: c, bytes } if c == channel => {
                        if forward.send(bytes).is_err() {
                            break;
                        }
                    }
                    Message::Unrelay { channel: c } if c == channel => break,
                    _ => {}
                }
            }
        });
        Channel::over(
            Arc::new(Relay { client, channel }),
            incoming,
            scope,
            reading,
        )
        .await
    }
}

impl Channel {
    /// Says `hello` for `scope` on `link`, whose host's messages arrive on
    /// `incoming`, and waits for the host's.
    pub async fn over(
        link: Arc<dyn Link>,
        mut incoming: mpsc::UnboundedReceiver<Vec<u8>>,
        scope: [u8; 16],
        reading: bool,
    ) -> Result<Self, Unusable> {
        let pending: Arc<Mutex<Option<Pending>>> = Arc::new(Mutex::new(Some(BTreeMap::new())));
        let (outgoing, queued) = mpsc::unbounded_channel();
        let lost = Arc::new(AtomicBool::new(false));
        // A channel that does not open ends its link as one that closes does.
        tokio::spawn(write(link, queued, pending.clone(), lost.clone()));
        let channel = Self {
            outgoing,
            next: AtomicU64::new(1),
            pending,
            lost,
            features: Vec::new(),
        };
        channel
            .send(ToHost::Hello {
                features: FEATURES.iter().map(|f| f.to_string()).collect(),
                scope,
                reading,
            })
            .await?;
        let features = match incoming.recv().await.map(|bytes| ToHarness::decode(&bytes)) {
            Some(Received::Known(ToHarness::Hello { features })) => features,
            _ => return Err(Unusable::Unreachable("the host's hello".into())),
        };
        if !NEEDED
            .iter()
            .all(|needed| features.iter().any(|f| f == needed))
        {
            return Err(Unusable::Unsupported);
        }
        tokio::spawn(dispatch(
            incoming,
            channel.pending.clone(),
            channel.lost.clone(),
        ));
        Ok(Self {
            features,
            ..channel
        })
    }

    /// Whether the channel ended because its link did, as a connection that
    /// drops ends it. One the host ended stays ended, and settles every
    /// request as `session-ended`.
    pub fn lost(&self) -> bool {
        self.lost.load(Ordering::SeqCst)
    }

    /// Whether the host listed `feature`.
    pub fn has(&self, feature: &str) -> bool {
        self.features.iter().any(|f| f == feature)
    }

    /// Sends a request, and returns its result. A channel that ended, and a
    /// request the host never answers before the channel ends, settle as
    /// `session-ended`. A request whose result the caller stops waiting for
    /// is withdrawn. A request larger than a channel carries fails unsent,
    /// since the row server would refuse it and so end the link.
    pub async fn perform(&self, session: Option<&str>, operation: Operation, sent: Sent) -> Answer {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let request = ToHost::Request(Request {
            id,
            session: session.map(str::to_owned),
            holds_account: sent.holds_account,
            audience: sent.audience,
            operation,
            keep: sent.keep,
        })
        .encode();
        if request.len() > MAX_MESSAGE {
            return Answer::of(id, Status::Failed);
        }
        let (send, receive) = oneshot::channel();
        let ended = || Answer::of(id, Status::SessionEnded);
        match self.pending.lock().unwrap().as_mut() {
            Some(pending) => {
                pending.insert(id, send);
            }
            None => return ended(),
        }
        // From here on, a caller that stops waiting withdraws the request.
        let mut outstanding = Outstanding {
            channel: self,
            id: Some(id),
        };
        if self.outgoing.send((request, None)).is_err() {
            return ended();
        }
        let answer = receive.await.unwrap_or_else(|_| ended());
        outstanding.id = None;
        answer
    }

    /// Sends a message that has no result: a receipt, a passage, or the end
    /// of the scope, after every message made before it. One larger than a
    /// channel carries is refused unsent, as a request is.
    pub async fn send(&self, message: ToHost) -> Result<(), Unusable> {
        let message = message.encode();
        if message.len() > MAX_MESSAGE {
            return Err(Unusable::TooLarge);
        }
        let (went, sent) = oneshot::channel();
        let gone = || Unusable::Unreachable("the channel".into());
        self.outgoing
            .send((message, Some(went)))
            .map_err(|_| gone())?;
        sent.await.map_err(|_| gone())?
    }

    fn forget(&self, id: u64) {
        if let Some(pending) = self.pending.lock().unwrap().as_mut() {
            pending.remove(&id);
        }
    }
}

/// A request the host has not answered, which is withdrawn where its
/// caller stops waiting: the host stops it where it can, and its answer then
/// settles nothing.
struct Outstanding<'a> {
    channel: &'a Channel,
    id: Option<u64>,
}

impl Drop for Outstanding<'_> {
    fn drop(&mut self) {
        let Some(id) = self.id else {
            return;
        };
        self.channel.forget(id);
        let _ = self
            .channel
            .outgoing
            .send((ToHost::Withdraw(id).encode(), None));
    }
}

/// Sends each message of a channel on its link, in order, until the channel
/// is gone or the link fails, and then ends every request and the link.
async fn write(
    link: Arc<dyn Link>,
    mut queued: mpsc::UnboundedReceiver<Outgoing>,
    pending: Arc<Mutex<Option<Pending>>>,
    lost: Arc<AtomicBool>,
) {
    while let Some((bytes, went)) = queued.recv().await {
        let sent = link.send(bytes).await;
        let failed = sent.is_err();
        // The channel ends before its sender hears of the failure, so that
        // no request made after it is taken.
        if failed {
            lost.store(true, Ordering::SeqCst);
            pending.lock().unwrap().take();
        }
        if let Some(went) = went {
            let _ = went.send(sent);
        }
        if failed {
            break;
        }
    }
    // Dropping every sender settles each request as `session-ended`.
    pending.lock().unwrap().take();
    link.end().await;
}

/// Hands each result to its request, and ends every request when the
/// channel ends.
async fn dispatch(
    mut incoming: mpsc::UnboundedReceiver<Vec<u8>>,
    pending: Arc<Mutex<Option<Pending>>>,
    lost: Arc<AtomicBool>,
) {
    // The link ended where its messages did.
    let mut ended = true;
    while let Some(bytes) = incoming.recv().await {
        match ToHarness::decode(&bytes) {
            Received::Known(ToHarness::Result(answer)) => {
                let sender = pending
                    .lock()
                    .unwrap()
                    .as_mut()
                    .and_then(|p| p.remove(&answer.id));
                if let Some(sender) = sender {
                    let _ = sender.send(*answer);
                }
            }
            // A host that ends the scope, or that sends what the harness
            // cannot read, ends the channel.
            Received::Known(ToHarness::Ended(_)) | Received::Unreadable(_) => {
                ended = false;
                break;
            }
            Received::Known(ToHarness::Hello { .. }) | Received::Unknown => {}
        }
    }
    if ended {
        lost.store(true, Ordering::SeqCst);
    }
    // Dropping every sender settles each request as `session-ended`.
    pending.lock().unwrap().take();
}
