//! Checks that a space reads instances on another server without waiting for
//! that server.

use std::{
    collections::VecDeque,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use commonfabric_core_abi::administration::Options;
use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, CompiledPlan, LockMode, compile_in_process,
};
use commonfabric_core_exec::{Datum, Reference, RowKey, Value};
use commonfabric_core_ir::plan::{InputId, PlanHash, TypeDef, ViewId};
use commonfabric_core_kernel::Atom;
use commonfabric_core_protocol::{
    argument::{Argument, encode_arguments},
    payload::{Edit, decode_projection},
};
use commonfabric_core_store::{
    instances::{Binding, Labeled, Source},
    schema::{BlobRef, Value as Stored, admin::Subject},
};
use futures_util::FutureExt;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use super::*;
use crate::{
    HostResult,
    directory::{
        CreationPolicy, Directory,
        create::Turn,
        files::{Fetched, Location},
        routing::{
            Admission, DeliveryQueue,
            tests::{self, AuthorityCase},
        },
    },
    http::socket::Request,
    http::{LookupPool, lookup_pool},
    interconnect::GateTable,
    lifecycle::{Deployment, Lease},
    protocol::{
        ClientMessage, Disposition, EventMessage, Outcome, ReasonClass, Refusal, ServerMessage,
        SubscribeMessage, ViewWindow,
    },
};

const PEOPLE: &str = r#"
import {pattern, handler, isSyncing, isUnavailable, UI, type PatternState,
    type InstanceRef, type Default} from "@commonfabric/pattern-language";
type Entry = {profile:InstanceRef<{name:string}>};
type State = {profiles:Default<Entry[],[]>; greeting:Default<string,"none">};
const addProfile = handler<Entry,State>(({profile},s)=>{
    if (s.profiles.find(row=>row.profile===profile)===undefined) s.profiles.push({profile});
});
const greet = handler<Entry,State>(({profile},s)=>{s.greeting=profile.name;});
const greetLast = handler<void,State>((_,s)=>{
    for (const row of s.profiles) s.greeting=row.profile.name;
});
const clear = handler<void,State>((_,s)=>{s.greeting="none";});
const sign = handler<{text:string},State>(({text},s)=>{s.greeting=text;});
export default pattern((s:PatternState<State>)=>({
    addProfile:addProfile(s), greet:greet(s), sign:sign(s),
    names:s.profiles.map(row=>isSyncing(row.profile.name) ? "syncing"
        : isUnavailable(row.profile.name) ? "unavailable" : row.profile.name),
    greeting:s.greeting,
    [UI]:<div><button onClick={greetLast(s)}>Greet</button><button onClick={clear(s)}>Clear</button>
        {s.profiles.map(row=><p>{isSyncing(row.profile.name) ? "syncing"
            : isUnavailable(row.profile.name) ? "unavailable" : row.profile.name}</p>)}</div>
}));
"#;

pub(crate) const PROFILE: &str = r#"
import {pattern, type PatternState, type Default} from "@commonfabric/pattern-language";
export default pattern((s:PatternState<{name:Default<string,"">}>)=>({name:s.name}));
"#;

/// A [`PROFILE`] that a verb names.
const NAMED: &str = r#"
import {pattern, handler, type PatternState, type Default} from "@commonfabric/pattern-language";
type State = {name:Default<string,"">};
const rename = handler<{text:string},State>(({text},s)=>{s.name=text;});
export default pattern((s:PatternState<State>)=>({rename:rename(s), name:s.name}));
"#;

/// Reads one element of a referenced list, and nothing else of it.
const TAGGED: &str = r#"
import {pattern, handler, type PatternState, type InstanceRef,
    type Default} from "@commonfabric/pattern-language";
type Entry = {card:InstanceRef<{tags:string[]}>};
type State = {cards:Default<Entry[],[]>; greeting:Default<string,"none">};
const addCard = handler<Entry,State>(({card},s)=>{s.cards.push({card});});
const greet = handler<Entry,State>(({card},s)=>{s.greeting=card.tags.slice(0,1).at(0)??"";});
export default pattern((s:PatternState<State>)=>({
    addCard:addCard(s), greet:greet(s), greeting:s.greeting,
    firsts:s.cards.map(row=>row.card.tags.slice(0,1).at(0)??"")
}));
"#;

const TAGS: &str = r#"
import {pattern, type PatternState, type Default} from "@commonfabric/pattern-language";
export default pattern((s:PatternState<{tags:Default<string,"">}>)=>({tags:s.tags.split(",")}));
"#;

/// Calls a verb of the instance that an event names.
const RELAY: &str = r#"
import {pattern, handler, type PatternState, type InstanceRef, type Default,
    type Verb} from "@commonfabric/pattern-language";
type Entry = {profile:InstanceRef<{name:string}>};
type State = {profiles:Default<Entry[],[]>; greeting:Default<string,"none">};
const addProfile = handler<Entry,State>(({profile},s)=>{s.profiles.push({profile});});
const removeProfile = handler<Entry,State>(({profile},s)=>{
    const row = s.profiles.find(row=>row.profile===profile);
    if (row!==undefined) s.profiles.remove(row);
});
const greetLast = handler<{},State>((_,s)=>{
    s.greeting="nobody";
    for (const row of s.profiles) s.greeting=row.profile.name;
});
const relay = handler<{people:InstanceRef<{greetLast:Verb<{}>}>},State>(({people})=>{
    people.greetLast({});
});
export default pattern((s:PatternState<State>)=>({
    addProfile:addProfile(s), removeProfile:removeProfile(s), greetLast:greetLast(s),
    relay:relay(s), greeting:s.greeting
}));
"#;

const NOTES: &str = r#"
import {pattern, handler, type PatternState, type InstanceRef,
    type Default} from "@commonfabric/pattern-language";
type Entry = {note:InstanceRef<{title?:string}>};
type State = {notes:Default<Entry[],[]>};
const add = handler<Entry,State>(({note},s)=>{s.notes.push({note});});
export default pattern((s:PatternState<State>)=>({
    add:add(s), shown:s.notes.map(row=>row.note.title ?? "untitled")
}));
"#;
const NOTE: &str = r#"
import {pattern, handler, type PatternState} from "@commonfabric/pattern-language";
type State = {title?:string};
const write = handler<{text:string},State>(({text},s)=>{s.title=text;});
export default pattern((s:PatternState<State>)=>({write:write(s), title:s.title}));
"#;
const COVER: &str = r#"
import {pattern, handler, type BlobRef, type PatternState} from "@commonfabric/pattern-language";
type State = {picture?:BlobRef};
const choose = handler<{file:BlobRef},State>(({file},s)=>{s.picture=file;});
export default pattern((s:PatternState<State>)=>({choose:choose(s), picture:s.picture}));
"#;

/// A cover that takes its picture from another cover.
const ALBUM: &str = r#"
import {pattern, handler, type BlobRef, type PatternState, type InstanceRef,
    type Default} from "@commonfabric/pattern-language";
type Entry = {cover:InstanceRef<{picture?:BlobRef}>};
type State = {covers:Default<Entry[],[]>};
const add = handler<Entry,State>(({cover},s)=>{s.covers.push({cover});});
export default pattern((s:PatternState<State>)=>({
    add:add(s), picture:s.covers.at(0)?.cover.picture
}));
"#;

/// Reads two of the three fields that [`ROOM`] exports.
const ROOMS: &str = r#"
import {pattern, handler, type PatternState, type InstanceRef,
    type Default} from "@commonfabric/pattern-language";
type Entry = {card:InstanceRef<{room:{name:string;place:string}}>};
const addCard = handler<Entry,{cards:Default<Entry[],[]>}>(({card},s)=>{s.cards.push({card});});
export default pattern((s:PatternState<{cards:Default<Entry[],[]>}>)=>({
    addCard:addCard(s), rooms:s.cards.map(row=>`${row.card.room.name}, ${row.card.room.place}`)
}));
"#;

const ROOM: &str = r#"
import {pattern, type PatternState} from "@commonfabric/pattern-language";
export default pattern((s:PatternState<{name:string;place:string}>)=>({
    room:{floor:"tiles",name:s.name,place:s.place}
}));
"#;

/// Shows the name of a profile on a public shelf, and of one that only the
/// person who put it there may know about.
const SHELF: &str = r#"
import {pattern, handler, type PatternState, type InstanceRef, type Default, type Confidential,
    type CurrentPrincipal} from "@commonfabric/pattern-language";
type Entry = {profile:InstanceRef<{name:string}>};
type Own = readonly [{type:"https://commonfabric.org/cfc/atom/User"; subject:CurrentPrincipal}];
type State = {profiles:Default<Entry[],[]>; own:Confidential<Default<Entry[],[]>,Own>};
const add = handler<Entry,State>(({profile},s)=>{s.profiles.push({profile});});
const keep = handler<Entry,State>(({profile},s)=>{s.own.push({profile});});
export default pattern((s:PatternState<State>)=>({
    add:add(s), keep:keep(s), kind:"shelf",
    name:s.profiles.at(0)?.profile.name, mine:s.own.at(0)?.profile.name
}));
"#;

/// Stores lines, and gives the lines of its cards. One verb changes the line that
/// it gets, and the other reads the cards itself.
const LINES: &str = r#"
import {pattern, handler, type PatternState, type InstanceRef,
    type Default} from "@commonfabric/pattern-language";
interface Line {text:string}
type Entry = {card:InstanceRef<{texts:Line[]}>};
type State = {lines:Default<Line[],[]>; cards:Default<Entry[],[]>};
const fill = handler<{text:string},State>(({text},s)=>{s.lines.push({text});});
const addCard = handler<Entry,State>(({card},s)=>{s.cards.push({card});});
const mark = handler<{line:Line},State>(({line},_)=>{line.text="marked";});
const markAll = handler<{text:string},State>(({text},s)=>{
    for (const row of s.cards) for (const line of row.card.texts) line.text=text;
});
export default pattern((s:PatternState<State>)=>({
    fill:fill(s), addCard:addCard(s), mark:mark(s), markAll:markAll(s),
    texts:s.lines, own:s.lines.map(line=>line.text),
    given:s.cards.map(row=>({lines:row.card.texts}))
}));
"#;

/// The seed of the key of each session here. A space with this key is the Home
/// of that person.
const PERSON: u8 = 2;
/// The space of an instance on another server.
const ELSEWHERE: SpaceId = [0x77; 32];
const INSTANCE: [u8; 32] = [0x55; 32];
const SECOND: [u8; 32] = [0x56; 32];

pub(crate) fn compile(source: &str) -> (CompileRequest, Box<CompiledPlan>) {
    compile_with(source, Default::default())
}

/// Compiles a pattern that imports from `modules`.
fn compile_with(
    source: &str,
    mut modules: BTreeMap<String, String>,
) -> (CompileRequest, Box<CompiledPlan>) {
    modules.insert("main.tsx".into(), source.into());
    let request = CompileRequest {
        entry: "main.tsx".into(),
        modules,
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    };
    match compile_in_process(&request) {
        CompileResponse::Analyzed {
            executable: Some(plan),
            ..
        } => (request, plan),
        other => panic!("the test pattern does not compile: {other:?}"),
    }
}

/// Verifies a plan after the plans it links to, which come before it.
fn installed(compiled: &CompiledPlan) -> InstalledPlan {
    let mut links = vec![];
    let link = |bytes: &[u8], hash, links: &[InstalledPlan]| {
        let imports: Vec<_> = links.iter().collect();
        InstalledPlan::install_with_imports(bytes, PlanHash(hash), &imports).unwrap()
    };
    for plan in &compiled.links {
        links.push(link(&plan.plan_bytes, plan.plan_hash, &links));
    }
    link(&compiled.plan_bytes, compiled.plan_hash, &links)
}

/// Returns the image of a profile with one name, which anyone may read.
pub(crate) fn profile(name: &str, position: u64) -> ExportImage {
    image(PROFILE, "name", |_| Value::Text(name.into()), position)
}

/// Returns the image of an instance of `source` with one public export. Nested
/// values take the label that `value` receives.
fn image(
    source: &str,
    name: &str,
    value: impl FnOnce(TimedLabel) -> Value,
    position: u64,
) -> ExportImage {
    let compiled = compile(source).1;
    let plan = InstalledPlan::install(&compiled.plan_bytes, PlanHash(compiled.plan_hash)).unwrap();
    let verified = plan.verified();
    let mut columns = verified
        .interface
        .outputs
        .values()
        .flat_map(|o| o.fields.values());
    let column = columns.find(|c| c.name.current == name.into()).unwrap();
    let labels = LabelDictionary::new();
    let value = Datum::new(value(labels.public()), labels.public());
    let field = Field::pack(&verified, &column.ty, &value, &labels).unwrap();
    ExportImage {
        cut: Cut {
            epoch: 1,
            generation: 0,
            position,
        },
        role: Role::Reader,
        audience: Label::default(),
        existence: Label::default(),
        fields: Arc::new([(name.into(), field)].into()),
        pending: Default::default(),
        members: None,
        sources: vec![],
        levels: 0,
        plan: Arc::new(plan),
    }
}

fn ready(image: ExportImage) -> RemoteLookup {
    RemoteLookup::Ready(Arc::new(image))
}

/// Gives the answers a test sets, and reports each request to it.
struct Peers {
    /// Answers to give once each, before `answer`.
    script: Mutex<VecDeque<RemoteLookup>>,
    /// Answers for single instances, in place of `answer`.
    instances: Mutex<BTreeMap<[u8; 32], RemoteLookup>>,
    answer: Mutex<RemoteLookup>,
    requests: UnboundedSender<ImageKey>,
    arrivals: OnceLock<Arrivals>,
    /// Whether this server can reach no other.
    alone: AtomicBool,
}

impl Peers {
    fn answer(&self, lookup: RemoteLookup) {
        *self.answer.lock().unwrap() = lookup;
        self.arrivals.get().unwrap().changed(ELSEWHERE);
    }
}

impl RemoteView for Peers {
    fn get(&self, key: &ImageKey) -> RemoteLookup {
        assert_eq!(key.space, ELSEWHERE);
        assert!([INSTANCE, SECOND].contains(key.instance.as_bytes()));
        let scripted = self.script.lock().unwrap().pop_front();
        scripted
            .or_else(|| {
                let instances = self.instances.lock().unwrap();
                instances.get(key.instance.as_bytes()).cloned()
            })
            .unwrap_or_else(|| self.answer.lock().unwrap().clone())
    }

    fn need(&self, key: ImageKey) {
        self.requests.send(key).unwrap();
    }

    fn attach(&self, arrivals: Arrivals) {
        assert!(self.arrivals.set(arrivals).is_ok());
    }

    fn connected(&self) -> bool {
        !self.alone.load(Ordering::Relaxed)
    }
}

struct Client {
    _lease: Lease,
    peer: Arc<Peer>,
    output: DeliveryQueue,
}

impl Client {
    async fn next(&mut self) -> ServerMessage {
        let (bytes, _) = self.output.recv().await.unwrap();
        ServerMessage::decode_positioned(&bytes).unwrap().0
    }

    /// Returns the answer to the next event that settles.
    async fn outcome(&mut self) -> (Vec<u8>, Outcome) {
        loop {
            match self.next().await {
                ServerMessage::Frame(frame) => {
                    if let Some(event) = frame.replies.into_iter().chain(frame.outcomes).next() {
                        return (event.client_event_id, event.kind);
                    }
                }
                other => panic!("unexpected {other:?}"),
            }
        }
    }

    /// Returns the text fields that the next delivery sets.
    async fn texts(&mut self) -> Vec<String> {
        texts(self.next().await)
    }

    fn is_silent(&mut self) -> bool {
        self.output.try_recv().is_err()
    }
}

