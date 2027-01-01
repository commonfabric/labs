//! Drives the streams of a [`RemoteExports`] against a source that the test
//! plays. Time is paused, so a wait ends once every task is idle.

use super::*;
use crate::{
    directory::remote::{
        Cut, ExportImage,
        tests::{PROFILE, compile, profile},
    },
    interconnect::{MAX_FRAME_BYTES, read_frame, write_frame},
};
use commonfabric_core_abi::peer::{self as wire, EndReason, Framed, Pending, Reply, Request};
use commonfabric_core_compiler::{CompileRequest, CompileResponse, LockMode, compile_in_process};
use commonfabric_core_exec::client::views::Field;
use commonfabric_core_ir::{identity::Id, plan::PlanHash};
use commonfabric_core_kernel::Atom;
use commonfabric_core_store::schema::Value;
use futures_util::{FutureExt, StreamExt};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
    time::Duration,
};
use tokio::{
    io::{DuplexStream, ReadHalf, WriteHalf, duplex, split},
    sync::{mpsc, watch},
};

const SPACE: SpaceId = [0x77; 32];
const HERE: SpaceId = [0x11; 32];
const VIEWER: PrincipalId = PrincipalId([1; 32]);
const AUTHORITY: [u8; 32] = [2; 32];
const TICK: Duration = Duration::from_millis(1);

/// The other servers, as a test sets them up.
struct Cluster {
    route: watch::Receiver<Option<Route>>,
    /// Whether to refuse connections.
    down: watch::Receiver<bool>,
    /// The source's end of each stream, and the server it was opened to.
    streams: mpsc::UnboundedSender<(String, DuplexStream)>,
    wakes: mpsc::UnboundedSender<SpaceId>,
    /// Whether to fail requests to wake a space.
    asleep: watch::Receiver<bool>,
    /// Whether connections and wakes take until this changes.
    slow: watch::Receiver<bool>,
    /// Whether the source stops reading each stream before its first request.
    deaf: watch::Receiver<bool>,
}

impl PeerConnector for Cluster {
    fn routes(&self, _space: SpaceId) -> BoxStream<'static, Route> {
        // Dropping the sender ends the stream, as a stopping connector does.
        let route = self.route.clone();
        futures_util::stream::unfold((route, true), |(mut route, first)| async move {
            loop {
                if !first || route.borrow().is_none() {
                    route.changed().await.ok()?;
                }
                let current = route.borrow_and_update().clone();
                if let Some(current) = current {
                    return Some((current, (route, false)));
                }
            }
        })
        .boxed()
    }

    fn connect(&self, server: String) -> BoxFuture<'static, io::Result<(Reader, Writer)>> {
        if *self.down.borrow() {
            return async { Err(io::ErrorKind::ConnectionRefused.into()) }.boxed();
        }
        let (near, far) = duplex(1 << 20);
        self.streams.send((server, far)).unwrap();
        let (reader, mut writer) = split(near);
        if *self.deaf.borrow() {
            writer = split(duplex(1).0).1;
        }
        let mut slow = self.slow.clone();
        async move {
            let _ = slow.wait_for(|slow| !slow).await;
            Ok((Box::new(reader) as Reader, Box::new(writer) as Writer))
        }
        .boxed()
    }

    fn wake(&self, space: SpaceId) -> BoxFuture<'static, io::Result<()>> {
        self.wakes.send(space).unwrap();
        let asleep = *self.asleep.borrow();
        let mut slow = self.slow.clone();
        async move {
            let _ = slow.wait_for(|slow| !slow).await;
            if asleep {
                return Err(io::ErrorKind::TimedOut.into());
            }
            Ok(())
        }
        .boxed()
    }
}

struct Consumer {
    view: RemoteExports,
    route: watch::Sender<Option<Route>>,
    down: watch::Sender<bool>,
    asleep: watch::Sender<bool>,
    slow: watch::Sender<bool>,
    deaf: watch::Sender<bool>,
    streams: mpsc::UnboundedReceiver<(String, DuplexStream)>,
    wakes: mpsc::UnboundedReceiver<SpaceId>,
    session: Arc<ForwardedSession>,
}

fn serving(server: &str, epoch: u64) -> Route {
    Route::Serving {
        server: server.into(),
        epoch,
    }
}

fn key(instance: u8) -> ImageKey {
    ImageKey {
        space: SPACE,
        instance: Id::from_bytes([instance; 32]),
        viewer: VIEWER,
        authority: AUTHORITY,
        exports: Arc::new(["name".to_owned()].into()),
        path: [HERE].into(),
        open_levels: 1,
    }
}