/// A space on the server, and its one instance.
struct Place {
    home: SpaceId,
    people: [u8; 32],
    plan: InstalledPlan,
    handlers: std::collections::BTreeMap<String, u32>,
}

impl Place {
    /// Creates a space with a key made from `seed`, and an instance of the
    /// compiled pattern there.
    async fn install(
        directory: &Directory,
        gate: &GateTable,
        peer: &Peer,
        seed: u8,
        (request, compiled): (CompileRequest, Box<CompiledPlan>),
    ) -> HostResult<Self> {
        use commonfabric_core_identity::SigningKey;
        gate.open(&did(&SigningKey::from_seed(&[seed; 32]).did().digest()), 1);
        let plan = installed(&compiled);
        let lineage = plan.verified().header.lineage;
        let root = (seed == PERSON).then_some(lineage);
        let (home, _) = tests::create_rooted(directory, peer, seed, root)?;
        let owner = Binding {
            source: Source::Value(Labeled {
                value: commonfabric_core_store::schema::Value::Text(
                    did(&peer.session.principal.0).as_str().into(),
                ),
                label: 0,
            }),
            fields: Default::default(),
            allow_skip: false,
        };
        // An instance that names its owner belongs to the space's owner.
        let executable = plan.verified();
        let bindings = executable
            .inputs
            .iter()
            .filter(|(_, input)| {
                matches!(executable.types[input.ty.0 as usize], TypeDef::Principal)
            })
            .map(|(&id, _)| (id, owner.clone()))
            .collect();
        let handlers = compiled.updated_lock.handlers.active.clone();
        let mut turn = directory.shared.turn(home).await?;
        turn.slot.wake(&directory.shared, home)?;
        let live = turn.slot.live.as_mut().unwrap();
        live.save_system(peer.session, lineage, request, compiled)?;
        let people = instantiate(live, peer, lineage, &bindings, 33);
        for label in crate::exec_core::principal_labels(peer.session.principal) {
            live.core.admin_class(label).unwrap();
        }
        // The save and instantiation ran outside the row queue. Its first
        // verb needs the image at the end of both administrative batches.
        turn.slot
            .update(|live| live.advance_image(&directory.shared.policy))?;
        Ok(Self {
            home,
            people,
            plan,
            handlers,
        })
    }
}

/// One server that hosts a space with a [`PEOPLE`] instance.
struct Host {
    _root: tempfile::TempDir,
    deployment: Deployment,
    directory: Directory,
    lookups: Arc<LookupPool>,
    gate: Arc<GateTable>,
    peers: Arc<Peers>,
    requests: UnboundedReceiver<ImageKey>,
    /// Where the events and subscriptions of a test go.
    place: Place,
}

impl std::ops::Deref for Host {
    type Target = Place;

    fn deref(&self) -> &Place {
        &self.place
    }
}

/// Drops the answers that a space kept from earlier reads of other spaces. Such
/// an answer stays valid until its space changes, and needs no turn.
fn forget(turn: &Turn) {
    if let Some(live) = &turn.slot.live {
        live.notes.foreign.borrow_mut().clear();
    }
}

impl Host {
    async fn new(answer: RemoteLookup) -> HostResult<Self> {
        Self::with(PEOPLE, answer).await
    }

    async fn with(source: &str, answer: RemoteLookup) -> HostResult<Self> {
        Self::install(compile(source), answer).await
    }

    async fn install(
        compiled: (CompileRequest, Box<CompiledPlan>),
        answer: RemoteLookup,
    ) -> HostResult<Self> {
        use commonfabric_core_identity::SigningKey;
        let deployment = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _) = tests::connect(&deployment);
        let root = tempfile::tempdir()?;
        let gate = Arc::new(GateTable::default());
        let (sender, requests) = unbounded_channel();
        let peers = Arc::new(Peers {
            script: Default::default(),
            instances: Default::default(),
            answer: Mutex::new(answer),
            requests: sender,
            arrivals: Default::default(),
            alone: Default::default(),
        });
        let policy = CreationPolicy {
            default: Some(4),
            max_file_bytes: 1024,
            max_pending_file_bytes: 1024,
            upload_lifetime_ms: 60_000,
            ..Default::default()
        };
        let directory =
            Directory::with_remote_view(root.path(), policy, gate.clone(), peers.clone())?;
        let place = Place::install(&directory, &gate, &peer, 3, compiled).await?;
        Ok(Self {
            _root: root,
            deployment,
            directory,
            lookups: Arc::new(lookup_pool()?),
            gate,
            peers,
            requests,
            place,
        })
    }

    /// Creates another instance of the pattern, which `client` may name.
    async fn instance(&self, client: &Client) -> HostResult<[u8; 32]> {
        let lineage = self.plan.verified().header.lineage;
        let mut turn = self.directory.shared.turn(self.home).await?;
        let live = turn.slot.live.as_mut().unwrap();
        let id = instantiate(live, &client.peer, lineage, &Default::default(), 34);
        turn.slot
            .update(|live| live.advance_image(&self.directory.shared.policy))?;
        client.peer.ids.lock().unwrap().sent(self.home, id);
        Ok(id)
    }

    /// Sends what follows to an instance of `source` in a space of its own.
    /// Returns the place that the host had before.
    async fn open(&mut self, client: &Client, seed: u8, source: &str) -> HostResult<Place> {
        let peer = &client.peer;
        let place =
            Place::install(&self.directory, &self.gate, peer, seed, compile(source)).await?;
        let mut ids = peer.ids.lock().unwrap();
        ids.sent(place.home, place.people);
        Ok(std::mem::replace(&mut self.place, place))
    }

    /// An empty [`ALBUM`], and a [`COVER`] with a picture in the returned place.
    async fn beside_cover() -> HostResult<(Self, Client, Place)> {
        let mut host = Self::with(ALBUM, RemoteLookup::Refused).await?;
        let mut client = host.connect();
        let album = host.open(&client, 4, COVER).await?;
        let file = host.upload(&client, b"picture").await?;
        let choose = host.event("choose", file, 1);
        committed(host.settle(&mut client, choose).await?);
        let cover = std::mem::replace(&mut host.place, album);
        Ok((host, client, cover))
    }

    /// An [`ALBUM`] that shows the picture of a [`COVER`] in the returned place.
    async fn with_cover() -> HostResult<(Self, Client, Place)> {
        let (host, mut client, cover) = Self::beside_cover().await?;
        let link = host.link("add", cover.home, cover.people, 2);
        committed(host.settle(&mut client, link).await?);
        Ok((host, client, cover))
    }

    /// Makes one attempt to fetch the file at `at`, without the answers that
    /// the spaces kept. Maintenance can hold a space at any time, so the attempt
    /// has the turns of `others` too, as a request that repeats does.
    async fn fetch(
        &self,
        client: &Client,
        at: &Location,
        others: &[SpaceId],
    ) -> HostResult<Fetched> {
        let shared = &self.directory.shared;
        let spaces = others.iter().copied().chain([self.home]).collect();
        let turns = shared.ordered_turns(&spaces).await;
        let mut turns = turns.ok_or("a space did not give its turn")?;
        turns.values().for_each(forget);
        let mut page = turns.remove(&self.home).unwrap();
        Ok(shared.fetch(&mut page, turns, &client.peer, at))
    }

    /// Uploads a file to the current space.
    async fn upload(&self, client: &Client, bytes: &[u8]) -> HostResult<Argument> {
        let shared = &self.directory.shared;
        let turn = shared.turn(self.home).await?;
        let reply = shared
            .upload(turn, &client.peer, "image/png".into(), bytes, false)?
            .unwrap()
            .unwrap();
        let receipt = hex::decode(reply["receipt"].as_str().unwrap()).unwrap();
        Ok(Argument::Blob(Box::new(self.file(bytes)), receipt))
    }

    /// The reference to a file of the current space.
    fn file(&self, bytes: &[u8]) -> BlobRef {
        BlobRef {
            space: self.home,
            hash: commonfabric_core_ir::bundle::content_hash(bytes),
            size: bytes.len() as u64,
            media_type: "image/png".into(),
            upload: None,
        }
    }

    /// Opens another session of the space's owner.
    fn connect(&self) -> Client {
        self.open_session(AuthorityCase::Direct)
    }

    fn open_session(&self, authority: AuthorityCase) -> Client {
        let (lease, peer, output) = tests::connect_writer(&self.deployment, authority);
        peer.ids.lock().unwrap().sent(self.home, self.people);
        Client {
            _lease: lease,
            peer,
            output,
        }
    }

    /// Opens a browser session of the space's owner.
    fn browse(&self) -> Client {
        let mut client = self.connect();
        Arc::get_mut(&mut client.peer).unwrap().engine = true;
        client
    }

    fn event(&self, verb: &str, argument: Argument, id: u8) -> EventMessage {
        self.event_with(verb, |fields| [(fields[0], argument)].into(), id)
    }

    /// Calls a verb that takes nothing.
    fn void(&self, verb: &str, id: u8) -> EventMessage {
        self.event_with(verb, |_| Default::default(), id)
    }

    /// Calls a verb with arguments for some of its fields, which come in the
    /// order of their names.
    fn event_with(
        &self,
        verb: &str,
        arguments: impl FnOnce(&[u32]) -> BTreeMap<u32, Argument>,
        id: u8,
    ) -> EventMessage {
        let plan = self.plan.verified();
        let (verb, handler) = plan
            .handlers
            .values()
            .find_map(|handler| {
                let id = handler.exported_verb?;
                (plan.interface.verbs[&id].name.current == verb.into()).then_some((id, handler))
            })
            .unwrap();
        let fields: Vec<_> = match &plan.types[handler.argument_row_type.0 as usize] {
            TypeDef::Row { fields } => fields.keys().map(|field| field.0).collect(),
            _ => vec![],
        };
        self.message(verb.0, &arguments(&fields), id)
    }

    /// A click on a control of the pattern's page.
    fn action(&self, handler: &str, id: u8) -> EventMessage {
        let handler = self.handlers[&format!("entry#{handler}")];
        self.message(handler, &Default::default(), id)
    }

    fn message(
        &self,
        handler: u32,
        arguments: &std::collections::BTreeMap<u32, Argument>,
        id: u8,
    ) -> EventMessage {
        EventMessage {
            space: self.home.to_vec(),
            instance: self.people.to_vec(),
            handler,
            client_event_id: vec![id; 32],
            plan: Some(self.plan.verified().hash().0),
            created_at_ms: crate::lifecycle::now() as f64,
            arguments: encode_arguments(arguments).unwrap(),
            evidence: None,
            session_values: vec![],
            owning_row: None,
            dependencies: vec![],
            statement: vec![],
        }
    }

    fn remote(&self, verb: &str, id: u8) -> EventMessage {
        self.refer(verb, INSTANCE, id)
    }

    fn refer(&self, verb: &str, instance: [u8; 32], id: u8) -> EventMessage {
        self.link(verb, ELSEWHERE, instance, id)
    }

    fn link(&self, verb: &str, space: SpaceId, instance: [u8; 32], id: u8) -> EventMessage {
        self.event(verb, Argument::ExternalInstance { space, instance }, id)
    }

    fn sign(&self, text: &str, id: u8) -> EventMessage {
        self.event("sign", Argument::Text(text.into()), id)
    }

    /// Admits an event as a socket does. The result resolves once the event
    /// has its answer.
    fn send(
        &self,
        client: &Client,
        event: EventMessage,
    ) -> tokio::task::JoinHandle<HostResult<()>> {
        let shared = self.directory.shared.clone();
        let lookups = self.lookups.clone();
        let peer = client.peer.clone();
        let permit = shared.admit_local(self.home).unwrap();
        let mut request = Request::View(ClientMessage::Event(event), Default::default());
        let place = Some(crate::directory::next_place());
        let admission = shared.admit(&peer, &mut request, true, place).unwrap();
        tokio::spawn(async move {
            let admission = (admission, permit);
            shared
                .enqueue(&lookups, peer, admission, request, Options::default())
                .await
        })
    }

    async fn settle(&self, client: &mut Client, event: EventMessage) -> HostResult<Outcome> {
        let id = event.client_event_id.clone();
        self.send(client, event).await??;
        let (settled, outcome) = client.outcome().await;
        assert_eq!(settled, id);
        Ok(outcome)
    }

    /// Returns the view that gives an output.
    fn output(&self, name: &str) -> ViewId {
        let plan = self.plan.verified();
        let mut outputs = plan.interface.outputs.iter();
        *outputs
            .find(|(_, o)| {
                o.name.current == name.into()
                    || o.fields.values().any(|f| f.name.current == name.into())
            })
            .unwrap()
            .0
    }

    /// Subscribes to an output and returns the texts it first shows.
    async fn subscribe(&self, client: &mut Client, output: &str) -> HostResult<Vec<String>> {
        self.show(client, self.output(output)).await
    }

    /// Subscribes to a view and returns the texts it first shows.
    async fn show(&self, client: &mut Client, view: ViewId) -> HostResult<Vec<String>> {
        Ok(texts(self.reply(client, view).await?))
    }

    /// Subscribes to an output and returns the answer.
    async fn answer(&self, client: &mut Client, output: &str) -> HostResult<ServerMessage> {
        self.reply(client, self.output(output)).await
    }

    /// Subscribes to a view and returns the answer. The server asks a page to
    /// repeat while other work holds a space that the view reads.
    async fn reply(&self, client: &mut Client, view: ViewId) -> HostResult<ServerMessage> {
        loop {
            self.request(client, view).await?;
            match client.next().await {
                ServerMessage::Refusal(message)
                    if matches!(message.reason, Refusal::Busy { .. }) =>
                {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                reply => return Ok(reply),
            }
        }
    }

    /// Subscribes to an output that shows one file, and returns its place.
    async fn locate(&self, client: &mut Client, output: &str) -> HostResult<Location> {
        let reply = self.answer(client, output).await?;
        let ServerMessage::First(first) = reply else {
            panic!("no first delivery: {reply:?}")
        };
        if let Some(at) = self.file_location(&first.rows, false) {
            return Ok(at);
        }
        self.wait_for_file(client, first.sub_id).await
    }

    /// Maintenance can hold the space of the file when the page opens. The
    /// same subscription gets the file when the space answers (XSPACE-56).
    async fn wait_for_file(&self, client: &mut Client, sub: u32) -> HostResult<Location> {
        let arrival = async {
            loop {
                let message = client.next().await;
                let ServerMessage::Frame(frame) = message else {
                    panic!("expected an update to the file, got {message:?}")
                };
                for update in frame.deltas {
                    if update.sub_id == sub
                        && let Some(at) = self.file_location(&update.delta, true)
                    {
                        return at;
                    }
                }
            }
        };
        Ok(tokio::time::timeout(Duration::from_secs(60), arrival).await?)
    }

    /// Returns nothing only while the picture is still loading.
    fn file_location(&self, rows: &[u8], delta: bool) -> Option<Location> {
        let mut found = vec![];
        let mut loading = false;
        for ((view, _), edits) in decode_projection(rows, delta).unwrap() {
            for edit in edits {
                let Edit::Update { id, fields, .. } = edit else {
                    continue;
                };
                for (column, field) in fields {
                    loading |= field.as_ref().and_then(|field| field.reason)
                        == Some(UnavailableReason::Syncing);
                    let path = match field.and_then(|field| field.value) {
                        Some(Stored::Blob(_)) => vec![],
                        Some(Stored::Record(parts))
                            if matches!(parts.get(&0), Some(Stored::Blob(_))) =>
                        {
                            vec![0]
                        }
                        _ => continue,
                    };
                    found.push(Location {
                        instance: self.people,
                        view: view.0,
                        row: *id.as_bytes(),
                        column,
                        path,
                    });
                }
            }
        }
        if loading && found.is_empty() {
            return None;
        }
        assert_eq!(found.len(), 1);
        found.pop()
    }

    /// Subscribes to an output and returns the one stored row that it names.
    async fn named(&self, client: &mut Client, output: &str) -> HostResult<RowKey> {
        let reply = self.answer(client, output).await?;
        let ServerMessage::First(first) = reply else {
            panic!("no first delivery: {reply:?}")
        };
        let mut found = vec![];
        for edit in decode_projection(&first.rows, false)
            .unwrap()
            .values()
            .flatten()
        {
            let Edit::Update { fields, .. } = edit else {
                continue;
            };
            for field in fields.values().flatten() {
                let rows = field.references.iter();
                found.extend(rows.map(|(&id, &relation)| RowKey {
                    relation,
                    id: Id::from_bytes(id),
                }));
            }
        }
        assert_eq!(found.len(), 1, "{output}: {found:?}");
        Ok(found.remove(0))
    }

    /// Returns the texts of a row in the store of the space.
    async fn stored(&self, row: &RowKey) -> HostResult<Vec<String>> {
        let turn = self.directory.shared.turn(self.home).await?;
        let store = turn.slot.live.as_ref().unwrap().core.store();
        let mut found = vec![];
        for relation in store.read(|s| Ok(s.relations()))? {
            let rows = store.read(|s| s.scan_relation(relation))?;
            found.extend(rows.into_iter().filter(|r| r.id == *row.id.as_bytes()));
        }
        assert_eq!(found.len(), 1, "{found:?}");
        let texts = found[0].fields.values().filter_map(|value| match value {
            Stored::Text(bytes) => Some(String::from_utf8(bytes.clone()).unwrap()),
            _ => None,
        });
        Ok(texts.collect())
    }

    async fn request(&self, client: &Client, view: ViewId) -> HostResult<()> {
        let request = SubscribeMessage {
            sub_id: 1,
            request_id: 1,
            space: self.home.to_vec(),
            instance: self.people.to_vec(),
            view: view.0,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 10,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
            session_values: vec![],
        };
        let shared = self.directory.shared.clone();
        let turn = shared.turn(self.home).await?;
        let peer = client.peer.clone();
        tokio::task::spawn_blocking(move || -> Result<(), String> {
            shared
                .dispatch(
                    Some(turn),
                    Admission::default(),
                    &peer,
                    Request::View(ClientMessage::Subscribe(request), Default::default()),
                    Options::default(),
                    Default::default(),
                )
                .map_err(|error| error.to_string())
        })
        .await??;
        Ok(())
    }
}