impl Consumer {
    fn new(route: Option<Route>) -> Self {
        let (route, routes) = watch::channel(route);
        let (down, refusing) = watch::channel(false);
        let (asleep, sleeping) = watch::channel(false);
        let (slow, slowed) = watch::channel(false);
        let (deaf, deafened) = watch::channel(false);
        let (streams, opened) = mpsc::unbounded_channel();
        let (wakes, woken) = mpsc::unbounded_channel();
        let connector = Arc::new(Cluster {
            route: routes,
            down: refusing,
            streams,
            wakes,
            asleep: sleeping,
            slow: slowed,
            deaf: deafened,
        });
        let view = RemoteExports::new(connector, Limits::default());
        let session = Arc::new(ForwardedSession {
            principal: VIEWER.0,
            binding: wire::Binding {
                slot: 3,
                anchor: [4; 32],
                render_validity_ms: 5,
                public_key: vec![6; 8],
            },
            binding_proof: vec![7; 8],
            delegation: None,
            authority: "host.test".into(),
        });
        view.admit(VIEWER, AUTHORITY, &session);
        Self {
            view,
            route,
            down,
            asleep,
            slow,
            deaf,
            streams: opened,
            wakes: woken,
            session,
        }
    }

    fn serving() -> Self {
        Self::new(Some(serving("one", 1)))
    }

    /// The next stream, after its `Open`.
    async fn accept(&mut self) -> Source {
        let (server, stream) = self.streams.recv().await.unwrap();
        let (reader, writer) = split(stream);
        let mut source = Source {
            server,
            reader,
            writer,
            epoch: 0,
        };
        let Some(Request::Open(open)) = source.next().await else {
            panic!("Expected an open")
        };
        assert_eq!((open.space, open.visited_path), (SPACE, vec![HERE]));
        let wire::ViewerEvidence::ForwardedSession(evidence) = open.viewer_evidence else {
            panic!("Expected a forwarded session")
        };
        assert_eq!(*evidence, *self.session);
        source.epoch = open.expected_epoch;
        source
    }

    /// Asks for one image and has the source show it as `name`.
    async fn shown(&mut self, name: &str) -> Source {
        self.view.need(key(1));
        let mut source = self.accept().await;
        source.watched(1).await;
        source.image(1, name, 5).await;
        source.renewed(5).await;
        source.plan_if_asked().await;
        assert_eq!(self.name(1).await.as_deref(), Some(name));
        source
    }

    /// What is held for an instance once every task is idle.
    async fn get(&self, instance: u8) -> RemoteLookup {
        tokio::time::sleep(TICK).await;
        self.view.get(&key(instance))
    }

    async fn image(&self, instance: u8) -> Option<Arc<ExportImage>> {
        match self.get(instance).await {
            RemoteLookup::Ready(image) => Some(image),
            _ => None,
        }
    }

    async fn name(&self, instance: u8) -> Option<String> {
        let image = self.image(instance).await?;
        match &image.fields["name"].value {
            Some(Value::Text(bytes)) => Some(String::from_utf8(bytes.clone()).unwrap()),
            other => panic!("{other:?}"),
        }
    }

    async fn pending(&self, instance: u8) -> bool {
        matches!(self.get(instance).await, RemoteLookup::Pending)
    }

    async fn refused(&self, instance: u8) -> bool {
        matches!(self.get(instance).await, RemoteLookup::Refused)
    }

    async fn unavailable(&self, instance: u8) -> bool {
        matches!(self.get(instance).await, RemoteLookup::Unavailable)
    }

    /// Lets time pass while a turn goes on reading the image.
    async fn read_for(&self, seconds: u64) {
        for _ in 0..seconds {
            tokio::time::sleep(Duration::from_secs(1)).await;
            self.view.get(&key(1));
        }
    }
}

/// The source's end of one stream.
struct Source {
    server: String,
    reader: ReadHalf<DuplexStream>,
    writer: WriteHalf<DuplexStream>,
    epoch: u64,
}

/// The bytes and hash of [`PROFILE`]'s plan.
static PLAN: LazyLock<(Vec<u8>, PlanHash)> = LazyLock::new(|| {
    let plan = compile(PROFILE).1;
    (plan.plan_bytes, PlanHash(plan.plan_hash))
});

fn field(name: &str) -> Field {
    static FIELD: LazyLock<Field> = LazyLock::new(|| profile("", 1).fields["name"].clone());
    Field {
        value: Some(Value::Text(name.into())),
        ..FIELD.clone()
    }
}

fn image(watch_id: u64, epoch: u64, position: u64, fields: &[(&str, &str)]) -> wire::Image {
    wire::Image {
        watch_id,
        cut: cut(epoch, position),
        provider_plan_hash: PLAN.1,
        role: wire::ReadRole::Reader,
        audience_label: Default::default(),
        existence_label: Default::default(),
        fields: fields
            .iter()
            .map(|(name, value)| ((*name).into(), field(value)))
            .collect(),
        pending: BTreeMap::new(),
        sources: BTreeMap::new(),
        height: 0,
    }
}

const fn cut(epoch: u64, position: u64) -> wire::Cut {
    wire::Cut {
        epoch,
        generation: 0,
        position,
    }
}

impl Source {
    /// The next request, or `None` once the consumer closed the stream.
    async fn next(&mut self) -> Option<Request> {
        let frame = read_frame(&mut self.reader, MAX_FRAME_BYTES)
            .await
            .unwrap()?;
        Some(Framed::decode(&frame).unwrap().message)
    }

    async fn watch(&mut self) -> wire::Watch {
        match self.next().await {
            Some(Request::Watch(watch)) => watch,
            other => panic!("{other:?}"),
        }
    }