/// Commits a new instance of `lineage` as event `key`.
fn instantiate(
    live: &mut crate::directory::create::Live,
    peer: &Peer,
    lineage: commonfabric_core_ir::plan::LineageId,
    bindings: &BTreeMap<InputId, Binding>,
    key: u8,
) -> [u8; 32] {
    let created = live
        .core
        .instantiate_event(
            peer.session,
            lineage,
            bindings,
            false,
            crate::lifecycle::now() as i64,
            Some((&[key; 32], live.position + 1)),
        )
        .unwrap();
    live.position += 1;
    *created.instance_id.as_bytes()
}

/// Returns the text fields that a delivery sets.
fn texts(message: ServerMessage) -> Vec<String> {
    let (rows, delta) = match message {
        ServerMessage::First(first) => (first.rows, false),
        ServerMessage::Frame(mut frame) => (frame.deltas.remove(0).delta, true),
        other => panic!("unexpected {other:?}"),
    };
    decode_projection(&rows, delta)
        .unwrap()
        .values()
        .flatten()
        .filter_map(|edit| match edit {
            Edit::Update { fields, .. } => Some(fields),
            _ => None,
        })
        .flat_map(|fields| fields.values().flatten())
        .filter_map(|field| match &field.value {
            Some(commonfabric_core_store::schema::Value::Text(bytes)) => {
                Some(String::from_utf8(bytes.clone()).unwrap())
            }
            _ => None,
        })
        .collect()
}

/// Checks that a client has to ask for its page again, and returns the delay.
fn deferred(message: &ServerMessage) -> u32 {
    match message {
        ServerMessage::Refusal(answer) => match answer.reason {
            Refusal::Busy { retry_after_ms } => retry_after_ms,
            _ => panic!("the page was refused: {message:?}"),
        },
        _ => panic!("the page was shown: {message:?}"),
    }
}

/// The space position at which an event committed.
fn committed(outcome: Outcome) -> u64 {
    match outcome {
        Outcome::Receipt(receipt) => match receipt.disposition {
            Disposition::Committed { positions, .. } => positions.space,
            other => panic!("the event did not commit: {other:?}"),
        },
        other => panic!("the event did not commit: {other:?}"),
    }
}

fn rejected(outcome: Outcome) -> ReasonClass {
    match outcome {
        Outcome::Rejected { reason } => reason.class(),
        other => panic!("the event was settled: {other:?}"),
    }
}

#[tokio::test]
async fn a_stalled_peer_holds_up_neither_other_sessions_nor_a_seal() -> HostResult<()> {
    let mut host = Host::new(RemoteLookup::Pending).await?;
    let (mut first, mut second) = (host.connect(), host.connect());
    let waiting = host.send(&first, host.remote("addProfile", 1));
    let key = host.requests.recv().await.unwrap();
    assert_eq!(key.viewer, first.peer.session.principal);

    committed(host.settle(&mut second, host.sign("hello", 2)).await?);
    // The wait holds no runtime thread, so another timer still fires.
    tokio::time::sleep(Duration::from_millis(1)).await;

    let name = did(&host.home);
    assert_eq!(host.gate.in_flight(&name), 0);
    host.gate.seal(&name);
    host.directory.shared.evict(host.home).await?;
    assert!(!waiting.is_finished());
    assert!(first.is_silent());

    // The space has no writer here when the image arrives.
    host.peers.answer(ready(profile("Ada", 1)));
    waiting.await??;
    let (id, outcome) = first.outcome().await;
    assert_eq!(id, [1; 32]);
    assert!(matches!(outcome, Outcome::Busy { .. }), "{outcome:?}");
    Ok(())
}

/// A copy of the log can take seconds, and a person who saves meanwhile must
/// not wait for it because somebody imports into the same space.
#[tokio::test]
async fn t_store_34_a_large_event_waits_for_the_log_without_the_turn() -> HostResult<()> {
    use commonfabric_core_store::binding::COMMIT_PAGES;

    let host = Host::new(RemoteLookup::Refused).await?;
    let (mut importer, mut other) = (host.connect(), host.connect());
    let mut late = host.connect();
    let mut held = None;
    let mut turn = host.directory.shared.turn(host.home).await?;
    turn.slot.update(|mut live| {
        let (mut store, resume) = live.core.pause_rows()?;
        held = Some(store.hold_log_copies_for_test()?);
        store.fill_wal_for_test(COMMIT_PAGES as u32)?;
        live.core = resume(store)?;
        Ok(live)
    })?;
    drop(turn);

    let import = host.send(&importer, host.sign(&"a".repeat(40_000), 1));
    let after = host.send(&importer, host.sign("after", 2));
    let small = host.settle(&mut other, host.sign("small", 3));
    let small = tokio::time::timeout(Duration::from_secs(10), small).await;
    let position = committed(small.expect("a small event waited for the log")?);
    assert!(!import.is_finished() && !after.is_finished());
    assert!(importer.is_silent());

    // The work in the background leaves the room in the log to such events.
    let mut turn = host.directory.shared.turn(host.home).await?;
    let live = turn.slot.live.as_mut().unwrap();
    assert!(live.application.maintain(&mut live.core).is_err());
    drop(turn);

    // Another large event fits the active queue but cannot wait beside the
    // import. Even repeated attempts leave just the import's callback.
    let mut overflow = host.connect();
    Arc::get_mut(&mut overflow.peer)
        .unwrap()
        .limits
        .max_queue_bytes = 100_000;
    for _ in 0..2 {
        let event = host.sign(&"b".repeat(40_000), 6);
        let send = host.settle(&mut overflow, event);
        let outcome = tokio::time::timeout(Duration::from_secs(10), send)
            .await
            .expect("an overflow event waited for the log")?;
        assert!(matches!(outcome, Outcome::Busy { .. }), "{outcome:?}");
    }
    let turn = host.directory.shared.turn(host.home).await?;
    let store = turn.slot.live.as_ref().unwrap().core.store();
    assert_eq!(store.log_waiters_for_test()?, 1);
    drop(turn);

    // An event behind an earlier one that its sender repeats does not wait here.
    let mut admission = Admission::default();
    admission.aside = Some(Default::default());
    late.peer.await_repeat(&admission, host.home, &[4; 32]);
    let repeated = host.send(&late, host.sign(&"b".repeat(40_000), 5));
    let repeated = tokio::time::timeout(Duration::from_secs(10), repeated).await;
    repeated.expect("an event waited behind one that its sender repeats")??;
    let (event, outcome) = late.outcome().await;
    assert_eq!(event, [5; 32]);
    assert!(matches!(outcome, Outcome::Busy { .. }), "{outcome:?}");

    drop(held);
    for id in [1, 2] {
        let (settled, outcome) = importer.outcome().await;
        assert_eq!(settled, [id; 32]);
        assert_eq!(committed(outcome), position + u64::from(id));
    }
    import.await??;
    after.await??;
    let turn = host.directory.shared.turn(host.home).await?;
    assert!(
        !turn
            .slot
            .live
            .as_ref()
            .unwrap()
            .core
            .store()
            .log_is_full()?
    );
    Ok(())
}

/// The log cannot be emptied while somebody reads for long. A person who saves
/// meanwhile must not wait because somebody else imports.
#[tokio::test]
async fn t_store_36_a_large_event_waits_for_a_long_read_without_the_turn() -> HostResult<()> {
    use commonfabric_core_store::binding::COMMIT_PAGES;

    let host = Host::new(RemoteLookup::Refused).await?;
    let (mut importer, mut other) = (host.connect(), host.connect());
    let mut turn = host.directory.shared.turn(host.home).await?;
    let mut reader = turn.slot.live.as_ref().unwrap().core.store().reader()?;
    reader.let_commits_end(true);
    let (started, ready) = tokio::sync::oneshot::channel();
    let (finish, finished) = std::sync::mpsc::channel::<()>();
    let read = std::thread::spawn(move || {
        reader.read(|snapshot| {
            snapshot.image_positions()?;
            started.send(()).unwrap();
            let _ = finished.recv();
            Ok(())
        })
    });
    ready.await?;
    turn.slot.update(|mut live| {
        let (mut store, resume) = live.core.pause_rows()?;
        store.fill_wal_for_test(COMMIT_PAGES as u32)?;
        live.core = resume(store)?;
        Ok(live)
    })?;
    drop(turn);

    let import = host.send(&importer, host.sign(&"a".repeat(40_000), 1));
    let after = host.send(&importer, host.sign("after", 2));
    let position = committed(host.settle(&mut other, host.sign("small", 3)).await?);
    assert!(!import.is_finished() && !after.is_finished());
    assert!(importer.is_silent());

    // The work in the background leaves the room in the log to such events.
    let mut turn = host.directory.shared.turn(host.home).await?;
    let live = turn.slot.live.as_mut().unwrap();
    assert!(live.application.maintain(&mut live.core).is_err());
    drop(turn);

    drop(finish);
    assert!(read.join().unwrap().is_ok(), "a large event ended the read");
    for id in [1, 2] {
        let (settled, outcome) = importer.outcome().await;
        assert_eq!(settled, [id; 32]);
        assert_eq!(committed(outcome), position + u64::from(id));
    }
    import.await??;
    after.await??;
    Ok(())
}

/// A large event waits outside the queue for a long read. A later event of its
/// session is answered `busy` at admission meanwhile, and the one after that
/// waits for it (SERVER-21). Sent again, they commit behind the large event in
/// the order in which the session first sent them.
#[tokio::test]
async fn an_event_busy_at_admission_keeps_its_place_behind_one_that_waits_for_a_read()
-> HostResult<()> {
    use commonfabric_core_store::binding::COMMIT_PAGES;

    let host = Host::new(RemoteLookup::Refused).await?;
    let (mut importer, mut other) = (host.connect(), host.connect());
    let shared = host.directory.shared.clone();
    let mut turn = shared.turn(host.home).await?;
    let mut reader = turn.slot.live.as_ref().unwrap().core.store().reader()?;
    reader.let_commits_end(true);
    let (started, ready) = tokio::sync::oneshot::channel();
    let (finish, finished) = std::sync::mpsc::channel::<()>();
    let read = std::thread::spawn(move || {
        reader.read(|snapshot| {
            snapshot.image_positions()?;
            started.send(()).unwrap();
            let _ = finished.recv();
            Ok(())
        })
    });
    ready.await?;
    turn.slot.update(|mut live| {
        let (mut store, resume) = live.core.pause_rows()?;
        store.fill_wal_for_test(COMMIT_PAGES as u32)?;
        live.core = resume(store)?;
        Ok(live)
    })?;
    drop(turn);

    let import = host.send(&importer, host.sign(&"a".repeat(40_000), 1));
    // The small event of another session commits, so the import waits outside
    // the queue by now.
    let position = committed(host.settle(&mut other, host.sign("small", 9)).await?);
    assert!(!import.is_finished());

    let second = host.sign("second", 2);
    shared.bound_waiting(host.home, 0);
    let mut request = Request::View(ClientMessage::Event(second.clone()), Default::default());
    let place = Some(crate::directory::next_place());
    assert!(
        shared
            .admit(&importer.peer, &mut request, true, place)
            .is_none()
    );
    shared.bound_waiting(host.home, 100);
    let third = host.sign("third", 3);
    let sent = host.send(&importer, third.clone());
    let sent = tokio::time::timeout(Duration::from_secs(10), sent).await;
    sent.expect("an event waited behind one that its sender repeats")??;
    for id in [2, 3] {
        let (event, outcome) = importer.outcome().await;
        assert_eq!(event, [id; 32]);
        assert!(matches!(outcome, Outcome::Busy { .. }), "{outcome:?}");
    }

    let again = [host.send(&importer, second), host.send(&importer, third)];
    for _ in 0..8 {
        tokio::task::yield_now().await;
    }
    assert!(again.iter().all(|sent| !sent.is_finished()));
    assert!(importer.is_silent());

    drop(finish);
    assert!(read.join().unwrap().is_ok(), "a large event ended the read");
    for id in [1, 2, 3] {
        let (settled, outcome) = importer.outcome().await;
        assert_eq!(settled, [id; 32]);
        assert_eq!(committed(outcome), position + u64::from(id));
    }
    import.await??;
    for sent in again {
        sent.await??;
    }
    Ok(())
}

/// A save waits only until the long read has noticed that it has to end.
#[tokio::test]
async fn t_store_36_a_save_ends_a_long_read_that_keeps_the_log_full() -> HostResult<()> {
    use commonfabric_core_store::binding::{COMMIT_PAGES, Error};

    let host = Host::new(RemoteLookup::Refused).await?;
    let mut writer = host.connect();
    let mut turn = host.directory.shared.turn(host.home).await?;
    turn.slot.update(|mut live| {
        let (mut store, resume) = live.core.pause_rows()?;
        store.fill_wal_for_test(2 * COMMIT_PAGES as u32)?;
        live.core = resume(store)?;
        Ok(live)
    })?;
    let mut reader = turn.slot.live.as_ref().unwrap().core.store().reader()?;
    reader.let_commits_end(true);
    // A regression that lets the save pass without ending the read must
    // fail the assertion below, even if the reader could run forever.
    let (saving, settled) = tokio::sync::oneshot::channel::<()>();
    let (started, ready) = tokio::sync::oneshot::channel();
    let read = std::thread::spawn(move || {
        reader.read(|snapshot| {
            snapshot.image_positions()?;
            started.send(()).unwrap();
            while !saving.is_closed() && snapshot.image_positions().is_ok() {}
            Ok(())
        })
    });
    // Keep the turn until the reader pins the full log.
    ready.await?;
    drop(turn);

    committed(host.settle(&mut writer, host.sign("save", 1)).await?);
    drop(settled);
    let ended = read.join().unwrap();
    assert!(matches!(ended, Err(Error::ReadEnded)), "{ended:?}");
    Ok(())
}

#[tokio::test]
async fn an_arriving_image_commits_the_event_once_and_updates_live_views() -> HostResult<()> {
    let mut host = Host::new(RemoteLookup::Pending).await?;
    let (mut writer, mut viewer) = (host.connect(), host.connect());
    assert!(host.subscribe(&mut viewer, "names").await?.is_empty());
    let waiting = host.send(&writer, host.remote("addProfile", 1));
    host.requests.recv().await.unwrap();
    assert!(viewer.is_silent());

    host.peers.answer(ready(profile("Ada", 1)));
    waiting.await??;
    let (id, outcome) = writer.outcome().await;
    assert_eq!(id, [1; 32]);
    let position = committed(outcome);
    assert_eq!(viewer.texts().await, ["Ada"]);

    // The same event ID returns the first receipt.
    let repeated = host
        .settle(&mut writer, host.remote("addProfile", 1))
        .await?;
    assert_eq!(committed(repeated), position);
    let next = host.settle(&mut writer, host.sign("next", 2)).await?;
    assert_eq!(committed(next), position + 1);

    host.peers.answer(ready(profile("Grace", 2)));
    assert_eq!(viewer.texts().await, ["Grace"]);
    assert!(writer.is_silent());
    Ok(())
}

/// Eight events of a session can wait. Nothing that it sends after the ninth
/// runs before the ninth.
#[tokio::test]
async fn an_event_past_those_that_wait_keeps_its_place() -> HostResult<()> {
    let mut host = Host::new(RemoteLookup::Pending).await?;
    let mut writer = host.connect();
    let mut waiting = vec![host.send(&writer, host.remote("addProfile", 1))];
    host.requests.recv().await.unwrap();
    for id in 2..=8 {
        waiting.push(host.send(&writer, host.sign("early", id)));
    }
    let ninth = host.settle(&mut writer, host.sign("late", 9)).await?;
    assert!(matches!(ninth, Outcome::Busy { .. }), "{ninth:?}");

    host.peers.answer(ready(profile("Ada", 1)));
    let mut last = 0;
    for id in 1..=8 {
        let (settled, outcome) = writer.outcome().await;
        assert_eq!(settled, [id; 32]);
        let position = committed(outcome);
        assert!(position > last);
        last = position;
    }
    for sent in waiting {
        sent.await??;
    }
    let tenth = host.settle(&mut writer, host.sign("late", 10)).await?;
    assert!(matches!(tenth, Outcome::Busy { .. }), "{tenth:?}");
    for id in [9, 10] {
        committed(host.settle(&mut writer, host.sign("late", id)).await?);
    }
    Ok(())
}

/// An event that finds no room keeps the later ones behind it, also those that
/// would have room.
#[tokio::test]
async fn a_smaller_event_does_not_pass_one_that_has_no_room() -> HostResult<()> {
    let mut host = Host::new(RemoteLookup::Pending).await?;
    let mut writer = host.connect();
    let peer = Arc::get_mut(&mut writer.peer).unwrap();
    peer.limits.max_queue_bytes = 20_000;
    let first = host.send(&writer, host.remote("addProfile", 1));
    host.requests.recv().await.unwrap();
    // Each character takes two bytes. The first text fits only an empty queue.
    let texts = [(2, "a".repeat(9_600)), (3, "small".to_owned())];
    for (id, text) in &texts {
        let outcome = host.settle(&mut writer, host.sign(text, *id)).await?;
        assert!(matches!(outcome, Outcome::Busy { .. }), "{outcome:?}");
    }

    host.peers.answer(ready(profile("Ada", 1)));
    let (settled, outcome) = writer.outcome().await;
    assert_eq!(settled, [1; 32]);
    let position = committed(outcome);
    first.await??;
    for (id, text) in &texts {
        // An event is answered in its turn, and counts against the queue until
        // the end of that turn.
        drop(host.directory.shared.turn(host.home).await?);
        let outcome = host.settle(&mut writer, host.sign(text, *id)).await?;
        assert_eq!(committed(outcome), position + u64::from(*id) - 1);
    }
    Ok(())
}

/// An event that depends on one that found no room is answered `busy` and
/// not refused, though it has room itself (SERVER-23). The first runs when
/// the session sends it again.
#[tokio::test]
async fn an_event_that_depends_on_one_that_has_no_room_is_not_refused() -> HostResult<()> {
    let mut host = Host::new(RemoteLookup::Pending).await?;
    let mut writer = host.connect();
    let peer = Arc::get_mut(&mut writer.peer).unwrap();
    peer.limits.max_queue_bytes = 20_000;
    let first = host.send(&writer, host.remote("addProfile", 1));
    host.requests.recv().await.unwrap();
    // Each character takes two bytes. The large text fits only an empty queue.
    let large = host.sign(&"a".repeat(9_600), 2);
    let mut dependent = host.sign("small", 3);
    dependent.dependencies.push(large.client_event_id.clone());
    for event in [&large, &dependent] {
        let outcome = host.settle(&mut writer, event.clone()).await?;
        assert!(matches!(outcome, Outcome::Busy { .. }), "{outcome:?}");
    }

    host.peers.answer(ready(profile("Ada", 1)));
    let (settled, outcome) = writer.outcome().await;
    assert_eq!(settled, [1; 32]);
    let position = committed(outcome);
    first.await??;
    drop(host.directory.shared.turn(host.home).await?);
    let outcome = host.settle(&mut writer, large).await?;
    assert_eq!(committed(outcome), position + 1);
    Ok(())
}

/// Answers a press `busy` at admission, because the event of another session
/// has the one place, and then frees the place. `queued` says whether the
/// press goes through the queue of its space, as the socket tells admission.
async fn busy_at_admission(queued: bool) -> HostResult<(Host, Client, EventMessage)> {
    let place = queued.then(crate::directory::next_place);
    let mut host = Host::new(RemoteLookup::Pending).await?;
    let (mut other, mut browser) = (host.connect(), host.browse());
    let page = crate::http::web_view(host.plan.verified().executable()).unwrap();
    host.show(&mut browser, page).await?;
    host.directory.shared.bound_waiting(host.home, 1);
    let first = host.send(&other, host.remote("addProfile", 1));
    host.requests.recv().await.unwrap();

    let clear = host.action("clear", 2);
    let mut request = Request::View(ClientMessage::Event(clear.clone()), Default::default());
    let shared = &host.directory.shared;
    assert!(
        shared
            .admit(&browser.peer, &mut request, true, place)
            .is_none()
    );
    let (event, outcome) = browser.outcome().await;
    assert_eq!(event, clear.client_event_id);
    assert!(matches!(outcome, Outcome::Busy { .. }), "{outcome:?}");

    host.peers.answer(ready(profile("Ada", 1)));
    committed(other.outcome().await.1);
    first.await??;
    drop(host.directory.shared.turn(host.home).await?);
    Ok((host, browser, clear))
}

/// An event that depends on one that was answered `busy` before it could wait
/// is answered `busy` and not refused, though it can wait itself (SERVER-23).
/// The first runs when the session sends it again.
#[tokio::test]
async fn an_event_that_depends_on_one_that_could_not_wait_is_not_refused() -> HostResult<()> {
    let (host, mut browser, clear) = busy_at_admission(true).await?;
    let mut dependent = host.action("clear", 3);
    dependent.dependencies.push(clear.client_event_id.clone());
    let outcome = host.settle(&mut browser, dependent).await?;
    assert!(matches!(outcome, Outcome::Busy { .. }), "{outcome:?}");

    drop(host.directory.shared.turn(host.home).await?);
    committed(host.settle(&mut browser, clear).await?);
    Ok(())
}

/// Two events of a session wait for a parked space, and the second depends on
/// the first. The first is answered `busy` at its turn, because no event may
/// wait. The second, which has a place in the queue already, is answered
/// `busy` and not refused when room is free again (SERVER-23).
#[tokio::test]
async fn an_event_queued_behind_one_that_is_busy_at_its_turn_is_not_refused() -> HostResult<()> {
    let host = Host::new(RemoteLookup::Pending).await?;
    let (other, mut browser) = (host.connect(), host.connect());
    let shared = host.directory.shared.clone();
    let name = did(&host.home);
    host.gate.seal(&name);
    shared.evict(host.home).await?;
    host.gate.open(&name, 2);
    let mut turn = shared.turn(host.home).await?;
    // All are admitted without a charge while the space is parked.
    let one = host.sign("one", 2);
    let first = host.send(&browser, one.clone());
    tokio::task::yield_now().await;
    let mut fillers = vec![];
    for id in 100..160 {
        fillers.push(host.send(&other, host.sign("filler", id)));
        tokio::task::yield_now().await;
    }
    let mut dependent = host.sign("two", 3);
    dependent.dependencies.push(one.client_event_id.clone());
    let second = host.send(&browser, dependent);
    tokio::task::yield_now().await;
    turn.slot.wake(&shared, host.home)?;
    shared.bound_waiting(host.home, 0);
    drop(turn);
    let (event, outcome) = browser.outcome().await;
    assert_eq!(event, one.client_event_id);
    assert!(matches!(outcome, Outcome::Busy { .. }), "{outcome:?}");
    shared.bound_waiting(host.home, 100);
    first.await??;
    second.await??;
    let (event, outcome) = browser.outcome().await;
    assert_eq!(event, [3; 32]);
    assert!(matches!(outcome, Outcome::Busy { .. }), "{outcome:?}");
    drop(fillers);
    Ok(())
}

/// An event that does not go through the queue of its space, as a merge or an
/// event on a branch, takes no turn in the order of the session's events
/// (SERVER-21). The session's later events do not wait for it.
#[tokio::test]
async fn an_event_outside_the_queue_that_could_not_wait_holds_no_later_one() -> HostResult<()> {
    let (host, mut browser, _) = busy_at_admission(false).await?;
    committed(host.settle(&mut browser, host.action("clear", 3)).await?);
    Ok(())
}

#[tokio::test]
async fn an_event_that_wakes_its_space_waits_for_its_image() -> HostResult<()> {
    let mut host = Host::new(RemoteLookup::Pending).await?;
    let name = did(&host.home);
    host.gate.seal(&name);
    host.directory.shared.evict(host.home).await?;
    host.gate.open(&name, 2);
    let mut client = host.connect();
    let waiting = host.send(&client, host.remote("addProfile", 1));
    host.requests.recv().await.unwrap();
    host.peers.answer(ready(profile("Ada", 1)));
    waiting.await??;
    committed(client.outcome().await.1);
    Ok(())
}

#[tokio::test]
async fn a_view_does_not_mix_two_cuts_of_one_space() -> HostResult<()> {
    let mut host = Host::new(ready(profile("Ada", 1))).await?;
    let mut client = host.connect();
    for (instance, id) in [(INSTANCE, 1), (SECOND, 2)] {
        let event = host.refer("addProfile", instance, id);
        committed(host.settle(&mut client, event).await?);
    }
    // The two images were computed from different cuts of a third space.
    let at = |position| {
        ready(ExportImage {
            sources: vec![RemoteBasisEntry {
                space_id: [0x99; 32],
                generation: 0,
                position,
            }],
            ..profile("Ada", 1)
        })
    };
    let page = crate::http::web_view(host.plan.verified().executable()).unwrap();
    *host.peers.instances.lock().unwrap() = [(INSTANCE, at(1)), (SECOND, at(2))].into();
    for mut viewer in [host.connect(), host.browse()] {
        let shown = if viewer.peer.engine {
            host.show(&mut viewer, page).await?
        } else {
            host.subscribe(&mut viewer, "names").await?
        };
        assert!(shown.contains(&"syncing".to_owned()), "{shown:?}");
        let requested = [host.requests.recv().await, host.requests.recv().await];
        let requested = requested.map(|key| *key.unwrap().instance.as_bytes());
        assert!(requested.contains(&INSTANCE) && requested.contains(&SECOND));
    }
    Ok(())
}

#[tokio::test]
async fn images_from_different_cuts_of_one_space_are_both_requested_again() -> HostResult<()> {
    let mut host = Host::new(RemoteLookup::Pending).await?;
    let home = host.home;
    let image = |space_id, position| {
        Arc::new(ExportImage {
            sources: vec![RemoteBasisEntry {
                space_id,
                generation: 0,
                position,
            }],
            ..profile("Ada", 1)
        })
    };
    let key = |space, instance, viewer| ImageKey {
        space,
        instance: Id::from_bytes(instance),
        viewer: PrincipalId([viewer; 32]),
        authority: [2; 32],
        exports: Arc::new(["name".to_owned()].into()),
        path: [home].into(),
        open_levels: 1,
    };
    let first = image([0x99; 32], 1);
    for (second, viewer, mixed) in [
        (image([0x99; 32], 1), 1, false),
        (image([0x99; 32], 2), 1, true),
        // The first image is itself at position 1 of its space.
        (image(ELSEWHERE, 2), 1, true),
        // The same turn evaluated a view of someone else.
        (image([0x99; 32], 2), 3, false),
    ] {
        let keys = [key(ELSEWHERE, INSTANCE, 1), key([0x78; 32], SECOND, viewer)];
        let mut pass = Pass {
            display: true,
            viewer: Some(keys[1].read_by()),
            ..Default::default()
        };
        pass.reads.extend([
            (keys[0].clone(), RemoteLookup::Ready(first.clone())),
            (keys[1].clone(), RemoteLookup::Ready(second.clone())),
        ]);
        let view = host.peers.as_ref();
        assert_eq!(pass.mixes(view, keys[1].space, &second), mixed);
        let mut requested = Vec::new();
        while let Ok(key) = host.requests.try_recv() {
            requested.push(key);
        }
        requested.sort();
        assert_eq!(requested, if mixed { keys.to_vec() } else { vec![] });
    }
    Ok(())
}

#[tokio::test]
async fn one_viewers_loading_image_does_not_change_what_another_is_told() -> HostResult<()> {
    let host = Host::new(RemoteLookup::Refused).await?;
    let directory = &host.directory.shared;
    let target = ExternalInstance {
        space: ELSEWHERE,
        instance: Id::from_bytes(INSTANCE),
    };
    let key = |viewer| ImageKey {
        space: target.space,
        instance: target.instance,
        viewer: PrincipalId([viewer; 32]),
        authority: [2; 32],
        exports: Arc::new(["name".to_owned()].into()),
        path: [host.home].into(),
        open_levels: 1,
    };
    let mut pass = Pass {
        display: true,
        ..Default::default()
    };
    host.peers
        .script
        .lock()
        .unwrap()
        .push_back(RemoteLookup::Unavailable);
    for (viewer, reason) in [
        (1, UnavailableReason::Syncing),
        (3, UnavailableReason::Refused),
    ] {
        pass.viewer = Some(key(viewer).read_by());
        pass.read(host.peers.as_ref(), &key(viewer));
        let told = pass.absence(directory, &target, &Default::default());
        assert_eq!(told, reason, "{viewer}");
    }
    Ok(())
}