    async fn renewal(&mut self) -> u64 {
        match self.next().await {
            Some(Request::Renew { seq }) => seq,
            other => panic!("{other:?}"),
        }
    }

    async fn asked(&mut self) -> PlanHash {
        match self.next().await {
            Some(Request::Plan { plan_hash }) => plan_hash,
            other => panic!("{other:?}"),
        }
    }

    /// Takes the only watch, of instance `instance`.
    async fn watched(&mut self, instance: u8) {
        let watch = self.watch().await;
        assert_eq!(watch.instance, [instance; 32]);
        assert_eq!(watch.export_names, ["name".to_owned()].into());
    }

    async fn send(&mut self, reply: Reply) {
        let frame = Framed::from(reply).encode().unwrap();
        write_frame(&mut self.writer, &frame).await.unwrap();
    }

    async fn image(&mut self, watch_id: u64, name: &str, position: u64) {
        let image = image(watch_id, self.epoch, position, &[("name", name)]);
        self.send(Reply::Image(Box::new(image))).await;
    }

    /// Answers the next renewal.
    async fn renewed(&mut self, position: u64) {
        let seq = self.renewal().await;
        let cut = cut(self.epoch, position);
        self.send(Reply::Renewed { seq, cut }).await;
    }

    async fn plan(&mut self) {
        assert_eq!(self.asked().await, PLAN.1);
        let (bytes, plan_hash) = PLAN.clone();
        self.send(Reply::PlanData { plan_hash, bytes }).await;
    }

    /// Answers the request for the plan, if this consumer lacks it.
    async fn plan_if_asked(&mut self) {
        if let Ok(asked) = tokio::time::timeout(TICK, self.asked()).await {
            assert_eq!(asked, PLAN.1);
            let (bytes, plan_hash) = PLAN.clone();
            self.send(Reply::PlanData { plan_hash, bytes }).await;
        }
    }

    async fn end(&mut self, reason: EndReason) {
        self.send(Reply::Ended { reason }).await;
    }

    /// Whether the consumer closes the stream before it asks anything else.
    async fn closed(&mut self) -> bool {
        self.next().await.is_none()
    }
}

#[tokio::test(start_paused = true)]
async fn an_image_is_shown_once_a_renewal_confirms_it_and_its_plan_is_here() {
    let mut consumer = Consumer::serving();
    assert!(consumer.pending(1).await);
    consumer.view.need(key(1));
    consumer.view.need(key(1));
    let mut source = consumer.accept().await;
    assert_eq!((source.server.as_str(), source.epoch), ("one", 1));
    source.watched(1).await;

    let mut first = image(1, 1, 5, &[("name", "Ada"), ("unasked", "x")]);
    first.sources = [(
        [9; 32],
        wire::SourceCut {
            generation: 2,
            position: 3,
        },
    )]
    .into();
    first.height = 1;
    first.pending = [("other".into(), Pending::Unavailable)].into();
    source.send(Reply::Image(Box::new(first))).await;
    assert!(consumer.pending(1).await);
    source.renewed(6).await;
    assert!(consumer.pending(1).await);
    source.plan().await;

    let shown = consumer.image(1).await.unwrap();
    let confirmed = Cut {
        epoch: 1,
        generation: 0,
        position: 6,
    };
    assert_eq!((shown.cut, shown.levels), (confirmed, 1));
    assert_eq!(Vec::from_iter(shown.fields.keys()), ["name"]);
    let (deeper, at) = (shown.sources[0].space_id, shown.sources[0].position);
    assert_eq!((deeper, at), ([9; 32], 3));
    assert_eq!(consumer.name(1).await.as_deref(), Some("Ada"));

    // The value of a third space was not here yet.
    let mut waiting = image(1, 1, 7, &[]);
    waiting.pending = [("name".into(), Pending::Waiting)].into();
    source.send(Reply::Image(Box::new(waiting))).await;
    source.renewed(7).await;
    let shown = consumer.image(1).await.unwrap();
    assert!(shown.fields.is_empty() && shown.pending.contains("name"));
}

#[tokio::test(start_paused = true)]
async fn a_value_whose_label_is_beyond_a_limit_returns_once_the_label_fits() {
    let mut consumer = Consumer::serving();
    let mut source = consumer.shown("Ada").await;
    let labels = async |consumer: &Consumer| {
        let shown = consumer.image(1).await.unwrap();
        shown.fields["name"].labels.clone()
    };
    let fitting = labels(&consumer).await;
    let mut next = image(1, 1, 6, &[("name", "Bob")]);
    let reader = Atom::User("n".repeat(70_000));
    next.fields.get_mut("name").unwrap().labels[0].confidentiality = vec![vec![reader]];
    source.send(Reply::Image(Box::new(next))).await;
    source.renewed(6).await;
    assert_eq!(labels(&consumer).await[0], wire::beyond_limit());

    // Once the label fits, the next image on the same stream brings the value
    // back with its own label.
    source.image(1, "Bob", 7).await;
    source.renewed(7).await;
    assert_eq!(consumer.name(1).await.as_deref(), Some("Bob"));
    assert_eq!(labels(&consumer).await, fitting);
}