#[tokio::test]
async fn events_of_one_session_keep_their_order_behind_a_waiting_event() -> HostResult<()> {
    let mut host = Host::new(RemoteLookup::Pending).await?;
    let (mut first, mut second) = (host.connect(), host.connect());
    let remote = host.send(&first, host.remote("addProfile", 1));
    host.requests.recv().await.unwrap();
    let local = host.send(&first, host.sign("second", 2));

    let other = committed(host.settle(&mut second, host.sign("third", 3)).await?);
    assert!(!local.is_finished());
    assert!(first.is_silent());

    host.peers.answer(ready(profile("Ada", 1)));
    remote.await??;
    local.await??;
    let (id, outcome) = first.outcome().await;
    assert_eq!((id, committed(outcome)), (vec![1; 32], other + 1));
    let (id, outcome) = first.outcome().await;
    assert_eq!((id, committed(outcome)), (vec![2; 32], other + 2));
    Ok(())
}

#[tokio::test]
async fn an_event_past_its_deadline_is_unavailable_and_can_be_sent_again() -> HostResult<()> {
    let mut host = Host::new(RemoteLookup::Pending).await?;
    let mut client = host.connect();
    let waiting = host.send(&client, host.remote("addProfile", 1));
    host.requests.recv().await.unwrap();
    let behind = host.send(&client, host.sign("behind", 2));
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(5)).await;
    tokio::time::resume();
    waiting.await??;
    let (id, outcome) = client.outcome().await;
    assert_eq!(
        (id, rejected(outcome)),
        (vec![1; 32], ReasonClass::Unavailable)
    );
    behind.await??;
    committed(client.outcome().await.1);

    host.peers.answer(ready(profile("Ada", 1)));
    committed(
        host.settle(&mut client, host.remote("addProfile", 1))
            .await?,
    );
    Ok(())
}

#[tokio::test]
async fn an_event_requests_its_images_three_times_at_most() -> HostResult<()> {
    let mut host = Host::new(RemoteLookup::Pending).await?;
    let mut client = host.connect();
    // Each image is gone again by the time the event runs.
    let gone = || [RemoteLookup::Pending, ready(profile("Ada", 1))];
    *host.peers.script.lock().unwrap() = [gone(), gone(), gone()].into_iter().flatten().collect();
    let outcome = host
        .settle(&mut client, host.remote("addProfile", 1))
        .await?;
    assert_eq!(rejected(outcome), ReasonClass::Unavailable);
    for _ in 0..3 {
        host.requests.try_recv()?;
    }
    assert!(host.requests.try_recv().is_err());
    Ok(())
}

#[tokio::test]
async fn a_session_has_a_bounded_number_of_waiting_events() -> HostResult<()> {
    let mut host = Host::new(RemoteLookup::Pending).await?;
    let mut client = host.connect();
    let mut waiting = vec![host.send(&client, host.remote("addProfile", 1))];
    host.requests.recv().await.unwrap();
    waiting.extend((2..=8).map(|id| host.send(&client, host.sign("held", id))));
    let refused = host.settle(&mut client, host.sign("refused", 9)).await?;
    assert!(matches!(refused, Outcome::Busy { .. }), "{refused:?}");

    host.peers.answer(ready(profile("Ada", 1)));
    for (task, id) in waiting.into_iter().zip(1..) {
        task.await??;
        let (settled, outcome) = client.outcome().await;
        assert_eq!(settled, [id; 32]);
        committed(outcome);
    }
    Ok(())
}

#[tokio::test]
async fn an_instance_the_viewer_cannot_read_looks_absent() -> HostResult<()> {
    let secret = Label {
        confidentiality: vec![vec![Atom::User("did:key:other".into())]],
        ..Default::default()
    };
    let answers = [
        RemoteLookup::Refused,
        ready(ExportImage {
            role: Role::Sender,
            ..profile("Ada", 1)
        }),
        ready(ExportImage {
            existence: secret,
            ..profile("Ada", 1)
        }),
    ];
    let host = Host::new(RemoteLookup::Refused).await?;
    let mut client = host.connect();
    for (answer, id) in answers.into_iter().zip(1..) {
        host.peers.answer(answer);
        let outcome = host
            .settle(&mut client, host.remote("addProfile", id))
            .await?;
        assert_eq!(rejected(outcome), ReasonClass::NotFound);
    }

    // A refusal can also end a wait.
    let mut host = host;
    host.peers.answer(RemoteLookup::Pending);
    let waiting = host.send(&client, host.remote("addProfile", 9));
    host.requests.recv().await.unwrap();
    host.peers.answer(RemoteLookup::Refused);
    waiting.await??;
    assert_eq!(rejected(client.outcome().await.1), ReasonClass::NotFound);
    Ok(())
}

#[tokio::test]
async fn an_unreachable_host_makes_an_event_unavailable_at_once() -> HostResult<()> {
    let mut host = Host::new(RemoteLookup::Unavailable).await?;
    let mut client = host.connect();
    let outcome = host
        .settle(&mut client, host.remote("addProfile", 1))
        .await?;
    assert_eq!(rejected(outcome), ReasonClass::Unavailable);
    assert!(host.requests.try_recv().is_err());
    Ok(())
}

#[tokio::test]
async fn a_handler_that_reads_a_remote_value_commits_nothing() -> HostResult<()> {
    let host = Host::new(ready(profile("Ada", 1))).await?;
    let (mut client, mut viewer) = (host.connect(), host.connect());
    let before = committed(host.settle(&mut client, host.sign("before", 1)).await?);
    for _ in 0..2 {
        // The second attempt shows that the first left the event ID unspent.
        let outcome = host.settle(&mut client, host.remote("greet", 2)).await?;
        assert_eq!(rejected(outcome), ReasonClass::Unavailable);
    }
    let greeting = host.subscribe(&mut viewer, "greeting").await?;
    assert!(greeting.contains(&"before".to_owned()), "{greeting:?}");

    // The same reference can be stored.
    let stored = host
        .settle(&mut client, host.remote("addProfile", 3))
        .await?;
    assert_eq!(committed(stored), before + 1);
    Ok(())
}

#[tokio::test]
async fn a_forwarded_call_that_reads_a_remote_value_can_be_sent_again() -> HostResult<()> {
    let host = Host::with(RELAY, ready(profile("Ada", 1))).await?;
    let mut client = host.connect();
    committed(
        host.settle(&mut client, host.remote("addProfile", 1))
            .await?,
    );
    let sender = host.instance(&client).await?;
    let relay = || {
        let mut event = host.event("relay", Argument::Handle(host.people), 2);
        event.instance = sender.to_vec();
        event
    };
    let outcome = host.settle(&mut client, relay()).await?;
    assert_eq!(rejected(outcome), ReasonClass::Unavailable);
    // Without the row, the called handler reads no remote value. The same event
    // now runs and commits, so its refusal was not recorded.
    let removal = host.remote("removeProfile", 3);
    let before = committed(host.settle(&mut client, removal).await?);
    let outcome = host.settle(&mut client, relay()).await?;
    assert_eq!(committed(outcome), before + 1);
    Ok(())
}

#[tokio::test]
async fn a_view_reads_one_element_of_a_remote_list_and_a_handler_reads_none() -> HostResult<()> {
    let list = |public: TimedLabel| {
        let tag = |tag: &str| Datum::new(Value::Text(tag.into()), public.clone());
        Value::Array(vec![tag("red"), tag("blue")])
    };
    let tags = image(TAGS, "tags", list, 1);
    let host = Host::with(TAGGED, ready(tags)).await?;
    let (mut client, mut viewer) = (host.connect(), host.connect());
    committed(host.settle(&mut client, host.remote("addCard", 1)).await?);
    assert_eq!(host.subscribe(&mut viewer, "firsts").await?, ["red"]);
    for _ in 0..2 {
        // The second attempt shows that the first left the event ID unspent.
        let outcome = host.settle(&mut client, host.remote("greet", 2)).await?;
        assert_eq!(rejected(outcome), ReasonClass::Unavailable);
    }
    Ok(())
}

// DATA-34, XSPACE-38. The other server sends the whole record.
#[tokio::test]
async fn a_view_reads_the_fields_of_a_remote_record_by_name() -> HostResult<()> {
    let room = |public: TimedLabel| {
        let text = |text: &str| Datum::new(Value::Text(text.into()), public.clone());
        let fields = [text("tiles"), text("Laundry"), text("Cellar")];
        Value::Record((0..).zip(fields).collect())
    };
    let host = Host::with(ROOMS, ready(image(ROOM, "room", room, 1))).await?;
    let (mut client, mut viewer) = (host.connect(), host.connect());
    committed(host.settle(&mut client, host.remote("addCard", 1)).await?);
    assert_eq!(
        host.subscribe(&mut viewer, "rooms").await?,
        ["Laundry, Cellar"]
    );
    Ok(())
}

#[tokio::test]
async fn a_browser_action_that_reads_a_remote_value_commits_nothing() -> HostResult<()> {
    let host = Host::new(ready(profile("Ada", 1))).await?;
    let (mut client, mut browser) = (host.connect(), host.browse());
    committed(
        host.settle(&mut client, host.remote("addProfile", 1))
            .await?,
    );
    let page = crate::http::web_view(host.plan.verified().executable()).unwrap();
    let shown = host.show(&mut browser, page).await?;
    assert!(shown.contains(&"Ada".to_owned()), "{shown:?}");
    for _ in 0..2 {
        let outcome = host
            .settle(&mut browser, host.action("greetLast", 2))
            .await?;
        assert_eq!(rejected(outcome), ReasonClass::Unavailable);
    }
    committed(host.settle(&mut browser, host.action("clear", 3)).await?);
    Ok(())
}

#[tokio::test]
async fn a_view_renders_before_its_image_arrives() -> HostResult<()> {
    let mut host = Host::new(ready(profile("Ada", 1))).await?;
    let (mut client, mut viewer) = (host.connect(), host.connect());
    committed(
        host.settle(&mut client, host.remote("addProfile", 1))
            .await?,
    );
    host.peers.answer(RemoteLookup::Pending);
    assert_eq!(host.subscribe(&mut viewer, "names").await?, ["syncing"]);
    host.requests.recv().await.unwrap();

    host.peers.answer(ready(profile("Ada", 2)));
    assert_eq!(viewer.texts().await, ["Ada"]);
    host.peers.answer(RemoteLookup::Unavailable);
    assert_eq!(viewer.texts().await, ["syncing"]);
    Ok(())
}

#[tokio::test]
async fn a_view_guards_a_value_that_failed_on_the_other_server() -> HostResult<()> {
    let mut failed = profile("Ada", 1);
    let fields = Arc::get_mut(&mut failed.fields).unwrap();
    let name = fields.get_mut("name").unwrap();
    name.value = None;
    name.reason = Some(commonfabric_core_ir::plan::UnavailableReason::Error);
    let host = Host::new(ready(failed)).await?;
    let (mut client, mut viewer) = (host.connect(), host.connect());
    committed(
        host.settle(&mut client, host.remote("addProfile", 1))
            .await?,
    );
    assert_eq!(host.subscribe(&mut viewer, "names").await?, ["unavailable"]);
    host.peers.answer(ready(profile("Grace", 2)));
    assert_eq!(viewer.texts().await, ["Grace"]);
    Ok(())
}

#[tokio::test]
async fn a_view_tells_a_value_that_can_still_arrive_from_a_refused_one() -> HostResult<()> {
    let host = Host::new(ready(profile("Ada", 1))).await?;
    let mut client = host.connect();
    committed(
        host.settle(&mut client, host.remote("addProfile", 1))
            .await?,
    );
    let waiting = ExportImage {
        fields: Default::default(),
        pending: ["name".to_owned()].into(),
        ..profile("Ada", 1)
    };
    let page = crate::http::web_view(host.plan.verified().executable()).unwrap();
    // The page may not show what only the readers of this space may read.
    let others = Label {
        confidentiality: vec![vec![Atom::User(did(&[9; 32]))]],
        ..Default::default()
    };
    let withheld = ExportImage {
        audience: others,
        ..profile("Ada", 1)
    };
    // An input that leads to the instance can end.
    let now = crate::lifecycle::now() / 1000;
    let until = |time| ExportImage {
        audience: Label {
            confidentiality: vec![vec![Atom::Expires(time)]],
            ..Default::default()
        },
        ..profile("Ada", 1)
    };
    for (answer, expected) in [
        (ready(withheld), "unavailable"),
        (ready(until(now + 3600)), "Ada"),
        (ready(until(now - 3600)), "unavailable"),
        (RemoteLookup::Pending, "syncing"),
        (RemoteLookup::Unavailable, "syncing"),
        (ready(waiting), "syncing"),
        (RemoteLookup::Refused, "unavailable"),
        (ready(profile("Ada", 1)), "Ada"),
    ] {
        host.peers.answer(answer);
        let mut viewer = host.connect();
        assert_eq!(host.subscribe(&mut viewer, "names").await?, [expected]);
        let mut browser = host.browse();
        let shown = host.show(&mut browser, page).await?;
        assert!(shown.contains(&expected.to_owned()), "{shown:?}");
    }
    Ok(())
}

/// A grant takes nothing from the access that the session has by itself.
#[tokio::test]
async fn a_session_with_a_limited_grant_reads_another_server_as_itself() -> HostResult<()> {
    let host = Host::new(ready(profile("Ada", 1))).await?;
    let mut client = host.connect();
    let add = host.remote("addProfile", 1);
    committed(host.settle(&mut client, add).await?);
    let user = |principal| Atom::User(did(principal));
    let own = user(&client.peer.session.principal.0);
    let ends = vec![Atom::Expires(crate::lifecycle::now() / 1000 + 3600)];
    for (readers, expected) in [
        (vec![own, user(&[9; 32])], "Ada"),
        (vec![user(&[9; 32])], "unavailable"),
    ] {
        host.peers.answer(ready(ExportImage {
            audience: Label {
                confidentiality: vec![readers, ends.clone()],
                ..Default::default()
            },
            ..profile("Ada", 1)
        }));
        let mut viewer = host.open_session(AuthorityCase::ReadsPublicFor(9, ELSEWHERE));
        assert_eq!(host.subscribe(&mut viewer, "names").await?, [expected]);
    }
    Ok(())
}

#[tokio::test]
async fn a_view_tells_a_closed_space_from_one_that_nothing_shows_to_exist() -> HostResult<()> {
    let host = Host::new(ready(profile("Ada", 1))).await?;
    let mut client = host.connect();
    let add = host.remote("addProfile", 1);
    committed(host.settle(&mut client, add).await?);
    host.peers.alone.store(true, Ordering::Relaxed);
    let mut viewer = host.connect();
    assert_eq!(host.subscribe(&mut viewer, "names").await?, ["unavailable"]);

    let space = did(&ELSEWHERE);
    host.gate.open(&space, 1);
    host.gate.seal(&space);
    let mut viewer = host.connect();
    assert_eq!(host.subscribe(&mut viewer, "names").await?, ["syncing"]);

    // The gate takes a turn to refresh the open page. A new reader during
    // that turn can still see "syncing". Wait for the page to learn that
    // this server has never had the space before opening another page.
    host.gate.open(&space, 2);
    let updated = tokio::time::timeout(Duration::from_secs(10), viewer.texts()).await?;
    assert_eq!(updated, ["unavailable"]);
    let mut viewer = host.connect();
    assert_eq!(host.subscribe(&mut viewer, "names").await?, ["unavailable"]);
    let mut turn = host.directory.shared.turn(ELSEWHERE).await?;
    turn.slot.fence(&crate::directory::fence::damage());
    drop(turn);
    let mut viewer = host.connect();
    assert_eq!(host.subscribe(&mut viewer, "names").await?, ["syncing"]);
    Ok(())
}