#[tokio::test(start_paused = true)]
async fn a_pushed_update_moves_every_image_of_its_stream_together() {
    let mut consumer = Consumer::serving();
    let mut source = consumer.shown("Ada").await;
    consumer.view.need(key(2));
    let watch = source.watch().await;
    assert_eq!((watch.watch_id, watch.instance), (2, [2; 32]));
    source.image(2, "Bob", 6).await;
    source.renewed(6).await;
    assert_eq!(consumer.name(2).await.as_deref(), Some("Bob"));

    source.image(2, "Grace", 8).await;
    // Another turn asks for something newer, and gets the same renewal.
    let seq = source.renewal().await;
    consumer.view.need(key(1));
    assert_eq!(consumer.name(2).await.as_deref(), Some("Bob"));
    let at = cut(1, 9);
    source.send(Reply::Renewed { seq, cut: at }).await;
    assert_eq!(consumer.name(2).await.as_deref(), Some("Grace"));
    for instance in [1, 2] {
        let shown = consumer.image(instance).await.unwrap();
        assert_eq!(shown.cut.position, 9);
    }
    // The turn asked after that renewal was sent, so one more follows.
    source.renewed(10).await;
    assert_eq!(consumer.image(1).await.unwrap().cut.position, 10);
}

/// XSPACE-24, XSPACE-50. Renewals keep an image, and without an answer it goes
/// a lease after the last one that was answered was sent.
#[tokio::test(start_paused = true)]
async fn an_image_lapses_a_lease_after_its_last_answered_renewal() {
    let mut consumer = Consumer::serving();
    let mut source = consumer.shown("Ada").await;
    for position in 6..12 {
        consumer.read_for(4).await;
        source.renewed(position).await;
        assert_eq!(consumer.name(1).await.as_deref(), Some("Ada"));
    }
    let seq = source.renewal().await;
    // The renewal before this one was sent five seconds earlier.
    consumer.read_for(9).await;
    assert_eq!(consumer.name(1).await.as_deref(), Some("Ada"));
    consumer.read_for(2).await;
    assert!(consumer.pending(1).await);
    // An answer to the silent renewal still counts from when it was sent.
    let at = cut(1, 12);
    source.send(Reply::Renewed { seq, cut: at }).await;
    assert_eq!(consumer.name(1).await, None);
    source.image(1, "Ada", 12).await;
    drop(source);

    // The consumer opens another stream by itself.
    let mut source = consumer.accept().await;
    source.watched(1).await;
    source.image(1, "Ada", 12).await;
    source.renewed(12).await;
    // The plan went with the last image that used it.
    source.plan().await;
    assert_eq!(consumer.name(1).await.as_deref(), Some("Ada"));
}

#[tokio::test(start_paused = true)]
async fn a_silent_source_is_given_up_after_a_lease() {
    let mut consumer = Consumer::serving();
    let mut source = consumer.shown("Ada").await;
    consumer.read_for(4).await;
    source.renewal().await;
    consumer.read_for(16).await;
    assert!(source.closed().await);
    consumer.accept().await;
}

/// XSPACE-49. A refusal removes an image at once, and an image that crossed it
/// does not come back.
#[tokio::test(start_paused = true)]
async fn a_refusal_removes_its_image_at_once() {
    let mut consumer = Consumer::serving();
    let mut source = consumer.shown("Ada").await;
    consumer.view.need(key(2));
    source.watch().await;
    source.image(1, "Grace", 8).await;
    source.send(Reply::Refused { watch_id: Some(1) }).await;
    source.send(Reply::Refused { watch_id: Some(1) }).await;
    source.image(2, "Bob", 8).await;
    source.renewed(8).await;
    assert!(consumer.refused(1).await);
    assert_eq!(consumer.name(2).await.as_deref(), Some("Bob"));

    // The viewer lost the space.
    source.send(Reply::Refused { watch_id: None }).await;
    assert!(consumer.refused(2).await);
    assert!(source.closed().await);
    // A turn can ask again a lease later, which finds out about a new grant.
    consumer.view.need(key(2));
    assert!(consumer.refused(2).await);
    tokio::time::sleep(LEASE).await;
    consumer.view.need(key(2));
    let mut source = consumer.accept().await;
    source.watched(2).await;
    source.end(EndReason::EvidenceExpired).await;
    assert!(consumer.refused(2).await);
}

#[tokio::test(start_paused = true)]
async fn a_moved_space_is_followed_to_its_new_server() {
    let mut consumer = Consumer::serving();
    let mut source = consumer.shown("Ada").await;
    consumer.route.send_replace(Some(Route::Moving));
    source.end(EndReason::Moving).await;
    assert!(source.closed().await);
    // The image is shown for the rest of its lease.
    assert_eq!(consumer.name(1).await.as_deref(), Some("Ada"));
    assert!(consumer.streams.is_empty());

    consumer.route.send_replace(Some(serving("two", 2)));
    let mut source = consumer.accept().await;
    assert_eq!((source.server.as_str(), source.epoch), ("two", 2));
    source.watched(1).await;
    source.image(1, "Grace", 1).await;
    source.renewed(1).await;
    assert_eq!(consumer.name(1).await.as_deref(), Some("Grace"));
    assert_eq!(consumer.image(1).await.unwrap().cut.epoch, 2);

    // A route alone is enough when the old server says nothing.
    consumer.route.send_replace(Some(serving("two", 2)));
    consumer.route.send_replace(Some(serving("three", 3)));
    let next = consumer.accept().await;
    assert_eq!((next.server.as_str(), next.epoch), ("three", 3));
    drop(source);
}

/// XSPACE-25. A server that neither accepts nor refuses holds nothing up for
/// longer than a lease.
#[tokio::test(start_paused = true)]
async fn a_connection_that_never_opens_is_given_up() {
    let mut consumer = Consumer::serving();
    consumer.slow.send_replace(true);
    consumer.view.need(key(1));
    let start = Instant::now();
    assert_eq!(consumer.streams.recv().await.unwrap().0, "one");
    consumer.read_for(10).await;
    // A route that says the same again changes nothing.
    consumer.route.send_replace(Some(serving("one", 1)));
    consumer.read_for(4).await;
    assert!(consumer.streams.is_empty());
    assert_eq!(consumer.streams.recv().await.unwrap().0, "one");
    assert!(start.elapsed() >= LEASE);

    // Another route does not wait for it, and neither does one from a wake.
    consumer.route.send_replace(Some(serving("two", 2)));
    assert_eq!(consumer.streams.recv().await.unwrap().0, "two");
    consumer.route.send_replace(Some(Route::Parked));
    consumer.wakes.recv().await;
    let start = Instant::now();
    consumer.view.need(key(1));
    consumer.read_for(14).await;
    assert!(consumer.wakes.is_empty());
    consumer.wakes.recv().await;
    assert!(start.elapsed() >= LEASE);
    consumer.route.send_replace(Some(serving("three", 3)));
    assert_eq!(consumer.streams.recv().await.unwrap().0, "three");
}

/// The source can refuse a stream without reading it.
#[tokio::test(start_paused = true)]
async fn a_source_that_stops_reading_is_still_heard() {
    let mut consumer = Consumer::serving();
    consumer.deaf.send_replace(true);
    consumer.view.need(key(1));
    let (_, mut stream) = consumer.streams.recv().await.unwrap();
    assert!(consumer.pending(1).await);
    let refused = Framed::from(Reply::Refused { watch_id: None });
    let refused = refused.encode().unwrap();
    write_frame(&mut stream, &refused).await.unwrap();
    assert!(consumer.refused(1).await);

    // One that says nothing either, on a stream that stays open, is given up
    // after a lease.
    consumer.view.need(key(2));
    let _silent = consumer.streams.recv().await.unwrap();
    for _ in 0..14 {
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(consumer.pending(2).await);
    }
    assert!(consumer.streams.is_empty());
    consumer.streams.recv().await.unwrap();
}

/// XSPACE-24. A plan that comes after the lease cannot bring its image back.
#[tokio::test(start_paused = true)]
async fn a_plan_later_than_its_images_lease_shows_nothing() {
    let mut consumer = Consumer::serving();
    consumer.view.need(key(1));
    let mut source = consumer.accept().await;
    source.watched(1).await;
    source.image(1, "Ada", 5).await;
    source.renewed(5).await;
    source.asked().await;
    consumer.read_for(16).await;
    let (bytes, plan_hash) = PLAN.clone();
    source.send(Reply::PlanData { plan_hash, bytes }).await;
    assert!(consumer.pending(1).await);
    consumer.accept().await;
}

#[tokio::test(start_paused = true)]
async fn a_newer_epoch_is_tried_at_once_and_an_older_one_after_a_delay() {
    let mut consumer = Consumer::serving();
    consumer.view.need(key(1));
    let mut source = consumer.accept().await;
    let start = Instant::now();
    let mismatch = |current_epoch| EndReason::EpochMismatch { current_epoch };
    source.end(mismatch(Some(4))).await;
    let mut source = consumer.accept().await;
    assert_eq!((source.epoch, start.elapsed()), (4, Duration::ZERO));
    source.end(mismatch(Some(3))).await;
    let mut source = consumer.accept().await;
    assert_eq!(source.epoch, 1);
    let delay = start.elapsed();
    assert!(delay >= Duration::from_millis(100), "{delay:?}");
    source.end(mismatch(None)).await;
    consumer.accept().await;
    assert!(start.elapsed() >= delay + Duration::from_millis(200));
}