/// Returns the image of an instance of the shipped Profile pattern. `name` is
/// absent until its owner enters one.
fn named_profile(name: Option<&str>, position: u64) -> RemoteLookup {
    use crate::directory::system::PROFILE_SOURCE;
    let record = |public: TimedLabel| {
        let field = |value| Datum::new(value, public.clone());
        name.map_or(Value::Undefined, |name| {
            // `displayName` and `principal`, in the order of the field names.
            let fields = [
                (0, field(Value::Text(name.into()))),
                (2, field(Value::Principal(did(&ELSEWHERE).as_str().into()))),
            ];
            Value::Some(field(Value::Record(fields.into_iter().collect())))
        })
    };
    ready(image(PROFILE_SOURCE, "profile", record, position))
}

#[tokio::test]
async fn home_adds_a_profile_on_another_server_when_the_event_is_sent_again() -> HostResult<()> {
    use crate::directory::system::HOME_ROOT;
    // The shipped plan links to others, unlike the patterns above.
    assert!(!HOME_ROOT.compiled.links.is_empty());
    let home = (HOME_ROOT.request.clone(), HOME_ROOT.compiled.clone().into());
    let host = Host::install(home, RemoteLookup::Unavailable).await?;
    let mut owner = host.connect();
    let add = host.event_with(
        "addProfile",
        |fields| {
            let target = Argument::ExternalInstance {
                space: ELSEWHERE,
                instance: INSTANCE,
            };
            let [root, _subjects, field] = fields else {
                panic!("addProfile takes {fields:?}")
            };
            [
                (*root, Argument::Text("cf://server.invalid/profile".into())),
                (*field, target),
            ]
            .into()
        },
        1,
    );
    let outcome = host.settle(&mut owner, add.clone()).await?;
    assert_eq!(rejected(outcome), ReasonClass::Unavailable);

    host.peers.answer(named_profile(None, 1));
    let position = committed(host.settle(&mut owner, add.clone()).await?);
    assert_eq!(committed(host.settle(&mut owner, add).await?), position);
    Ok(())
}

#[tokio::test]
async fn a_profile_on_another_server_shows_as_loading_until_its_name_arrives() -> HostResult<()> {
    const PAGE: &str = r#"
import {pattern, handler, UI, type PatternState, type Default} from "@commonfabric/pattern-language";
import {profileLabel, type ProfileEntry} from "./model.ts";
type State = {profiles:Default<ProfileEntry[],[]>};
const addProfile = handler<{target:ProfileEntry["target"]},State>(({target},s)=>{
    s.profiles.push({target,address:"",retired:false,lastUsed:0});
});
export default pattern((s:PatternState<State>)=>({
    addProfile:addProfile(s),
    [UI]:<div>{s.profiles.map(row=><p>{profileLabel(row)}</p>)}</div>
}));
"#;
    let mut modules = crate::directory::system::HOME_ROOT.request.modules.clone();
    modules.remove("asks.tsx");
    modules.remove("saved-pieces.ts");
    let compiled = compile_with(PAGE, modules);
    let mut host = Host::install(compiled, named_profile(None, 1)).await?;
    let mut client = host.connect();
    let add = host.remote("addProfile", 1);
    committed(host.settle(&mut client, add).await?);

    let page = crate::http::web_view(host.plan.verified().executable()).unwrap();
    host.peers.answer(RemoteLookup::Pending);
    let mut viewer = host.browse();
    assert_eq!(host.show(&mut viewer, page).await?, ["Loading…"]);
    host.requests.recv().await.unwrap();
    for (answer, expected) in [
        (named_profile(Some("Ada"), 2), "Ada"),
        (named_profile(Some(" "), 3), "Unnamed profile"),
        (RemoteLookup::Unavailable, "Loading…"),
        (named_profile(None, 4), "Unnamed profile"),
        (RemoteLookup::Refused, "Profile unavailable"),
    ] {
        host.peers.answer(answer);
        assert_eq!(viewer.texts().await, [expected]);
    }
    Ok(())
}

#[tokio::test]
async fn an_export_that_needs_a_third_server_is_waited_for() -> HostResult<()> {
    use crate::directory::application::exports::Missing;
    let host = Host::new(ready(profile("Ada", 1))).await?;
    let mut client = host.connect();
    committed(
        host.settle(&mut client, host.remote("addProfile", 1))
            .await?,
    );
    let shared = &host.directory.shared;
    let mut turn = shared.source_turn(host.home).await.unwrap();
    let mut read = |name: &str| {
        shared.read_source(&mut turn, &client.peer, &[], |source| {
            source.exports(host.people, &[name.to_owned()].into(), 0)
        })
    };
    let names = read("names")?.flatten().unwrap();
    assert!(names.fields.is_empty() && names.sources.is_empty());
    assert_eq!(names.missing, [("names".into(), Missing::Waiting)].into());
    // The reader tries again once the gate opens the space here.
    assert_eq!(names.basis.busy, [ELSEWHERE].into());
    assert!(!names.basis.current(shared));
    let mut arrival = std::pin::pin!(shared.source_ready(ELSEWHERE));
    assert!(arrival.as_mut().now_or_never().is_none());
    host.gate.open(&did(&ELSEWHERE), 1);
    tokio::time::timeout(Duration::from_secs(10), arrival).await?;

    // The first read leaves nothing behind that a later one would report.
    let greeting = read("greeting")?.flatten().unwrap();
    assert!(greeting.fields.contains_key("greeting"));
    assert!(greeting.basis.busy.is_empty() && greeting.basis.current(shared));
    let live = turn.slot.live.as_ref().unwrap();
    assert!(live.notes.remote.borrow().touched.is_empty());
    Ok(())
}

/// VIEW-80, VIEW-83. A server that has closed a space after a failure tells the
/// others that a value from there can still arrive, but not if the reason has
/// readers of its own. The other exports arrive.
#[tokio::test]
async fn an_export_from_a_space_that_does_not_open_can_still_arrive() -> HostResult<()> {
    use crate::directory::application::exports::Missing;
    use commonfabric_core_store::members::Subject;
    let mut host = Host::with(SHELF, RemoteLookup::Refused).await?;
    let mut client = host.connect();
    let shelf = host.open(&client, 4, PROFILE).await?;
    let profile = std::mem::replace(&mut host.place, shelf);
    for (id, verb) in [(1, "add"), (2, "keep")] {
        let link = host.link(verb, profile.home, profile.people, id);
        committed(host.settle(&mut client, link).await?);
    }
    let shared = &host.directory.shared;
    let mut turn = shared.source_turn(host.home).await.unwrap();
    // Somebody else can read the shelf, but not what its owner keeps there.
    turn.slot.wake(shared, host.home)?;
    tests::edit_space(shared, &mut turn, |store| {
        store.set_member(Subject::Principal(PrincipalId([9; 32])), Some(Role::Reader))?;
        Ok(())
    })?;
    let names = ["kind", "name", "mine"].map(str::to_owned).into();
    let mut read = || -> HostResult<_> {
        forget(&turn);
        let exports = shared.read_source(&mut turn, &client.peer, &[], |source| {
            source.exports(host.people, &names, 0)
        })?;
        Ok(exports.flatten().unwrap())
    };
    let open = read()?;
    assert!(open.missing.is_empty(), "{:?}", open.missing);

    // It would open again on its own after a moment.
    shared.hold_fences.store(true, Ordering::Relaxed);
    let mut source = shared.turn(profile.home).await?;
    source.slot.fence(&std::fmt::Error);
    drop(source);
    let closed = read()?;
    let expected = [("mine", Missing::Unavailable), ("name", Missing::Waiting)];
    let expected = expected.map(|(name, missing)| (name.to_owned(), missing));
    assert_eq!(closed.missing, expected.into());
    assert!(closed.fields.contains_key("kind"));
    // The space tells its readers when it is open. A peer that waited for a turn
    // of it would ask again at once.
    assert!(closed.basis.spaces().any(|space| space == profile.home));
    assert!(closed.basis.busy.is_empty());
    shared.reopen_fenced(shared.turn(profile.home).await?);
    assert!(read()?.missing.is_empty());
    Ok(())
}

#[tokio::test]
async fn a_view_does_not_follow_a_path_back_to_its_own_space() -> HostResult<()> {
    let host = Host::new(ready(profile("Ada", 1))).await?;
    let mut client = host.connect();
    committed(
        host.settle(&mut client, host.remote("addProfile", 1))
            .await?,
    );
    // Every edge that closes the cycle is refused, not only the first.
    let second = host.refer("addProfile", SECOND, 2);
    committed(host.settle(&mut client, second).await?);
    let home = RemoteBasisEntry {
        space_id: host.home,
        generation: 0,
        position: 1,
    };
    // The other server counts the levels, and its image takes no stack here.
    let most = crate::directory::wave::MAX_DERIVATION_HOPS;
    for (sources, levels, expected) in [(vec![home], 1, "unavailable"), (vec![], most, "Ada")] {
        host.peers.answer(ready(ExportImage {
            sources,
            levels,
            ..profile("Ada", 1)
        }));
        let mut viewer = host.connect();
        assert_eq!(host.subscribe(&mut viewer, "names").await?, [expected; 2]);
    }
    Ok(())
}

#[test]
fn a_directory_that_has_closed_watches_nothing() {
    let arrivals = Arrivals(Weak::new());
    assert!(!arrivals.watched(ELSEWHERE, PrincipalId([1; 32]), [2; 32]));
}

#[test]
fn a_peer_request_inside_a_turn_panics() {
    assert_not_in_turn();
    let turn = Active::enter();
    assert!(std::panic::catch_unwind(assert_not_in_turn).is_err());
    drop(turn);
    assert_not_in_turn();
}

#[tokio::test]
async fn a_view_reads_an_optional_field_that_another_space_exports() -> HostResult<()> {
    let mut host = Host::with(NOTES, RemoteLookup::Refused).await?;
    let mut client = host.connect();
    let notes = host.open(&client, 4, NOTE).await?;
    let note = std::mem::replace(&mut host.place, notes);
    let link = host.link("add", note.home, note.people, 1);
    committed(host.settle(&mut client, link).await?);
    let titles = host.subscribe(&mut host.connect(), "shown").await?;
    assert_eq!(titles, ["untitled"]);

    let notes = std::mem::replace(&mut host.place, note);
    let write = host.event("write", Argument::Text("Ada".into()), 2);
    committed(host.settle(&mut client, write).await?);
    let note = std::mem::replace(&mut host.place, notes);
    let titles = host.subscribe(&mut host.connect(), "shown").await?;
    assert_eq!(titles, ["Ada"]);
    let link = host.link("add", note.home, note.people, 3);
    committed(host.settle(&mut client, link).await?);
    Ok(())
}

/// Offers one export to the wishes of other patterns.
const ALIAS: &str = r#"
import {pattern, handler, type PatternState, type Default}
    from "@commonfabric/pattern-language";
type State = {alias?:string; friends:Default<{name:string}[],[]>};
const name = handler<{text:string},State>(({text},s)=>{s.alias=text;});
export default pattern((s:PatternState<State>)=>({
    name:name(s), alias:s.alias, friends:s.friends.map(f=>({name:f.name}))
}));
"#;

/// Shows only the rows that have the name from the Home.
const OWN: &str = r#"
import {pattern, handler, UI, type PatternState, type Default, type Wish}
    from "@commonfabric/pattern-language";
type State = {alias?:Wish<string,"home","alias">; notes:Default<{text:string}[],[]>};
const write = handler<{text:string},State>(({text},s)=>{s.notes.push({text});});
export default pattern((s:PatternState<State>)=>({
    write:write(s),
    [UI]:<ul>{s.notes.filter(n=>n.text===s.alias).map(n=><li>{n.text}</li>)}</ul>
}));
"#;

/// Makes something for a person whose Home offers nothing.
const GUEST: &str = r#"
import {pattern, handler, isSyncing, UI, type PatternState, type Default,
    type Wish} from "@commonfabric/pattern-language";
type State = {alias?:Wish<string,"home","alias">; made:Default<string,"nothing">;
    note:Default<string,"empty">; notes:Default<{text:string}[],[]>};
const make = handler<void,State>((_,s)=>{if (s.alias===undefined) s.made="an alias";});
const write = handler<{text:string},State>(({text},s)=>{s.note=text; s.notes.push({text});});
export default pattern((s:PatternState<State>)=>({
    make:make(s), write:write(s), made:s.made,
    signed:s.notes.filter(n=>n.text===s.alias).map(n=>n.text),
    shown:isSyncing(s.alias) ? "syncing" : s.alias===undefined ? "none" : s.alias,
    [UI]:<div><p>{s.note}</p>{s.alias===undefined
        ? <button onClick={make(s)}>Make an alias</button> : <p>{s.alias}</p>}</div>
}));
"#;

/// Keeps each topic with the alias of a person, in one call whose handler
/// reads the Home, and in one whose event does.
const RECORD: &str = r#"
import {pattern, handler, once, type PatternState, type Default, type PerUser,
    type Wish} from "@commonfabric/pattern-language";
type State = {alias?:Wish<string,"home","alias">; topic:Default<string,"">;
    kept:Default<{text:string}[],[]>};
const write = handler<{text:string},State>(({text},s)=>{s.topic=text;});
const sign = handler<{text:string},State>(({text},s)=>{
    s.kept.push({text:`${text} by ${s.alias ?? "nobody"}`});
});
const keep = handler<{text:string},State>(({text},s)=>{s.kept.push({text});});
export default pattern((s:PatternState<State>)=>({
    write:write(s), sign:sign(s), keep:keep(s), kept:s.kept.map(k=>k.text),
    signed:once<boolean>(sign(s), s.topic ? {text:s.topic} : undefined, s.topic).pending,
    marked:once<PerUser<boolean>>(keep(s), s.topic
        ? {text:`${s.topic} for ${s.alias ?? "nobody"}`} : undefined, s.topic).pending
}));
"#;

/// Signs once when a friend in another space has a name. What is signed follows
/// from the name, which only the readers of the friend's space may read. So the
/// list declares its reader. A list without readers would refuse the event with
/// `policy`, also while the Home is open.
const FOLLOW: &str = r#"
import {pattern, handler, once, type PatternState, type Default, type InstanceRef,
    type Wish, type PerUser, type MaxConfidentiality, type CurrentPrincipal}
    from "@commonfabric/pattern-language";
type Private = readonly [{type:"https://commonfabric.org/cfc/atom/User";
    subject:CurrentPrincipal}];
type Friend = {friend:InstanceRef<{name:string}>};
type State = {alias?:Wish<string,"home","alias">; friend?:InstanceRef<{name:string}>;
    kept:PerUser<MaxConfidentiality<Default<{text:string}[],[]>,Private>>};
const follow = handler<Friend,State>(({friend},s)=>{s.friend=friend;});
const sign = handler<{text:string},State>(({text},s)=>{
    s.kept.push({text:`${text} by ${s.alias ?? "nobody"}`});
});
export default pattern((s:PatternState<State>)=>({
    follow:follow(s), sign:sign(s), kept:s.kept.map(k=>k.text),
    signed:once<boolean>(sign(s), s.friend?.name ? {text:"seen"} : undefined, "seen").pending
}));
"#;

impl Client {
    /// Waits for a delivery that sets a field to `text`.
    async fn shows(&mut self, text: &str) -> HostResult<()> {
        let shown = async { while !self.texts().await.iter().any(|shown| shown == text) {} };
        Ok(tokio::time::timeout(Duration::from_secs(60), shown).await?)
    }
}