/// XSPACE-8. A parked space is woken, and only while somebody reads it.
#[tokio::test(start_paused = true)]
async fn a_parked_space_is_woken_until_its_route_arrives() {
    let mut consumer = Consumer::new(Some(Route::Parked));
    consumer.asleep.send_replace(true);
    consumer.view.need(key(1));
    for _ in 0..3 {
        assert_eq!(consumer.wakes.recv().await, Some(SPACE));
    }
    assert!(consumer.unavailable(1).await);
    consumer.asleep.send_replace(false);
    consumer.wakes.recv().await;
    consumer.view.get(&key(1));
    consumer.wakes.recv().await;
    consumer.route.send_replace(Some(serving("one", 1)));
    let mut source = consumer.accept().await;
    source.watched(1).await;

    // A space that parks under a stream is woken too.
    while consumer.wakes.try_recv().is_ok() {}
    source.end(EndReason::Parking).await;
    assert_eq!(consumer.wakes.recv().await, Some(SPACE));

    // Nobody has read the image for a while.
    tokio::time::sleep(Duration::from_secs(20)).await;
    while consumer.wakes.try_recv().is_ok() {}
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert!(consumer.wakes.is_empty());
    assert!(consumer.pending(1).await);
}

#[tokio::test(start_paused = true)]
async fn a_space_without_a_server_answers_by_its_route() {
    let consumer = Consumer::new(None);
    consumer.view.need(key(1));
    assert!(consumer.pending(1).await);
    // ADDR-15. An absent space looks like a forbidden one.
    consumer.route.send_replace(Some(Route::Unknown));
    assert!(consumer.refused(1).await);

    // So does one that is deleted while its server still answers.
    let mut consumer = Consumer::serving();
    let mut source = consumer.shown("Ada").await;
    consumer.route.send_replace(Some(Route::Unknown));
    assert!(consumer.refused(1).await);
    assert!(source.closed().await);

    consumer.route.send_replace(Some(Route::Down));
    consumer.view.need(key(2));
    assert!(consumer.unavailable(2).await);
    consumer.route.send_replace(Some(serving("one", 1)));
    let mut source = consumer.accept().await;
    source.watched(2).await;
    source.image(1, "Bob", 5).await;
    source.renewed(5).await;
    source.plan().await;
    assert_eq!(consumer.name(2).await.as_deref(), Some("Bob"));

    // A connector that has stopped reaches nothing, but its streams go on.
    consumer.route = watch::Sender::new(None);
    source.image(1, "Cleo", 6).await;
    source.renewed(6).await;
    assert_eq!(consumer.name(2).await.as_deref(), Some("Cleo"));
    source.end(EndReason::Closing).await;
    tokio::time::sleep(LEASE).await;
    assert_eq!(consumer.name(2).await, None);
    assert!(consumer.streams.is_empty());
}

#[tokio::test(start_paused = true)]
async fn an_unreachable_server_is_tried_again_ever_more_slowly() {
    let mut consumer = Consumer::serving();
    consumer.down.send_replace(true);
    consumer.view.need(key(1));
    assert!(consumer.pending(1).await);
    // The third failure in a row counts as unreachable.
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(consumer.unavailable(1).await);
    consumer.read_for(20).await;
    consumer.down.send_replace(false);
    let start = Instant::now();
    let mut source = consumer.accept().await;
    assert!(start.elapsed() <= Duration::from_secs(5));
    source.watched(1).await;
    source.image(1, "Ada", 5).await;
    source.renewed(5).await;
    source.plan().await;
    assert_eq!(consumer.name(1).await.as_deref(), Some("Ada"));
}

/// An image over the size limit costs its own watch and no other.
#[tokio::test(start_paused = true)]
async fn an_image_over_budget_is_left_out_of_the_next_stream() {
    let mut consumer = Consumer::serving();
    for instance in 1..=3 {
        consumer.view.need(key(instance));
    }
    let mut source = consumer.accept().await;
    for instance in 1..=3 {
        source.watched(instance).await;
    }
    source.image(1, "Ada", 5).await;
    source.end(EndReason::OverBudget).await;
    let mut source = consumer.accept().await;
    source.watched(1).await;
    source.watched(3).await;
    source.image(1, "Ada", 5).await;
    source.image(2, "Cleo", 5).await;
    source.renewed(5).await;
    source.plan().await;
    assert_eq!(consumer.name(3).await.as_deref(), Some("Cleo"));
    assert!(consumer.unavailable(2).await);

    // Each watch has an image, so the next stream finds the one that grew.
    source.end(EndReason::OverBudget).await;
    let mut source = consumer.accept().await;
    source.watched(1).await;
}

/// A plan too large to send costs the images that need it and no other.
#[tokio::test(start_paused = true)]
async fn an_image_whose_plan_is_over_budget_is_left_out_of_the_next_stream() {
    let mut consumer = Consumer::serving();
    let mut source = consumer.shown("Ada").await;
    consumer.view.need(key(2));
    source.watched(2).await;
    let mut other = image(2, 1, 6, &[("name", "Bob")]);
    other.provider_plan_hash = PlanHash([8; 32]);
    source.send(Reply::Image(Box::new(other))).await;
    source.renewed(6).await;
    assert_eq!(source.asked().await, PlanHash([8; 32]));
    // The source had not come to this watch when it met the plan.
    consumer.view.need(key(3));
    source.watched(3).await;
    source.end(EndReason::OverBudget).await;
    assert!(consumer.unavailable(2).await);
    assert_eq!(consumer.name(1).await.as_deref(), Some("Ada"));
    let mut source = consumer.accept().await;
    source.watched(1).await;
    source.watched(3).await;
}

/// The plan of a pattern that uses another, and the plan it imports.
fn composed() -> [(Vec<u8>, PlanHash); 2] {
    let main = r#"
import {pattern,type PatternState} from "@commonfabric/pattern-language";
import {Twice} from "./math";
export const Total=pattern((s:PatternState<{n:number}>)=>{
    const value=Twice({n:s.n});
    return {name:value.result};
});
"#;
    let math = r#"
import {pattern,type PatternState} from "@commonfabric/pattern-language";
export const Twice=pattern((s:PatternState<{n:number}>)=>({result:s.n*2}));
"#;
    let request = CompileRequest {
        entry: "main.tsx".into(),
        modules: [
            ("main.tsx".into(), main.into()),
            ("math.ts".into(), math.into()),
        ]
        .into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    };
    let CompileResponse::Analyzed {
        executable: Some(mut plan),
        ..
    } = compile_in_process(&request)
    else {
        panic!("The patterns do not compile")
    };
    let import = plan.links.remove(0);
    [
        (plan.plan_bytes, PlanHash(plan.plan_hash)),
        (import.plan_bytes, PlanHash(import.plan_hash)),
    ]
}

#[tokio::test(start_paused = true)]
async fn a_plan_is_verified_against_the_plans_it_imports() {
    let [(bytes, plan_hash), (imported, import)] = composed();
    let mut consumer = Consumer::serving();
    consumer.view.need(key(1));
    let mut source = consumer.accept().await;
    source.watched(1).await;
    let mut first = image(1, 1, 5, &[("name", "four")]);
    first.provider_plan_hash = plan_hash;
    source.send(Reply::Image(Box::new(first))).await;
    source.renewed(5).await;
    assert_eq!(source.asked().await, plan_hash);
    let data = Reply::PlanData { plan_hash, bytes };
    source.send(data).await;
    assert_eq!(source.asked().await, import);
    assert!(consumer.pending(1).await);
    let data = Reply::PlanData {
        plan_hash: import,
        bytes: imported,
    };
    source.send(data).await;
    let shown = consumer.image(1).await.unwrap();
    assert_eq!(shown.plan.verified().hash(), plan_hash);
}

#[tokio::test(start_paused = true)]
async fn an_image_whose_plan_does_not_verify_is_unavailable() {
    use commonfabric_core_ir::{
        bundle::content_hash,
        plan::{SubPlanTarget, decode_executable, encode_executable},
    };
    let [(composed, _), _] = composed();
    // Makes the plan import `hash` in place of what it needs.
    let importing = |hash| {
        let mut plan = decode_executable(&composed).unwrap();
        for sub in plan.sub_plans.values_mut() {
            sub.target = SubPlanTarget::Plan { hash };
        }
        encode_executable(&plan).unwrap()
    };
    let named = |bytes: Vec<u8>| (PlanHash(content_hash(&bytes)), bytes);
    let junk = named(b"junk".to_vec());
    let (over, wrong) = (named(importing(junk.0)), named(importing(PLAN.1)));
    let profile = named(PLAN.0.clone());
    for (case, plans) in [
        ("no plan", vec![junk.clone()]),
        ("an import that is no plan", vec![over, junk]),
        ("the wrong import", vec![wrong, profile]),
    ] {
        let mut consumer = Consumer::serving();
        consumer.view.need(key(1));
        let mut source = consumer.accept().await;
        source.watched(1).await;
        let mut first = image(1, 1, 5, &[("name", "x")]);
        first.provider_plan_hash = plans[0].0;
        source.send(Reply::Image(Box::new(first))).await;
        source.renewed(5).await;
        for (plan_hash, bytes) in plans {
            assert_eq!(source.asked().await, plan_hash);
            source.send(Reply::PlanData { plan_hash, bytes }).await;
        }
        let held = consumer.get(1).await;
        assert!(matches!(held, RemoteLookup::Unavailable), "{case}");
    }
}

/// A source refuses a plan whose watch it refused meanwhile, with the reply
/// that refuses the space.
#[tokio::test(start_paused = true)]
async fn a_refused_plan_withdraws_the_images_and_asks_again() {
    let mut consumer = Consumer::serving();
    let mut source = consumer.shown("Ada").await;
    let mut other = image(1, 1, 6, &[("name", "Grace")]);
    other.provider_plan_hash = PlanHash([8; 32]);
    source.send(Reply::Image(Box::new(other))).await;
    source.renewed(6).await;
    source.asked().await;
    source.send(Reply::Refused { watch_id: None }).await;
    assert!(consumer.pending(1).await);
    let mut source = consumer.accept().await;
    source.watched(1).await;
    source.send(Reply::Refused { watch_id: None }).await;
    assert!(consumer.refused(1).await);
}