impl Host {
    /// Sends an event as a client does, again for as long as it is `busy`.
    async fn commit(&self, client: &mut Client, event: EventMessage) -> HostResult<()> {
        let settled = async {
            loop {
                match self.settle(client, event.clone()).await? {
                    Outcome::Busy { retry_after_ms } => {
                        tokio::time::sleep(Duration::from_millis(retry_after_ms.into())).await;
                    }
                    outcome => return HostResult::Ok(outcome),
                }
            }
        };
        committed(tokio::time::timeout(Duration::from_secs(60), settled).await??);
        Ok(())
    }

    async fn write(&self, client: &mut Client, text: &str, id: u8) -> HostResult<()> {
        let write = self.event("write", Argument::Text(text.into()), id);
        self.commit(client, write).await
    }

    /// Waits until the output `kept` has the entries `all`.
    async fn keeps(&self, all: &[&str]) -> HostResult<()> {
        let kept = async {
            loop {
                let mut client = self.connect();
                let mut kept = self.subscribe(&mut client, "kept").await?;
                kept.sort();
                if kept == all {
                    return HostResult::Ok(());
                }
                assert!(kept.len() <= all.len(), "{kept:?}");
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(60), kept).await?
    }

    /// The commits whose rules wait, each with the deadline that is stored.
    async fn waiting(&self) -> HostResult<std::collections::BTreeMap<u64, u64>> {
        let shared = &self.directory.shared;
        let mut turn = shared.turn(self.home).await?;
        turn.slot.wake(shared, self.home)?;
        let live = turn.slot.live.as_ref().ok_or("No space")?;
        Ok(live.application.issue_deadlines.clone())
    }

    async fn waits_for_nothing(&self) -> HostResult<()> {
        let done = async {
            while !self.waiting().await?.is_empty() {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            Ok(())
        };
        tokio::time::timeout(Duration::from_secs(60), done).await?
    }

    /// Parks every space, until `space` is parked.
    async fn park(&self, space: SpaceId) -> HostResult<()> {
        let parked = async {
            while self.directory.shared.heads.get(space).is_some() {
                self.directory.park_idle(Duration::ZERO)?;
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            Ok(())
        };
        tokio::time::timeout(Duration::from_secs(20), parked).await?
    }

    /// Parks every space, and puts a directory where the database of `space`
    /// was. The space cannot open until [`Self::repair`].
    async fn obstruct(&self, space: SpaceId) -> HostResult<()> {
        self.park(space).await?;
        let file = self.database(space)?;
        std::fs::rename(&file, file.with_extension("aside"))?;
        Ok(std::fs::create_dir(file)?)
    }

    /// Waits until the server has tried `times` more times to open `space`.
    async fn retries(&self, space: SpaceId, times: usize) -> HostResult<()> {
        let tried = async {
            let mut seen = std::collections::BTreeSet::new();
            while seen.len() <= times {
                // Each attempt that fails sets the time of the next one.
                seen.extend(self.directory.shared.reopens_at(space));
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        Ok(tokio::time::timeout(Duration::from_secs(60), tried).await?)
    }

    fn repair(&self, space: SpaceId) -> HostResult<()> {
        let file = self.database(space)?;
        std::fs::remove_dir(&file)?;
        Ok(std::fs::rename(file.with_extension("aside"), file)?)
    }

    fn database(&self, space: SpaceId) -> HostResult<std::path::PathBuf> {
        let data = self._root.path().canonicalize()?.join("data");
        Ok(crate::directory::sharded_path(&data, space).join("space.sqlite"))
    }

    /// Gives the person a Home with an [`ALIAS`], whose place it returns.
    async fn beside_home(&mut self, client: &mut Client) -> HostResult<Place> {
        let place = self.open(client, PERSON, ALIAS).await?;
        self.designate(client).await?;
        let set = self.event("name", Argument::Text("Ada".into()), 1);
        committed(self.settle(client, set).await?);
        Ok(std::mem::replace(&mut self.place, place))
    }

    /// Makes the current instance the root of its space.
    async fn designate(&self, client: &mut Client) -> HostResult<()> {
        let shared = &self.directory.shared;
        let request = ClientMessage::DesignateRoot {
            space: self.home.to_vec(),
            instance: Some(self.people.to_vec()),
            client_event_id: vec![200; 32],
        };
        shared.dispatch(
            Some(shared.turn(self.home).await?),
            Admission::default(),
            &client.peer,
            Request::View(request, Default::default()),
            Options::default(),
            Default::default(),
        )?;
        let (_, outcome) = client.outcome().await;
        committed(outcome);
        Ok(())
    }

    fn page(&self) -> ViewId {
        crate::http::web_view(self.plan.verified().executable()).unwrap()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_page_keeps_its_rows_while_another_space_cannot_open() -> HostResult<()> {
    let mut host = Host::with(PEOPLE, RemoteLookup::Refused).await?;
    let mut client = host.connect();
    let people = host.open(&client, 4, NAMED).await?;
    let set = host.event("rename", Argument::Text("Ada".into()), 1);
    committed(host.settle(&mut client, set).await?);
    let ada = host.open(&client, 5, NAMED).await?;
    let set = host.event("rename", Argument::Text("Ben".into()), 2);
    committed(host.settle(&mut client, set).await?);
    let ben = host.open(&client, 6, NAMED).await?;
    let eve = std::mem::replace(&mut host.place, people);
    for (place, id) in [(&ada, 3), (&ben, 4)] {
        let link = host.link("addProfile", place.home, place.people, id);
        committed(host.settle(&mut client, link).await?);
    }
    host.obstruct(ben.home).await?;
    host.obstruct(eve.home).await?;

    let mut viewer = host.connect();
    let shown = host.subscribe(&mut viewer, "names").await?;
    assert_eq!(shown, ["Ada", "syncing"]);
    let mut browser = host.browse();
    let shown = host.show(&mut browser, host.page()).await?;
    assert!(shown.contains(&"Ada".into()), "{shown:?}");
    assert!(shown.contains(&"syncing".into()), "{shown:?}");

    // This space has a reference to Ben's instance already.
    let again = host.link("addProfile", ben.home, ben.people, 7);
    committed(host.settle(&mut client, again).await?);

    // An event that gives the address of an instance that is new to this space
    // waits, and the session's later events wait behind it (SERVER-21). An event
    // of another session does not.
    let name = host.link("addProfile", eve.home, eve.people, 5);
    let outcome = host.settle(&mut client, name.clone()).await?;
    assert!(matches!(outcome, Outcome::Busy { .. }), "{outcome:?}");
    let mut other = host.connect();
    host.commit(&mut other, host.sign("hello", 6)).await?;

    host.repair(ben.home)?;
    host.repair(eve.home)?;
    viewer.shows("Ben").await?;
    host.commit(&mut client, name).await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_automatic_event_waits_for_a_home_that_cannot_open() -> HostResult<()> {
    let mut host = Host::with(RECORD, RemoteLookup::Refused).await?;
    let mut client = host.connect();
    let home = host.beside_home(&mut client).await?;
    drop(client);
    host.obstruct(home.home).await?;

    let mut client = host.connect();
    let write = host.event("write", Argument::Text("figs".into()), 2);
    committed(host.settle(&mut client, write).await?);
    host.retries(home.home, 2).await?;
    // Nobody has the page open while the Home is closed, and the server closes
    // the files of its space.
    drop(client);
    host.park(host.home).await?;
    host.retries(home.home, 1).await?;
    let mut client = host.connect();
    assert!(host.subscribe(&mut client, "kept").await?.is_empty());
    drop(client);
    host.repair(home.home)?;
    host.keeps(&["figs by Ada", "figs for Ada"]).await
}

/// A commit can leave an event whose handler reads the Home beside a rule that
/// cannot tell which of its events are due.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_event_withdrawn_while_a_home_was_closed_can_come_later() -> HostResult<()> {
    let personal = RECORD.replace("once<boolean>", "once<PerUser<boolean>>");
    let mut host = Host::with(&personal, RemoteLookup::Refused).await?;
    let mut client = host.connect();
    let home = host.beside_home(&mut client).await?;
    drop(client);
    host.obstruct(home.home).await?;

    let mut client = host.connect();
    host.write(&mut client, "figs", 2).await?;
    host.write(&mut client, "pears", 3).await?;
    assert_eq!(host.waiting().await?.len(), 2);
    host.repair(home.home)?;
    host.keeps(&["pears by Ada", "pears for Ada"]).await?;
    host.waits_for_nothing().await?;
    host.write(&mut client, "figs", 4).await?;
    host.keeps(&[
        "figs by Ada",
        "figs for Ada",
        "pears by Ada",
        "pears for Ada",
    ])
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn commits_that_wait_for_a_home_leave_one_scan_that_costs_nothing() -> HostResult<()> {
    let signed =
        "signed:once<boolean>(sign(s), s.topic ? {text:s.topic} : undefined, s.topic).pending,";
    let mut host = Host::with(&RECORD.replace(signed, ""), RemoteLookup::Refused).await?;
    let mut client = host.connect();
    let home = host.beside_home(&mut client).await?;
    drop(client);
    host.obstruct(home.home).await?;

    let mut client = host.connect();
    for (topic, id) in ["figs", "pears", "plums"].into_iter().zip(2..) {
        host.write(&mut client, topic, id).await?;
    }
    let stored = |waiting: &std::collections::BTreeMap<u64, u64>| {
        let ingress = *waiting.first_key_value().unwrap().0;
        let scan = crate::directory::restore::deferred_scan(&host.database(host.home)?, ingress)?;
        HostResult::Ok(scan.unwrap().deadline)
    };
    let first = host.waiting().await?;
    assert_eq!(first.len(), 1);
    let evaluated = stored(&first)?;
    host.retries(home.home, 2).await?;
    assert_eq!(host.waiting().await?, first);
    assert_eq!(stored(&first)?, evaluated);

    host.repair(home.home)?;
    host.keeps(&["plums for Ada"]).await?;
    host.waits_for_nothing().await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_later_change_can_take_an_event_that_waits_for_a_home() -> HostResult<()> {
    let mut host = Host::with(FOLLOW, RemoteLookup::Refused).await?;
    let mut client = host.connect();
    let home = host.beside_home(&mut client).await?;
    let follower = host.open(&client, 4, NAMED).await?;
    let friend = std::mem::replace(&mut host.place, follower);
    let follow = host.link("follow", friend.home, friend.people, 2);
    host.commit(&mut client, follow).await?;
    drop(client);
    host.obstruct(home.home).await?;

    let mut client = host.connect();
    let follower = std::mem::replace(&mut host.place, friend);
    let mut tried_to = 0;
    for (name, id) in [("Ben", 3), ("Cleo", 4)] {
        let shared = &host.directory.shared;
        let rename = host.event("rename", Argument::Text(name.into()), id);
        host.commit(&mut client, rename).await?;
        // The server tries the rule for this change before the next one.
        let tried = async {
            loop {
                let rules = shared.catalog.pending_rules(None)?;
                let last = rules.last().map_or(0, |rule| rule.id);
                if last > tried_to && shared.waves.lock().unwrap().tried.contains(&last) {
                    return HostResult::Ok(last);
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tried_to = tokio::time::timeout(Duration::from_secs(60), tried).await??;
    }
    // Only the later change goes on waiting.
    let one = async {
        while host.directory.shared.catalog.pending_rules(None)?.len() > 1 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        HostResult::Ok(())
    };
    tokio::time::timeout(Duration::from_secs(60), one).await??;
    host.place = follower;
    host.repair(home.home)?;
    host.keeps(&["seen by Ada"]).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wish_waits_for_a_home_that_cannot_open() -> HostResult<()> {
    let mut host = Host::with(GUEST, RemoteLookup::Refused).await?;
    let mut viewer = host.connect();
    assert_eq!(host.subscribe(&mut viewer, "shown").await?, ["none"]);
    drop(viewer);
    let mut client = host.connect();
    let home = host.beside_home(&mut client).await?;
    assert_eq!(host.subscribe(&mut client, "shown").await?, ["Ada"]);
    let made = host.void("make", 9);
    host.commit(&mut client, made.clone()).await?;
    drop(client);
    host.obstruct(home.home).await?;

    // The first request finds that the Home cannot open. The next one finds it
    // closed.
    let mut viewer = host.connect();
    assert_eq!(host.subscribe(&mut viewer, "shown").await?, ["syncing"]);
    let mut browser = host.browse();
    let shown = host.show(&mut browser, host.page()).await?;
    assert!(shown.contains(&"empty".into()), "{shown:?}");

    // An event that has its outcome does not wait for it again.
    host.commit(&mut host.connect(), made).await?;
    // Nothing is made while nobody knows what the Home offers.
    for (sender, make) in [
        (&mut viewer, host.void("make", 2)),
        (&mut browser, host.action("make", 2)),
    ] {
        let outcome = host.settle(sender, make).await?;
        assert!(matches!(outcome, Outcome::Busy { .. }), "{outcome:?}");
    }
    let mut client = host.connect();
    let write = host.event("write", Argument::Text("still here".into()), 3);
    host.commit(&mut client, write).await?;
    assert_eq!(host.subscribe(&mut client, "made").await?, ["nothing"]);
    // A client asks again for a view that shows nothing without the Home.
    let mut list = host.connect();
    host.request(&list, host.output("signed")).await?;
    deferred(&list.next().await);

    host.repair(home.home)?;
    viewer.shows("Ada").await?;
    browser.shows("Ada").await?;
    let answer = host.answer(&mut list, "signed").await?;
    assert!(matches!(answer, ServerMessage::First(_)), "{answer:?}");
    host.commit(&mut viewer, host.void("make", 2)).await?;
    let mut client = host.connect();
    assert_eq!(host.subscribe(&mut client, "made").await?, ["nothing"]);
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_page_that_needs_the_home_for_its_only_list_opens_after_the_home() -> HostResult<()> {
    let mut host = Host::with(OWN, RemoteLookup::Refused).await?;
    let mut client = host.connect();
    let home = host.beside_home(&mut client).await?;
    host.write(&mut client, "Ada", 2).await?;
    let mut browser = host.browse();
    assert_eq!(host.show(&mut browser, host.page()).await?, ["Ada"]);
    drop((client, browser));
    host.obstruct(home.home).await?;

    let mut browser = host.browse();
    for _ in 0..2 {
        host.request(&browser, host.page()).await?;
        deferred(&browser.next().await);
    }
    // The answer names the time until the server tries the Home again.
    let shared = &host.directory.shared;
    let grown = async {
        while shared.fenced_for_ms(home.home).is_none_or(|ms| ms < 3500) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(60), grown).await?;
    host.request(&browser, host.page()).await?;
    let delay = deferred(&browser.next().await);
    assert!(delay > 1000, "{delay}");
    host.repair(home.home)?;
    let shown = host.show(&mut browser, host.page());
    let shown = tokio::time::timeout(Duration::from_secs(60), shown).await??;
    assert_eq!(shown, ["Ada"]);
    Ok(())
}

#[tokio::test]
async fn a_fetch_waits_for_the_other_spaces_that_its_file_needs() -> HostResult<()> {
    let (host, mut client, cover) = Host::with_cover().await?;
    let shared = &host.directory.shared;
    // The first image has no picture while the cover is in use.
    forget(&shared.turn(host.home).await?);
    let held = shared.turn(cover.home).await?;
    host.request(&client, host.output("picture")).await?;
    let reply = tokio::time::timeout(Duration::from_secs(60), client.next()).await?;
    let ServerMessage::First(first) = reply else {
        panic!("expected the album, got {reply:?}")
    };
    assert!(host.file_location(&first.rows, false).is_none());
    drop(held);
    let at = host.wait_for_file(&mut client, first.sub_id).await?;
    let read = || {
        let at = Location {
            path: at.path.clone(),
            ..at
        };
        shared.read_file(&host.lookups, host.home, client.peer.clone(), at)
    };

    let mut held = shared.turn(cover.home).await?;
    let mut page = shared.turn(host.home).await?;
    let fetched = shared.fetch(&mut page, Default::default(), &client.peer, &at);
    drop(page);
    let Fetched::Needs(spaces) = fetched else {
        panic!("the fetch did not wait: {fetched:?}")
    };
    assert_eq!(spaces, [cover.home].into());
    let mut waiting = std::pin::pin!(read());
    let waited = tokio::time::timeout(Duration::from_millis(100), &mut waiting).await;
    assert!(waited.is_err(), "the read did not wait: {waited:?}");

    // A space that failed answers again once it has reopened.
    shared.hold_fences.store(true, Ordering::Relaxed);
    held.slot.fence(&std::io::Error::other("test fault"));
    drop(held);
    assert_eq!(waiting.await, Some(Err(())));
    shared.reopen_fenced(shared.turn(cover.home).await?);
    let picture = ("image/png".to_owned(), b"picture".to_vec());
    assert_eq!(read().await, Some(Ok(picture)));
    Ok(())
}

#[tokio::test]
async fn a_fetch_names_the_space_that_fails_behind_another() -> HostResult<()> {
    let empty = image(COVER, "picture", |_| Value::Undefined, 1);
    let mut host = Host::with(ALBUM, ready(empty)).await?;
    let mut client = host.connect();
    let shelf = host.open(&client, 4, COVER).await?;
    let file = host.upload(&client, b"picture").await?;
    let choose = host.event("choose", file, 1);
    committed(host.settle(&mut client, choose).await?);
    let cover = host.open(&client, 5, ALBUM).await?;
    let link = host.link("add", cover.home, cover.people, 2);
    committed(host.settle(&mut client, link).await?);
    let inner = host.open(&client, 6, ALBUM).await?;
    let link = host.link("add", inner.home, inner.people, 3);
    committed(host.settle(&mut client, link).await?);
    let outer = std::mem::replace(&mut host.place, shelf);
    let link = host.link("add", outer.home, outer.people, 4);
    committed(host.settle(&mut client, link).await?);
    // The page also shows a server that does not answer. No turn helps there.
    committed(host.settle(&mut client, host.remote("add", 5)).await?);
    host.peers.answer(RemoteLookup::Unavailable);
    let at = host.locate(&mut client, "picture").await?;
    let shared = &host.directory.shared;
    shared.hold_fences.store(true, Ordering::Relaxed);
    let needs_inner = |fetched| match fetched {
        Fetched::Needs(spaces) => {
            assert!(spaces.contains(&inner.home), "{spaces:?}");
            assert!(!spaces.contains(&ELSEWHERE), "{spaces:?}");
        }
        other => panic!("the fetch named no space: {other:?}"),
    };
    let path = [outer.home, inner.home, cover.home];
    let fetched = host.fetch(&client, &at, &path).await?;
    assert!(matches!(fetched, Fetched::File { .. }), "{fetched:?}");

    let others = [outer.home, cover.home];
    let mut inner_turn = shared.turn(inner.home).await?;
    needs_inner(host.fetch(&client, &at, &others).await?);
    inner_turn.slot.fence(&crate::directory::fence::damage());
    drop(inner_turn);
    needs_inner(host.fetch(&client, &at, &others).await?);
    Ok(())
}

#[tokio::test]
async fn a_fetch_refuses_a_file_whose_label_narrowed_after_it_was_sent() -> HostResult<()> {
    use commonfabric_core_exec::space_instance::SpaceInstance;
    use commonfabric_core_store::labels::LabelStore;
    let (host, mut client, cover) = Host::with_cover().await?;
    let at = host.locate(&mut client, "picture").await?;
    let fetched = host.fetch(&client, &at, &[cover.home]).await?;
    assert!(matches!(fetched, Fetched::File { .. }), "{fetched:?}");

    let shared = &host.directory.shared;
    let mut turn = shared.turn(cover.home).await?;
    turn.slot.update(|mut live| {
        let mut store = live.core.into_store()?;
        let mut labels = LabelStore::open(&store)?;
        let mut files = Vec::new();
        for relation in store.read(|s| Ok(s.relations()))? {
            for row in store.read(|s| s.scan_relation(relation))? {
                let mut fields = row.fields.iter();
                let file = fields.find(|(_, value)| matches!(value, Stored::Blob(_)));
                if let Some((&field, _)) = file {
                    files.push((relation, field, row.clone()));
                }
            }
        }
        let [(relation, field, row)] = &mut files[..] else {
            panic!("the cover holds {} files", files.len())
        };
        let shape = labels
            .class_shape(row.field_labels[field])
            .ok_or("the file has no label")?;
        let integrity = shape.integrity().to_vec();
        labels.write(&mut store, |tx| {
            let class = tx.intern_class(Label {
                confidentiality: vec![vec![Atom::User(did(&[9; 32]))]],
                integrity,
            })?;
            row.field_labels.insert(*field, class);
            tx.upsert_row(*relation, row)
        })?;
        live.core = SpaceInstance::open(store, false)?;
        Ok(live)
    })?;
    // An open space evaluates its image, which this write went past. It loads
    // the row from the store when it opens again.
    turn.slot.fence(&std::io::Error::other("test fault"));
    shared.reopen_fenced(turn);
    let fetched = host.fetch(&client, &at, &[cover.home]).await?;
    assert!(matches!(fetched, Fetched::Refused), "{fetched:?}");
    Ok(())
}

#[tokio::test]
async fn a_delegate_fetches_only_from_the_spaces_that_its_session_covers() -> HostResult<()> {
    let (mut host, mut owner, cover) = Host::with_cover().await?;
    let at = host.locate(&mut owner, "picture").await?;
    let mut delegate = host.open_session(AuthorityCase::Delegate);
    let seen = host.locate(&mut delegate, "picture").await?;
    let fetched = host.fetch(&delegate, &seen, &[cover.home]).await?;
    assert!(matches!(fetched, Fetched::File { .. }), "{fetched:?}");

    // A session that covers only the file's space gets the file on a page there.
    let source = cover.home;
    let album = std::mem::replace(&mut host.place, cover);
    let mut inside = host.open_session(AuthorityCase::Within(host.home));
    let seen = host.locate(&mut inside, "picture").await?;
    let fetched = host.fetch(&inside, &seen, &[]).await?;
    assert!(matches!(fetched, Fetched::File { .. }), "{fetched:?}");

    // One that covers only the album's space cannot open a view of the file.
    host.place = album;
    let mut outside = host.open_session(AuthorityCase::Within(host.home));
    let shown = host.answer(&mut outside, "picture").await?;
    assert!(matches!(shown, ServerMessage::Refusal(_)), "{shown:?}");
    let fetched = host.fetch(&outside, &at, &[source]).await?;
    assert!(matches!(fetched, Fetched::Refused), "{fetched:?}");
    Ok(())
}

#[tokio::test]
async fn a_file_here_that_another_server_names_follows_the_label_it_states() -> HostResult<()> {
    let (host, mut client, cover) = Host::beside_cover().await?;
    let named = Value::Blob(Box::new(BlobRef {
        space: cover.home,
        ..host.file(b"picture")
    }));
    let picture = |label| Value::Some(Datum::new(named, label));
    let public = image(COVER, "picture", picture, 1);
    let mut private = public.clone();
    private.cut.position = 2;
    let fields = Arc::make_mut(&mut private.fields);
    for label in &mut fields.get_mut("picture").unwrap().labels {
        label.confidentiality = vec![vec![Atom::User(did(&[9; 32]))]];
    }
    host.peers.answer(ready(public));
    committed(host.settle(&mut client, host.remote("add", 3)).await?);
    let at = host.locate(&mut client, "picture").await?;

    // The turn keeps the page as it was sent, whatever the server answers now.
    let shared = &host.directory.shared;
    let mut page = shared.turn(host.home).await?;
    let mut fetch = async || -> HostResult<Fetched> {
        let sources = [(cover.home, shared.turn(cover.home).await?)].into();
        Ok(shared.fetch(&mut page, sources, &client.peer, &at))
    };
    let fetched = fetch().await?;
    assert!(
        matches!(&fetched, Fetched::File { bytes, .. } if bytes == b"picture"),
        "{fetched:?}"
    );
    host.peers.answer(ready(private));
    let fetched = fetch().await?;
    assert!(matches!(fetched, Fetched::Refused), "{fetched:?}");
    host.peers.answer(RemoteLookup::Unavailable);
    let fetched = fetch().await?;
    assert!(matches!(fetched, Fetched::Unavailable), "{fetched:?}");
    Ok(())
}

/// The other server chooses the identities in what it sends, and one of them can be
/// that of a line here. It does not say the space of the line, so the page takes it as
/// a line of the other space. A page sends a line that it shows back with an event.
async fn name_a_row_of_the_page(page: &str, card: &str, export: &str) -> HostResult<()> {
    let host = Host::with(page, RemoteLookup::Refused).await?;
    let (mut client, mut viewer) = (host.connect(), host.connect());
    let text = |text: &str| Argument::Text(text.into());
    let fill = host.event("fill", text("first"), 1);
    committed(host.settle(&mut client, fill).await?);
    let own = host.named(&mut client, "texts").await?;

    let line = Value::Reference(Reference::Row(own.clone()));
    let value = |public| match export {
        "line" => line,
        _ => Value::Array(vec![Datum::new(line, public)]),
    };
    host.peers.answer(ready(image(card, export, value, 1)));
    let mut editor = host.connect();
    committed(host.settle(&mut editor, host.remote("addCard", 2)).await?);

    // The page shows the line of the card and sends it to its handler.
    let given = host.named(&mut viewer, "given").await?;
    let mark = |line: &RowKey, id| {
        let line = Argument::Row(line.relation.0, *line.id.as_bytes());
        host.event("mark", line, id)
    };
    let again = host.named(&mut host.connect(), "given").await?;
    assert_eq!(again, given);
    let outcome = host.settle(&mut viewer, mark(&given, 3)).await?;
    assert_eq!(host.stored(&own).await?, ["first"], "{outcome:?}");
    let reason = match outcome {
        Outcome::Rejected { reason } => reason,
        Outcome::Receipt(receipt) => match receipt.disposition {
            Disposition::Refused { reason } => reason,
            other => panic!("the event was not refused: {other:?}"),
        },
        other => panic!("the event was not refused: {other:?}"),
    };
    assert_eq!(reason.class(), ReasonClass::NotFound);
    let texts = host.subscribe(&mut host.connect(), "own").await?;
    assert_eq!(texts, ["first"]);
    assert_ne!(given, own);

    // A handler that commits reads nothing from another server.
    let all = host.event("markAll", text("all"), 4);
    let outcome = host.settle(&mut editor, all).await?;
    assert_eq!(rejected(outcome), ReasonClass::Unavailable);

    // The same handler changes the line when the page sends its own.
    committed(host.settle(&mut client, mark(&own, 5)).await?);
    assert_eq!(host.stored(&own).await?, ["marked"]);
    let texts = host.subscribe(&mut host.connect(), "own").await?;
    assert_eq!(texts, ["marked"]);
    Ok(())
}

#[tokio::test]
async fn another_server_cannot_name_a_row_of_the_page() -> HostResult<()> {
    name_a_row_of_the_page(LINES, LINES, "texts").await
}

/// The other server also chooses its plan. Lists of a plan that names no record are
/// compared by position.
#[tokio::test]
async fn another_server_cannot_name_a_row_of_the_page_without_record_names() -> HostResult<()> {
    let card = r#"
import {pattern, type PatternState, type Default} from "@commonfabric/pattern-language";
interface Line {text:string}
export default pattern((s:PatternState<{lines:Default<Line[],[]>}>)=>({texts:s.lines}));
"#;
    name_a_row_of_the_page(LINES, card, "texts").await
}

#[tokio::test]
async fn another_server_cannot_name_a_row_of_the_page_by_itself() -> HostResult<()> {
    let card = r#"
import {pattern, type PatternState, type Default} from "@commonfabric/pattern-language";
interface Line {text:string}
export default pattern((s:PatternState<{lines:Default<Line[],[]>; line:Line}>)=>({line:s.line}));
"#;
    let page = LINES
        .replace("texts:Line[]", "line:Line")
        .replace("lines:row.card.texts", "line:row.card.line")
        .replace(
            "for (const line of row.card.texts) line.text",
            "row.card.line.text",
        );
    name_a_row_of_the_page(&page, card, "line").await
}

/// A page with a shared text, whose events the page engine runs. Only `greet`
/// reads the profile.
const NOTEBOOK: &str = r#"
import {pattern, handler, UI, type PatternState, type InstanceRef, type Default, type Text}
    from "@commonfabric/pattern-language";
type Entry = {profile:InstanceRef<{name:string}>};
type State = {body:Default<Text,"">; profile?:InstanceRef<{name:string}>;
    presses:Default<number,0>;
    greeting:Default<string,"none">};
const follow = handler<Entry,State>(({profile},s)=>{s.profile=profile;});
const greet = handler<void,State>((_,s)=>{s.greeting=s.profile?.name ?? "nobody";});
const count = handler<void,State>((_,s)=>{s.presses+=1;});
export default pattern((s:PatternState<State>)=>({
    follow:follow(s), greeting:s.greeting, presses:s.presses,
    [UI]:<main><cf-code-editor $value={s.body}/><button onClick={greet(s)}>Greet</button>
        <button onClick={count(s)}>Count</button><p>{s.presses}</p></main>
}));
"#;

impl Host {
    /// Lets everybody read a space, so that events can store its values in
    /// other spaces.
    fn publish(&self, space: SpaceId) -> HostResult<()> {
        self.directory.park_idle(std::time::Duration::ZERO)?;
        let tree = self._root.path().join("data");
        let file = crate::directory::sharded_path(&tree, space).join("space.sqlite");
        let mut store = commonfabric_core_store::binding::Store::open(file)?;
        store.set_member(Subject::Everyone, Some(Role::Reader))?;
        store.park()?;
        Ok(())
    }

    /// Opens the page of the pattern in a browser session of its own.
    async fn open_page(&self) -> HostResult<Client> {
        let mut browser = self.browse();
        let page = crate::http::web_view(self.plan.verified().executable()).unwrap();
        self.request(&browser, page).await?;
        let first = browser.next().await;
        assert!(matches!(first, ServerMessage::First(_)), "{first:?}");
        Ok(browser)
    }
}

/// Whether an event of a page or a call of a verb committed.
fn saved(outcome: &Outcome) -> bool {
    match outcome {
        Outcome::Committed { .. } => true,
        Outcome::Receipt(receipt) => {
            matches!(receipt.disposition, Disposition::Committed { .. })
        }
        _ => false,
    }
}

/// SERVER-21. A press on a page waits while another request uses the space that
/// its handler reads.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_press_beside_a_shared_text_waits_for_a_space_in_use() -> HostResult<()> {
    let mut host = Host::with(NOTEBOOK, RemoteLookup::Refused).await?;
    host.peers.alone.store(true, Ordering::Relaxed);
    let mut client = host.connect();
    let notebook = host.open(&client, 4, PROFILE).await?;
    let profile = std::mem::replace(&mut host.place, notebook);
    host.publish(profile.home)?;
    let follow = host.link("follow", profile.home, profile.people, 1);
    committed(host.settle(&mut client, follow).await?);

    let mut browser = host.open_page().await?;
    let greet = host.action("greet", 2);
    let held = host.directory.shared.turn(profile.home).await?;
    let outcome = host.settle(&mut browser, greet.clone()).await?;
    assert!(matches!(outcome, Outcome::Busy { .. }), "{outcome:?}");
    drop(held);
    let outcome = host.settle(&mut browser, greet).await?;
    assert!(saved(&outcome), "{outcome:?}");
    Ok(())
}