#[tokio::test(start_paused = true)]
async fn a_source_that_breaks_the_protocol_loses_the_stream() {
    let renewed = |seq, cut| Reply::Renewed { seq, cut };
    let odd = wire::Cut {
        generation: 1,
        ..cut(1, 9)
    };
    // The stream has shown an image at position 5, and its second renewal is
    // outstanding.
    for replies in [
        vec![Reply::Image(Box::new(image(1, 2, 6, &[])))],
        vec![Reply::Image(Box::new(image(9, 1, 6, &[])))],
        vec![Reply::Refused { watch_id: Some(9) }],
        vec![renewed(7, cut(1, 6))],
        vec![renewed(2, cut(2, 6))],
        vec![renewed(2, cut(1, 4))],
        vec![renewed(2, odd)],
        vec![Reply::PlanData {
            plan_hash: PLAN.1,
            bytes: PLAN.0.clone(),
        }],
    ] {
        let mut consumer = Consumer::serving();
        let mut source = consumer.shown("Ada").await;
        consumer.read_for(5).await;
        assert_eq!(source.renewal().await, 2);
        let case = format!("{replies:?}");
        for reply in replies {
            source.send(reply).await;
        }
        let next = tokio::time::timeout(Duration::from_secs(1), consumer.accept());
        next.await.expect(&case);
        assert_eq!(consumer.name(1).await.as_deref(), Some("Ada"), "{case}");
    }

    // Bytes that are no message end the stream as well.
    let mut consumer = Consumer::serving();
    let mut source = consumer.shown("Ada").await;
    write_frame(&mut source.writer, b"junk").await.unwrap();
    consumer.accept().await;
}

/// XSPACE-26. The last reader leaving closes the stream, and so does the end
/// of the viewer's session.
#[tokio::test(start_paused = true)]
async fn a_stream_that_nobody_reads_is_closed() {
    let mut consumer = Consumer::serving();
    let mut source = consumer.shown("Ada").await;
    consumer.view.need(key(2));
    source.watch().await;
    source.image(2, "Bob", 6).await;
    source.renewed(6).await;
    for position in 7..10 {
        consumer.read_for(4).await;
        match source.next().await {
            Some(Request::Unwatch { watch_id }) => assert_eq!(watch_id, 2),
            Some(Request::Renew { seq }) => {
                let cut = cut(1, position);
                source.send(Reply::Renewed { seq, cut }).await;
                continue;
            }
            other => panic!("{other:?}"),
        }
        break;
    }
    // The source sent this before it learned that the watch had ended.
    source.image(2, "Cleo", 9).await;
    source.renewed(9).await;
    assert!(!matches!(consumer.get(2).await, RemoteLookup::Ready(image)
        if image.cut.position == 9));
    drop(consumer.session);
    assert!(source.closed().await);
    assert!(consumer.streams.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_viewer_whose_session_ends_before_a_stream_opens_opens_none() {
    let mut consumer = Consumer::new(Some(Route::Moving));
    consumer.view.need(key(1));
    assert!(consumer.pending(1).await);
    drop(consumer.session);
    consumer.route.send_replace(Some(serving("one", 1)));
    tokio::time::sleep(TICK).await;
    assert!(consumer.streams.try_recv().is_err());
    assert!(matches!(
        consumer.view.get(&key(1)),
        RemoteLookup::Unavailable
    ));
}

#[tokio::test(start_paused = true)]
async fn a_viewer_whose_session_ends_while_a_stream_opens_sends_no_evidence() {
    let mut consumer = Consumer::serving();
    consumer.slow.send_replace(true);
    consumer.view.need(key(1));
    let (_, mut stream) = consumer.streams.recv().await.unwrap();
    drop(consumer.session);
    consumer.slow.send_replace(false);
    let sent = read_frame(&mut stream, MAX_FRAME_BYTES).await.unwrap();
    assert!(sent.is_none());
}

#[tokio::test(start_paused = true)]
async fn an_interface_without_exports_still_shows_that_its_instance_exists() {
    let mut consumer = Consumer::serving();
    let bare = ImageKey {
        exports: Arc::default(),
        ..key(1)
    };
    consumer.view.need(bare.clone());
    let mut source = consumer.accept().await;
    assert_eq!(
        source.watch().await.export_names,
        BTreeSet::from(["$".to_owned()])
    );
    let mut empty = image(1, 1, 5, &[]);
    empty.pending = [("$".into(), Pending::Unavailable)].into();
    source.send(Reply::Image(Box::new(empty))).await;
    source.renewed(5).await;
    source.plan().await;
    tokio::time::sleep(TICK).await;
    assert!(matches!(consumer.view.get(&bare), RemoteLookup::Ready(_)));
}

/// A request over its size limit cannot be sent, however often it is tried.
#[tokio::test(start_paused = true)]
async fn evidence_too_large_to_send_makes_the_space_unavailable() {
    let consumer = Consumer::serving();
    let session = Arc::new(ForwardedSession {
        delegation: Some(vec![0; wire::MAX_REQUEST_BYTES]),
        ..(*consumer.session).clone()
    });
    consumer.view.admit(VIEWER, AUTHORITY, &session);
    consumer.view.need(key(1));
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(consumer.unavailable(1).await);
}

#[tokio::test(start_paused = true)]
async fn dropping_the_view_closes_its_streams() {
    let mut consumer = Consumer::serving();
    let mut source = consumer.shown("Ada").await;
    drop(consumer.view);
    assert!(source.closed().await);
}
