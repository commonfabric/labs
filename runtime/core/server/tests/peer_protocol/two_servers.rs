//! Two servers of one deployment, joined by streams in memory. A viewer's
//! routed session on the consumer reads a profile that the source holds.

use super::{cluster::*, *};
use commonfabric_core_abi::{Core, resolve::mount_delivery, source::SourceBundle};
use commonfabric_core_client::{Condition, Save, parse_lenient};
use commonfabric_core_ir::{
    identity::Id,
    plan::{ExecutablePlan, TemplateNode},
};
use commonfabric_core_protocol::{argument::Argument, session::ClientKind};
use commonfabric_core_server::{
    auth::Auth,
    directory::{
        CreationPolicy,
        remote::{ImageKey, RemoteLookup},
        sharded_path,
    },
    http::serve_directory,
    lifecycle::SessionConfig,
    peer_protocol::consumer::{LEASE, Limits, RemoteExports, Route},
    protocol::{Outcome, ReasonClass, ServerMessage},
};
use commonfabric_core_store::events::PrincipalId;
use tokio::net::TcpListener;

/// The texts a view shows before the expected one if it has no glitch.
const NOTHING: [&str; 0] = [];

const HOME: &str = r#"
import {pattern, handler, isUnavailable, type PatternState, type InstanceRef, type Default, type Wish}
    from "@commonfabric/pattern-language";
type Entry = {profile: InstanceRef<{name: string}>};
type State = {
    profiles: Default<Entry[], []>;
    note: Default<string, "none">;
    own?: Wish<string, "home", "name">;
};
const add = handler<Entry,State>(({profile},s)=>{s.profiles.push({profile});});
const write = handler<{text: string},State>(({text},s)=>{s.note=text;});
const copy = handler<Entry,State>(({profile},s)=>{s.note=profile.name;});
export const Home = pattern((s: PatternState<State>)=>({
    add: add(s), write: write(s), copy: copy(s), note: s.note, own: s.own ?? "no home",
    names: s.profiles.map(row=>isUnavailable(row.profile.name) ? "syncing" : row.profile.name)
}));
"#;

/// A board that draws each instance it lists, beside its own note. It can list
/// a board.
const DRAWING: &str = r#"
import {pattern, handler, UI, type PatternState, type InstanceRef, type Default}
    from "@commonfabric/pattern-language";
type Entry = {profile: InstanceRef<{name: string}>};
type State = {profiles: Default<Entry[], []>; note: Default<string, "none">};
const add = handler<Entry,State>(({profile},s)=>{s.profiles.push({profile});});
export const Home = pattern((s: PatternState<State>)=>({
    add: add(s), note: s.note, name: s.note,
    [UI]: <main><p>{s.note}</p>{s.profiles.map(row=><section>{row.profile}</section>)}</main>
}));
"#;

/// A board with a public text and a private one of its own. Another engine
/// prepares the page of a pattern with a text editor.
const WRITING: &str = r#"
import {pattern, handler, UI, type PatternState, type InstanceRef, type Default, type Text,
    type Confidential, type CurrentPrincipal} from "@commonfabric/pattern-language";
type Entry = {profile: InstanceRef<{name: string}>};
type Own = readonly [{type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal}];
type State = {profiles: Default<Entry[], []>; note: Default<string, "none">;
    open: Default<Text, "">; secret: Confidential<Default<Text, "">, Own>};
const add = handler<Entry,State>(({profile},s)=>{s.profiles.push({profile});});
export const Home = pattern((s: PatternState<State>)=>({
    add: add(s), note: s.note, name: s.note,
    [UI]: <main>
        <cf-code-editor $value={s.open}/><cf-code-editor $value={s.secret}/>
        {s.profiles.map(row=><section>{row.profile}</section>)}
    </main>
}));
"#;

/// A card that shows the name of a profile.
const CARD: &str = r#"
import {pattern, handler, isUnavailable, UI, type PatternState, type InstanceRef, type Default}
    from "@commonfabric/pattern-language";
type Entry = {profile: InstanceRef<{name: string}>};
type State = {profiles: Default<Entry[], []>};
const add = handler<Entry,State>(({profile},s)=>{s.profiles.push({profile});});
export const Card = pattern((s: PatternState<State>)=>({
    add: add(s), name: "Card",
    [UI]: <ul>{s.profiles.map(row=>
        <li>{isUnavailable(row.profile.name) ? "syncing" : row.profile.name}</li>)}</ul>
}));
"#;

/// A card that reads the one it lists. A page counts the cards by the pluses.
const LINK: &str = r#"
import {pattern, handler, isUnavailable, type PatternState, type InstanceRef, type Default}
    from "@commonfabric/pattern-language";
type Card = {name: string; next: string; deep: string};
type Entry = {profile: InstanceRef<Card>};
type State = {profiles: Default<Entry[], []>; note: Default<string, "none">};
const add = handler<Entry,State>(({profile},s)=>{s.profiles.push({profile});});
export const Home = pattern((s: PatternState<State>)=>({
    add: add(s), note: s.note, name: "Ada",
    next: s.profiles.map(row=>isUnavailable(row.profile.name) ? "." : row.profile.name).at(0) ?? "none",
    deep: "+"+(s.profiles.map(row=>isUnavailable(row.profile.deep) ? "." : row.profile.deep).at(0) ?? "end"),
    names: s.profiles.map(row=>isUnavailable(row.profile.next) || isUnavailable(row.profile.deep)
        ? "unavailable" : row.profile.next+" "+row.profile.deep)
}));
"#;

/// An instance that exports no view.
const BLANK: &str = r#"
import {pattern, type PatternState, type Default} from "@commonfabric/pattern-language";
export const Blank = pattern((s: PatternState<{name: Default<string, "Bo">}>)=>({name: s.name}));
"#;

/// A profile with a view of its own.
const DRAWN: &str = r#"
import {pattern, UI, type PatternState, type Default} from "@commonfabric/pattern-language";
export const Profile = pattern((s: PatternState<{name: Default<string,"Ada">}>)=>({
    name: s.name, [UI]: <b>{s.name}</b>
}));
"#;

/// A page that shows each name twice, with a test for its reason and without.
const TWICE: &str = r#"
import {pattern, handler, isSyncing, isUnavailable, UI, type PatternState, type InstanceRef,
    type Default} from "@commonfabric/pattern-language";
type Entry = {profile: InstanceRef<{name: string}>};
type State = {profiles: Default<Entry[], []>; note: Default<string, "none">};
const add = handler<Entry,State>(({profile},s)=>{s.profiles.push({profile});});
export const Home = pattern((s: PatternState<State>)=>({
    add: add(s), note: s.note,
    [UI]: <main><p>{s.note}</p>{s.profiles.map(row=><section>
        <i>{isSyncing(row.profile.name) ? "syncing" : isUnavailable(row.profile.name) ? "gone" : "here"}</i>
        <b>{isSyncing(row.profile.name) ? "syncing" : row.profile.name}</b>
    </section>)}</main>
}));
"#;

/// The root of a home that offers the first profile added to it.
const OFFERING: &str = r#"
import {pattern, handler, type PatternState, type InstanceRef, type Default}
    from "@commonfabric/pattern-language";
type Entry = {profile: InstanceRef<{name: string}>};
type State = {profiles: Default<Entry[], []>};
const add = handler<Entry,State>(({profile},s)=>{s.profiles.push({profile});});
export const Home = pattern((s: PatternState<State>)=>({
    add: add(s), note: "home", card: s.profiles.at(0)?.profile
}));
"#;

/// A page that looks up the profile that its reader's home offers. Every handler but
/// `write` reads it.
const LOOKING: &str = r#"
import {pattern, handler, isUnavailable, UI, type PatternState, type InstanceRef, type Default,
    type Confidential, type CurrentPrincipal, type Text, type Wish} from "@commonfabric/pattern-language";
type Own = readonly [{type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal}];
type State = {
    body: Default<Text, "">; seen: Confidential<Default<string, "none">, Own>;
    card?: Wish<InstanceRef<{name: string}>, "home", "card">;
};
type Entry = {text: string};
const nameOf = (s: State) => s.card===undefined ? "nothing" : s.card.name;
const write = handler<Entry,State>(({text},s)=>{s.seen=text;});
const copy = handler<Entry,State>(({text},s)=>{
    s.seen = text+(s.card===undefined ? "nothing" : s.card.name);
});
const help = handler<Entry,State>(({text},s)=>{s.seen = text+nameOf(s);});
const ask = handler<Entry,State>(({text},s)=>{
    s.seen = text+(s.card!==undefined && isUnavailable(s.card.name) ? "gone" : "there");
});
export const Page = pattern((s: PatternState<State>)=>({
    write: write(s), copy: copy(s), help: help(s), ask: ask(s), note: "page",
    [UI]: <main><cf-code-editor $value={s.body}/><p>{s.seen}</p></main>
}));
"#;

/// A profile that a home on the consumer can refer to.
struct Pair {
    cluster: Arc<Cluster>,
    source: Host,
    consumer: Host,
    view: Arc<RemoteExports>,
    /// The owner's session on the server that holds the profile.
    owner: Client,
    profile: Installed,
    home: Installed,
    /// The home's plan and its hash.
    plan: (ExecutablePlan, PlanHash),
}

/// Reads the plan of an instance that exports `note`, with its hash.
async fn plan_of(host: &Host, installed: &Installed) -> (ExecutablePlan, PlanHash) {
    let mut peer = host.open(OWNER, installed.space()).await;
    peer.watch(1, installed, ["note"]).await;
    let hash = peer.image().await.provider_plan_hash;
    peer.send(Request::Plan { plan_hash: hash }).await;
    let Reply::PlanData { bytes, .. } = peer.reply().await else {
        panic!("Expected a plan")
    };
    (decode_executable(&bytes).unwrap(), hash)
}

impl Pair {
    /// Starts with the profile on the source.
    async fn start() -> Self {
        Self::start_with("source", HOME, PROFILE).await
    }

    /// Starts with the profile on the server that `holder` names.
    async fn start_with(holder: &str, home: &str, profile: &str) -> Self {
        let cluster = Arc::new(Cluster::default());
        let view = Arc::new(RemoteExports::new(
            Arc::new(Peers(cluster.clone())),
            Limits::default(),
        ));
        let source = Host::start_with(Some(AUTHORITY), None).await;
        let consumer = Host::start_with(Some(AUTHORITY), Some(view.clone())).await;
        cluster.join("source", &source);
        cluster.join("consumer", &consumer);
        let (holds, lacks) = match holder {
            "source" => (&source, &consumer),
            "consumer" => (&consumer, &source),
            other => panic!("No server {other}"),
        };
        let mut owner = holds.client(OWNER).await;
        let profile = holds.install(&mut owner, 40, profile).await;
        cluster.serve(profile.space(), holder, 1);
        // A gate never opens a space that lives elsewhere.
        let name = profile.name().to_owned();
        lacks.gate.seen.lock().unwrap().insert(name);

        let mut local = consumer.client(OWNER).await;
        let home = consumer.install(&mut local, 10, home).await;
        grant(&mut local, &home, READER, Role::Reader, 13).await;
        let plan = plan_of(&consumer, &home).await;
        Self {
            cluster,
            source,
            consumer,
            view,
            owner,
            profile,
            home,
            plan,
        }
    }

    /// A session of `viewer` that a router brings to the home's space.
    async fn session(&self, viewer: u8) -> Session {
        self.session_of(viewer, &ClientKind::Row).await
    }

    async fn session_of(&self, viewer: u8, kind: &ClientKind) -> Session {
        let evidence = self.consumer.evidence(viewer);
        self.consumer
            .session(&evidence, viewer, kind, &self.home)
            .await
    }

    fn reference(&self) -> Argument {
        Argument::ExternalInstance {
            space: self.profile.space(),
            instance: self.profile.row(),
        }
    }

    /// Starts with a page that looks up the profile, which `holder` has.
    async fn looking(holder: &str, page: &str) -> Self {
        let mut pair = Self::start_with(holder, page, PROFILE).await;
        let mut owner = pair.consumer.client(OWNER).await;
        let root = pair.install_root(&mut owner, 60, OFFERING, true).await;
        let page = std::mem::replace(&mut pair.home, root);
        if holder == "consumer" {
            pair.add_in_place().await;
        } else {
            let mut session = pair.session(OWNER).await;
            session.follow("note").await;
            session.shows("home").await;
            pair.add(&mut session, 1).await;
        }
        pair.home = page;
        pair
    }

    /// Puts the profile on the owner's home.
    async fn add(&self, session: &mut Session, n: u8) {
        let profile = vec![("profile", self.reference())];
        session.call("add", profile, n).await;
        session.committed().await;
    }

    /// Puts a profile that the consumer holds on the owner's home.
    async fn add_in_place(&mut self) {
        let add = format!("{}/add", self.home.instance);
        let args = json!({"profile": self.profile.instance.to_string()});
        call(&mut self.owner, &add, args, 50).await;
    }

    /// Creates a space on the consumer whose root runs `source`. `home` makes
    /// it the home of `client`. Its events use the identifiers from `n` to
    /// `n + 3`.
    async fn install_root(
        &self,
        client: &mut Client,
        n: u8,
        source: &str,
        home: bool,
    ) -> Installed {
        // A home names the lineage of its root when it is created.
        let draft = self.consumer.save(client, &self.home.base, n, source);
        let draft = draft.await;
        let lineage: [u8; 32] = hex::decode(draft["lineage"].as_str().unwrap())
            .unwrap()
            .try_into()
            .unwrap();
        let created = client.create(home, Some(lineage), [n + 1; 32]).await;
        let created = created.unwrap();
        let base = parse_lenient(created["space_instance"].as_str().unwrap(), None).unwrap();
        let owner = did(&id(OWNER));
        let save = Save {
            bundle: SourceBundle {
                entry: "main.tsx".into(),
                modules: [("main.tsx".into(), source.replace("OWNER", &owner))].into(),
                lock: Some(draft["lock"].as_str().unwrap().into()),
            },
            condition: Condition::First,
            check: false,
            update_lock: false,
            edits: vec![],
            event_id: [n + 2; 32],
        };
        let saved = client.send_save(&base, save).await.unwrap();
        assert_eq!(saved["status"], "committed", "{saved}");
        let mut args = json!({"lineage": draft["lineage"], "bindings": {}, "root": true});
        if home {
            args["initial"] = json!(hex::encode(b"[]"));
        }
        let reply = call(client, &format!("{base}/instantiate"), args, n + 3).await;
        Installed {
            instance: parse_lenient(reply["instance"].as_str().unwrap(), None).unwrap(),
            base,
        }
    }

    /// Opens the home's page as a browser does.
    async fn open_page(&self) -> Session {
        let mut session = self.session_of(OWNER, &browser()).await;
        let mut templates = self.plan.0.templates.values();
        let page = templates
            .find(|template| {
                matches!(&template.root, TemplateNode::Element { tag, .. } if *tag == "main".into())
            })
            .unwrap();
        session.open(page.view.0).await;
        session
    }

    /// Opens the home's page as a browser does, and expects the views of
    /// `instances`, and no other, in its first screen.
    async fn draws(&self, instances: &[&Address]) {
        let mut session = self.open_page().await;
        loop {
            let message = session.receive().await;
            match ServerMessage::decode_positioned(&message).unwrap().0 {
                ServerMessage::First(mut first) => {
                    first.seq = 1;
                    paint(&mut Core::default(), &ServerMessage::First(first.clone()));
                    let tables = first.dictionaries.identifiers;
                    let drawn = mount_delivery(&tables, false).unwrap();
                    assert_eq!(drawn.windows.len(), instances.len());
                    for instance in instances {
                        let Some(Entity::Row(row)) = instance.entity() else {
                            panic!("{instance}")
                        };
                        assert!(drawn.ids.contains(row), "No view of {instance}");
                    }
                    return;
                }
                ServerMessage::Refusal(refusal) => panic!("No page: {:?}", refusal.reason),
                _ => {}
            }
        }
    }

    /// Creates an instance of `source` in the home's space.
    async fn neighbor(&self, owner: &mut Client, n: u8, source: &str) -> Address {
        let made = self.consumer.instance(owner, &self.home.base, n, source);
        made.await.instance
    }

    async fn rename(&mut self, n: u8) {
        let rename = format!("{}/rename", self.profile.instance);
        call(&mut self.owner, &rename, json!({}), n).await;
    }

    async fn stop(self) {
        drop(self.owner);
        self.consumer.stop().await;
        self.source.stop().await;
    }
}

/// XSPACE-66, T-XSPACE-19. An event that names a remote instance waits for it
/// while others commit, and the view then shows the remote value.
#[tokio::test(flavor = "multi_thread")]
async fn a_home_reads_a_profile_that_another_server_holds() {
    let pair = Pair::start().await;
    pair.cluster.hold(true);
    let (mut first, mut second) = (pair.session(OWNER).await, pair.session(OWNER).await);
    first
        .call("add", vec![("profile", pair.reference())], 1)
        .await;
    let text = Argument::Text("written".into());
    second.call("write", vec![("text", text)], 2).await;
    second.committed().await;
    pair.cluster.hold(false);
    first.committed().await;

    second.follow("names").await;
    second.shows("Ada").await;
    // XSPACE-59. The source learns which space the read came from.
    let opened = pair.cluster.opened();
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0].space, pair.profile.space());
    assert_eq!(opened[0].visited_path, [pair.home.space()]);

    // A handler can store the reference but not read through it.
    first
        .call("copy", vec![("profile", pair.reference())], 3)
        .await;
    assert_eq!(first.rejected().await, ReasonClass::Unavailable);
    pair.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_commit_on_the_source_updates_the_view_on_the_consumer() {
    let mut pair = Pair::start().await;
    let mut session = pair.session(OWNER).await;
    pair.add(&mut session, 1).await;
    session.follow("names").await;
    session.shows("Ada").await;
    pair.rename(20).await;
    // The view never goes back to waiting in between.
    assert_eq!(session.shows("Grace").await, NOTHING);
    pair.stop().await;
}

/// Two viewers read one space over two streams, which reach a commit at
/// different times. Neither view waits for the other's stream.
#[tokio::test(flavor = "multi_thread")]
async fn viewers_at_different_cuts_of_one_space_do_not_disturb_each_other() {
    let mut pair = Pair::start().await;
    grant(&mut pair.owner, &pair.profile, READER, Role::Reader, 20).await;
    let mut owner = pair.session(OWNER).await;
    let mut reader = pair.session(READER).await;
    pair.add(&mut owner, 1).await;
    owner.follow("names").await;
    owner.shows("Ada").await;
    // A commit that changes no export leaves the owner's image where it is,
    // and the reader's first image is newer.
    let visit = format!("{}/visit", pair.profile.instance);
    call(&mut pair.owner, &visit, json!({}), 21).await;
    reader.follow("names").await;
    reader.shows("Ada").await;
    pair.rename(22).await;
    assert_eq!(owner.shows("Grace").await, NOTHING);
    assert_eq!(reader.shows("Grace").await, NOTHING);
    pair.stop().await;
}

/// XSPACE-24, XSPACE-25. Without renewals the value goes, although the source
/// said nothing. The next answer brings it back.
#[tokio::test(flavor = "multi_thread")]
async fn a_value_that_is_not_renewed_disappears_when_its_lease_ends() {
    let mut pair = Pair::start().await;
    let mut session = pair.session(OWNER).await;
    pair.add(&mut session, 1).await;
    session.follow("names").await;
    session.shows("Ada").await;
    pair.cluster.hold(true);
    let held = std::time::Instant::now();
    pair.rename(20).await;
    assert_eq!(session.shows("syncing").await, NOTHING);
    let shown = held.elapsed();
    // A renewal can have been answered just before, but not long before.
    assert!(shown <= LEASE + Duration::from_secs(3), "{shown:?}");
    assert!(shown >= LEASE / 2, "{shown:?}");
    pair.cluster.hold(false);
    session.shows("Grace").await;
    pair.stop().await;
}

/// XSPACE-49, ADDR-15. A viewer who loses access sees nothing at once, and a
/// new grant is noticed without the viewer doing anything.
#[tokio::test(flavor = "multi_thread")]
async fn a_revocation_on_the_source_empties_the_view_on_the_consumer() {
    let mut pair = Pair::start().await;
    let mut owner = pair.session(OWNER).await;
    let mut reader = pair.session(READER).await;
    pair.add(&mut owner, 1).await;
    // Not a member of the profile's space yet.
    reader.follow("names").await;
    reader.shows("syncing").await;
    grant(&mut pair.owner, &pair.profile, READER, Role::Reader, 20).await;
    reader.shows("Ada").await;

    owner.follow("names").await;
    owner.shows("Ada").await;
    let args = json!({"subject": hex::encode(id(READER))});
    let revoke = format!("{}/revoke", pair.profile.base);
    let revoked = std::time::Instant::now();
    administer(&mut pair.owner, &revoke, args, 21).await;
    reader.shows("syncing").await;
    // It did not take a lease to end.
    let took = revoked.elapsed();
    assert!(took < LEASE / 2, "{took:?}");

    // The owner's own stream goes on. The revocation relabeled its value.
    pair.rename(22).await;
    let before = owner.shows("Grace").await;
    assert!(before.iter().all(|text| text == "Ada"), "{before:?}");
    pair.stop().await;
}

/// Closes the profile's space on `from`, and takes its files to `to`. No server
/// has the space open afterwards.
async fn carry(profile: &Installed, from: &Host, to: &Host) {
    let (space, name) = (profile.space(), profile.name());
    from.gate.seal(name);
    from.spaces.evict_space(name).await.unwrap();
    for tree in ["records", "data", "restore"] {
        let place =
            |host: &Host| sharded_path(&host.dir.path().join("directory").join(tree), space);
        let (from, to) = (place(from), place(to));
        if from.exists() {
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::rename(from, to).unwrap();
        }
    }
    let journal = |host: &Host| {
        let kept = format!("journal-{OWNER}/{}.space", hex::encode(space));
        host.dir.path().join(kept)
    };
    std::fs::create_dir_all(journal(to).parent().unwrap()).unwrap();
    std::fs::copy(journal(from), journal(to)).unwrap();
    from.gate.depart(name);
}

/// Opens the profile's space on `to` at `epoch`, after [`carry`] from `from`.
/// Returns the owner's session there.
async fn open_on(profile: &mut Installed, from: &Host, to: &Host, epoch: u64) -> Client {
    let name = profile.name().to_owned();
    to.gate.seen.lock().unwrap().insert(name.clone());
    to.gate.open(&name, epoch);
    let port = |host: &Host| format!("localhost:{}", host.addr.port());
    let instance = profile.instance.to_string();
    let instance = instance.replace(&port(from), &port(to));
    profile.instance = parse_lenient(&instance, None).unwrap();
    to.client(OWNER).await
}

/// The source closes the space, its files move, and a third server opens it at
/// the next epoch.
#[tokio::test(flavor = "multi_thread")]
async fn a_view_follows_its_source_to_another_server() {
    let mut pair = Pair::start().await;
    let mut session = pair.session(OWNER).await;
    pair.add(&mut session, 1).await;
    session.follow("names").await;
    session.shows("Ada").await;

    let next = Host::start_with(Some(AUTHORITY), None).await;
    let space = pair.profile.space();
    pair.cluster.join("next", &next);
    carry(&pair.profile, &pair.source, &next).await;
    pair.owner = open_on(&mut pair.profile, &pair.source, &next, 2).await;
    pair.cluster.serve(space, "next", 2);
    pair.rename(30).await;
    // The lease outlasted the move, so the view had no gap.
    assert_eq!(session.shows("Grace").await, NOTHING);
    let opened = pair.cluster.opened();
    assert_eq!(opened.last().unwrap().expected_epoch, 2);
    pair.stop().await;
    next.stop().await;
}

/// The view read the space in place, so no stream tells it of the move. The
/// space is parked on the way.
#[tokio::test(flavor = "multi_thread")]
async fn a_view_follows_its_source_off_its_own_server() {
    let mut pair = Pair::start_with("consumer", HOME, PROFILE).await;
    pair.add_in_place().await;
    let mut session = pair.session(OWNER).await;
    session.follow("names").await;
    session.shows("Ada").await;
    assert!(pair.cluster.opened().is_empty());

    let space = pair.profile.space();
    pair.cluster.route(space, Route::Parked);
    carry(&pair.profile, &pair.consumer, &pair.source).await;
    // Nothing vouches for the value until a server has the space open.
    assert_eq!(session.shows("syncing").await, NOTHING);
    pair.owner = open_on(&mut pair.profile, &pair.consumer, &pair.source, 2).await;
    pair.cluster.serve(space, "source", 2);
    session.shows("Ada").await;
    pair.rename(30).await;
    assert_eq!(session.shows("Grace").await, NOTHING);
    pair.stop().await;
}

/// The view reads the space in place again as soon as its server opens it.
#[tokio::test(flavor = "multi_thread")]
async fn a_view_follows_its_source_onto_its_own_server() {
    let mut pair = Pair::start().await;
    let mut session = pair.session(OWNER).await;
    pair.add(&mut session, 1).await;
    session.follow("names").await;
    session.shows("Ada").await;

    let space = pair.profile.space();
    pair.cluster.route(space, Route::Moving);
    carry(&pair.profile, &pair.source, &pair.consumer).await;
    // The image lapses, and no stream can bring another.
    session.shows("syncing").await;
    pair.owner = open_on(&mut pair.profile, &pair.source, &pair.consumer, 2).await;
    session.shows("Ada").await;
    pair.rename(30).await;
    assert_eq!(session.shows("Grace").await, NOTHING);
    pair.stop().await;
}

/// A move that is given up opens the space where it was.
#[tokio::test(flavor = "multi_thread")]
async fn a_view_opened_during_a_move_shows_its_source_once_it_reopens() {
    let mut pair = Pair::start_with("consumer", HOME, PROFILE).await;
    pair.add_in_place().await;
    let mut session = pair.session(OWNER).await;
    let name = pair.profile.name().to_owned();
    pair.consumer.gate.seal(&name);
    pair.consumer.spaces.evict_space(&name).await.unwrap();
    session.follow("names").await;
    session.shows("syncing").await;
    pair.consumer.gate.open(&name, 1);
    session.shows("Ada").await;
    pair.rename(30).await;
    assert_eq!(session.shows("Grace").await, NOTHING);
    pair.stop().await;
}

/// Only the server that holds a home reads it for a wish. The view keeps its
/// value while the home is away, and follows the home once it is back.
#[tokio::test(flavor = "multi_thread")]
async fn a_view_keeps_what_it_wished_from_a_home_that_is_away() {
    let pair = Pair::start().await;
    let mut owner = pair.consumer.client(OWNER).await;
    let own = pair.install_root(&mut owner, 60, PROFILE, true).await;
    let mut session = pair.session(OWNER).await;
    session.follow("own").await;
    session.shows("Ada").await;

    let name = own.name();
    pair.consumer.gate.seal(name);
    pair.consumer.spaces.evict_space(name).await.unwrap();
    pair.consumer.gate.forget(name);
    pair.consumer.gate.open(name, 2);
    call(
        &mut owner,
        &format!("{}/rename", own.instance),
        json!({}),
        70,
    )
    .await;
    assert_eq!(session.shows("Grace").await, NOTHING);
    drop(owner);
    pair.stop().await;
}

/// Presses the button `verb` of a [`LOOKING`] page as client event `n`.
async fn press(session: &mut Session, verb: &str, n: u8) -> Outcome {
    let text = Argument::Text(format!("{verb} {n} ").as_str().into());
    session.call(verb, vec![("text", text)], n).await;
    session.outcome().await
}

/// Whether an event that was not saved can be tried again.
fn waits(outcome: &Outcome) -> bool {
    match outcome {
        Outcome::Busy { .. } => true,
        Outcome::Rejected { reason } => reason.class() == ReasonClass::Unavailable,
        _ => false,
    }
}

/// [`LOOKING`] on the page engine, and on the directory.
fn looking_pages() -> [String; 2] {
    let editor = "<cf-code-editor $value={s.body}/>";
    [LOOKING.into(), LOOKING.replace(editor, "")]
}

/// LANG-114. A press does not need a profile that a lookup found on another server,
/// unless its handler reads it. While that server does not answer or is away, the press
/// can be tried again.
#[tokio::test(flavor = "multi_thread")]
async fn a_button_works_without_the_profile_that_another_server_holds() {
    for source in looking_pages() {
        let pair = Pair::looking("source", &source).await;
        let mut session = pair.open_page().await;
        let mut view = pair.open_page().await;
        let mut page = Page::default();
        page.wait(&mut view, "none").await;

        pair.cluster.hold(true);
        session
            .call("write", vec![("text", Argument::Text("silent".into()))], 2)
            .await;
        session.committed().await;
        page.wait(&mut view, "silent").await;
        pair.cluster.route(pair.profile.space(), Route::Down);
        let written = press(&mut session, "write", 3).await;
        assert!(matches!(written, Outcome::Committed { .. }), "{written:?}");
        page.wait(&mut view, "write 3 ").await;
        for (n, verb) in (4..).zip(["copy", "help", "ask"]) {
            let outcome = press(&mut session, verb, n).await;
            assert!(waits(&outcome), "{verb}: {outcome:?}");
        }
        pair.stop().await;
    }
}

/// LANG-114. A person who may not read the profile that a lookup found can press every
/// button whose handler does not read it.
#[tokio::test(flavor = "multi_thread")]
async fn a_button_works_without_a_profile_that_its_person_may_not_read() {
    for source in looking_pages() {
        let mut pair = Pair::looking("source", &source).await;
        grant(&mut pair.owner, &pair.profile, READER, Role::Owner, 20).await;
        let leave = format!("{}/leave", pair.profile.base);
        administer(&mut pair.owner, &leave, json!({}), 21).await;

        let mut session = pair.open_page().await;
        let mut view = pair.open_page().await;
        let mut page = Page::default();
        page.wait(&mut view, "none").await;
        let written = press(&mut session, "write", 2).await;
        assert!(matches!(written, Outcome::Committed { .. }), "{written:?}");
        page.wait(&mut view, "write 2 ").await;
        pair.stop().await;
    }
}

/// LANG-114. A profile in a space of this server that is closed for now holds up only a
/// press whose handler reads it. That press works once the space opens again.
#[tokio::test(flavor = "multi_thread")]
async fn a_button_works_without_the_profile_of_a_space_that_is_away() {
    for source in looking_pages() {
        let pair = Pair::looking("consumer", &source).await;
        let mut session = pair.open_page().await;
        let mut view = pair.open_page().await;
        let mut page = Page::default();
        page.wait(&mut view, "none").await;

        let name = pair.profile.name();
        pair.consumer.gate.seal(name);
        pair.consumer.spaces.evict_space(name).await.unwrap();
        let written = press(&mut session, "write", 2).await;
        assert!(matches!(written, Outcome::Committed { .. }), "{written:?}");
        page.wait(&mut view, "write 2 ").await;
        for (n, verb) in (3..).zip(["copy", "help", "ask"]) {
            let outcome = press(&mut session, verb, n).await;
            assert!(
                matches!(outcome, Outcome::Busy { .. }),
                "{verb}: {outcome:?}"
            );
        }

        pair.consumer.gate.open(name, 1);
        for (n, verb, seen) in [
            (6, "copy", "copy 6 Ada"),
            (7, "help", "help 7 Ada"),
            (8, "ask", "ask 8 there"),
        ] {
            let outcome = press(&mut session, verb, n).await;
            assert!(
                matches!(outcome, Outcome::Committed { .. }),
                "{verb}: {outcome:?}"
            );
            page.wait(&mut view, seen).await;
        }
        pair.stop().await;
    }
}

/// XSPACE-59, XSPACE-62. No stream is opened for a derivation that would come
/// back to a space it crossed, or cross too many.
#[tokio::test(flavor = "multi_thread")]
async fn a_cycle_across_servers_is_refused_without_asking() {
    use commonfabric_core_server::directory::remote::RemoteView;
    let pair = Pair::start().await;
    let evidence = Arc::new(pair.consumer.evidence(OWNER));
    let (viewer, authority) = (PrincipalId(id(OWNER)), [0; 32]);
    pair.view.admit(viewer, authority, &evidence);
    let space = pair.profile.space();
    let key = |path: Vec<[u8; 32]>| ImageKey {
        space,
        instance: Id::from_bytes(pair.profile.row()),
        viewer,
        authority,
        exports: Arc::new(names(["name"])),
        path: path.into(),
        open_levels: 1,
    };
    let spaces = |count| (0..count).map(|n| id(100 + n as u8)).collect::<Vec<_>>();
    let cycle = vec![pair.home.space(), space, id(100)];
    for refused in [key(cycle), key(spaces(MAX_VISITED_SPACES + 1))] {
        pair.view.need(refused.clone());
        assert!(matches!(pair.view.get(&refused), RemoteLookup::Unavailable));
    }
    assert!(pair.cluster.opened().is_empty());

    // One space fewer is within the limit, and the source answers.
    let allowed = key(spaces(MAX_VISITED_SPACES));
    pair.view.need(allowed.clone());
    let answered = async {
        while !matches!(pair.view.get(&allowed), RemoteLookup::Ready(_)) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    timeout(LIMIT, answered).await.unwrap();
    assert_eq!(pair.cluster.opened().len(), 1);
    pair.stop().await;
}

/// XSPACE-59. A chain on another server ends at the level at which it would end
/// here. What the first card of the chain knows by itself stays.
#[tokio::test(flavor = "multi_thread")]
async fn a_chain_on_another_server_ends_at_the_same_level() {
    let mut pair = Pair::start_with("source", LINK, LINK).await;
    // The profile lists the first of fifteen more cards of its space.
    let base = pair.profile.base.clone();
    let saved = pair.source.save(&mut pair.owner, &base, 60, LINK).await;
    let mut last = pair.profile.instance.clone();
    for n in 0..15 {
        let args = json!({"lineage": saved["lineage"], "bindings": {}, "root": false});
        let reply = call(
            &mut pair.owner,
            &format!("{base}/instantiate"),
            args,
            70 + n,
        )
        .await;
        let card = parse_lenient(reply["instance"].as_str().unwrap(), None).unwrap();
        show(&mut pair.owner, &last, &card, 90 + n).await;
        last = card;
    }

    // The home lists a card of its own space, and that one lists the profile.
    let mut owner = pair.consumer.client(OWNER).await;
    let lineage = hex::encode(pair.plan.0.header.lineage.0);
    let args = json!({"lineage": lineage, "bindings": {}, "root": false});
    let make = format!("{}/instantiate", pair.home.base);
    let reply = call(&mut owner, &make, args, 44).await;
    let card = parse_lenient(reply["instance"].as_str().unwrap(), None).unwrap();
    let home = std::mem::replace(&mut pair.home.instance, card.clone());
    let mut session = pair.session(OWNER).await;
    pair.add(&mut session, 1).await;
    pair.home.instance = home;
    show(&mut owner, &pair.home.instance, &card, 50).await;

    let mut session = pair.session(OWNER).await;
    session.follow("names").await;
    // The home is the first of seventeen levels.
    let before = session.shows(&format!("Ada {}.", "+".repeat(16))).await;
    assert!(
        before
            .iter()
            .all(|text| text == "unavailable" || text.starts_with(". ")),
        "{before:?}"
    );
    drop(owner);
    pair.stop().await;
}

/// A card with its own text and the texts of the cards that it lists.
const TREE: &str = r#"
import {pattern, handler, isUnavailable, type PatternState, type InstanceRef, type Default}
    from "@commonfabric/pattern-language";
type Entry = {profile: InstanceRef<{all: string}>};
type State = {profiles: Default<Entry[], []>; note: Default<string, "card">};
const add = handler<Entry,State>(({profile},s)=>{s.profiles.push({profile});});
const write = handler<{text: string},State>(({text},s)=>{s.note=text;});
export const Home = pattern((s: PatternState<State>)=>({
    add: add(s), write: write(s), note: s.note, name: s.note,
    all: s.note+s.profiles.map(row=>
        "("+(isUnavailable(row.profile.all) ? "?" : row.profile.all)+")").join(""),
    names: s.profiles.map(row=>isUnavailable(row.profile.all) ? "?" : row.profile.all)
}));
"#;

/// XSPACE-59. A page reads one card of another server at four depths. The server asks
/// for it once, and a change of the card reaches all four places together.
#[tokio::test(flavor = "multi_thread")]
async fn an_instance_that_is_read_at_several_depths_has_one_image() {
    let mut pair = Pair::start_with("source", TREE, TREE).await;
    let write = format!("{}/write", pair.profile.instance);
    call(&mut pair.owner, &write, json!({"text": "Ada"}), 60).await;

    // Each card of the home's space lists the next one and the card of the other server.
    let mut owner = pair.consumer.client(OWNER).await;
    let lineage = hex::encode(pair.plan.0.header.lineage.0);
    let make = format!("{}/instantiate", pair.home.base);
    let home = pair.home.instance.clone();
    let mut last = home.clone();
    for n in 0..3 {
        let args = json!({"lineage": lineage, "bindings": {}, "root": false});
        let reply = call(&mut owner, &make, args, 70 + n).await;
        let card = parse_lenient(reply["instance"].as_str().unwrap(), None).unwrap();
        show(&mut owner, &last, &card, 80 + n).await;
        pair.home.instance = last;
        let mut session = pair.session(OWNER).await;
        pair.add(&mut session, 1 + n).await;
        last = card;
    }
    pair.home.instance = last;
    let mut session = pair.session(OWNER).await;
    pair.add(&mut session, 4).await;
    pair.home.instance = home;

    let all = |name| format!("card(card(card({name}))({name}))({name})");
    let mut session = pair.session(OWNER).await;
    session.follow("names").await;
    session.shows(&all("Ada")).await;
    let watches = || {
        let row = pair.profile.row();
        let watched = pair.cluster.watched.lock().unwrap();
        watched.iter().filter(|watch| watch.instance == row).count()
    };
    assert_eq!(watches(), 1);

    call(&mut pair.owner, &write, json!({"text": "Grace"}), 61).await;
    let before = session.shows(&all("Grace")).await;
    assert!(before.iter().all(|text| text == "Grace"), "{before:?}");
    assert_eq!(watches(), 1);
    drop(owner);
    pair.stop().await;
}

/// Without a gate every space is this server's own, so no read would ever
/// leave it.
#[tokio::test]
async fn a_directory_without_a_gate_refuses_to_read_other_servers() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("public")).unwrap();
    let peers = Arc::new(Peers(Arc::default()));
    let remote = RemoteExports::new(peers, Limits::default());
    let auth = Auth::new(key(DEPLOYMENT), SessionConfig::default()).unwrap();
    let served = serve_directory(
        TcpListener::bind("127.0.0.1:0").await.unwrap(),
        dir.path().join("public"),
        auth.with_remote_view(Arc::new(remote)),
        dir.path().join("directory"),
        CreationPolicy::default(),
        Default::default(),
        std::future::pending(),
    );
    let refused = served.await.unwrap_err().to_string();
    assert!(
        refused.contains("needs a directory with a gate"),
        "{refused}"
    );
}

/// Lists `shown` on `board`, as client event `n`.
async fn show(owner: &mut Client, board: &Address, shown: &Address, n: u8) {
    let args = json!({"profile": shown.to_string()});
    call(owner, &format!("{board}/add"), args, n).await;
}

/// CLIENT-41. A profile of another space on this server does not keep the page
/// that draws it from arriving.
#[tokio::test(flavor = "multi_thread")]
async fn a_board_that_draws_a_profile_of_another_space_arrives() {
    let pair = Pair::start_with("source", DRAWING, DRAWN).await;
    pair.draws(&[]).await;
    let mut owner = pair.consumer.client(OWNER).await;
    let near = pair.consumer.install(&mut owner, 40, DRAWN).await;
    show(&mut owner, &pair.home.instance, &near.instance, 50).await;
    pair.draws(&[]).await;
    drop(owner);
    pair.stop().await;
}

/// CLIENT-41. A profile of another server does not keep the page that draws it
/// from arriving.
#[tokio::test(flavor = "multi_thread")]
async fn a_board_that_draws_a_profile_of_another_server_arrives() {
    let pair = Pair::start_with("source", DRAWING, DRAWN).await;
    pair.draws(&[]).await;
    let mut session = pair.session(OWNER).await;
    pair.add(&mut session, 1).await;
    pair.draws(&[]).await;
    pair.stop().await;
}

/// CLIENT-41. An instance without a view and one that was removed leave the
/// others drawn.
#[tokio::test(flavor = "multi_thread")]
async fn a_board_outlives_an_instance_that_it_draws() {
    let pair = Pair::start_with("source", DRAWING, DRAWN).await;
    let mut owner = pair.consumer.client(OWNER).await;
    let home = &pair.home.instance;
    let removed = pair.neighbor(&mut owner, 40, DRAWN).await;
    let kept = pair.neighbor(&mut owner, 44, DRAWING).await;
    show(&mut owner, home, &removed, 50).await;
    show(&mut owner, home, &kept, 51).await;
    pair.draws(&[&removed, &kept]).await;
    let blank = pair.neighbor(&mut owner, 54, BLANK).await;
    show(&mut owner, home, &blank, 56).await;
    pair.draws(&[&removed, &kept]).await;
    let Some(Entity::Row(row)) = removed.entity() else {
        panic!("{removed}")
    };
    let args = json!({"instance": hex::encode(row)});
    let remove = format!("{}/remove", pair.home.base);
    call(&mut owner, &remove, args, 52).await;
    pair.draws(&[&kept]).await;
    drop(owner);
    pair.stop().await;
}

/// CLIENT-41. A nested place that stays empty leaves the instance around it.
#[tokio::test(flavor = "multi_thread")]
async fn a_board_draws_a_board_that_lists_another_space() {
    let pair = Pair::start_with("source", DRAWING, DRAWN).await;
    let mut owner = pair.consumer.client(OWNER).await;
    let far = pair.consumer.install(&mut owner, 40, DRAWN).await;
    let inner = pair.neighbor(&mut owner, 44, DRAWING).await;
    show(&mut owner, &inner, &far.instance, 50).await;
    show(&mut owner, &pair.home.instance, &inner, 51).await;
    pair.draws(&[&inner]).await;
    drop(owner);
    pair.stop().await;
}

/// CLIENT-41. Boards that list each other, and themselves, are drawn once on
/// each way down.
#[tokio::test(flavor = "multi_thread")]
async fn boards_that_draw_each_other_end_somewhere() {
    let pair = Pair::start_with("source", DRAWING, DRAWN).await;
    let mut owner = pair.consumer.client(OWNER).await;
    let home = &pair.home.instance;
    show(&mut owner, home, home, 40).await;
    pair.draws(&[]).await;
    let other = pair.neighbor(&mut owner, 44, DRAWING).await;
    show(&mut owner, home, &other, 50).await;
    show(&mut owner, &other, home, 51).await;
    show(&mut owner, &other, &other, 52).await;
    pair.draws(&[&other]).await;
    drop(owner);
    pair.stop().await;
}

/// CLIENT-41. A card whose source is away is drawn again when only the source
/// comes back.
#[tokio::test(flavor = "multi_thread")]
async fn a_board_shows_the_source_of_its_card_once_it_reopens() {
    let mut pair = Pair::start_with("consumer", DRAWING, PROFILE).await;
    let mut owner = pair.consumer.client(OWNER).await;
    let card = pair.neighbor(&mut owner, 44, CARD).await;
    show(&mut owner, &card, &pair.profile.instance, 50).await;
    show(&mut owner, &pair.home.instance, &card, 51).await;
    let name = pair.profile.name().to_owned();
    pair.consumer.gate.seal(&name);
    pair.consumer.spaces.evict_space(&name).await.unwrap();
    let mut session = pair.open_page().await;
    let mut page = Page::default();
    page.wait(&mut session, "syncing").await;
    pair.consumer.gate.open(&name, 1);
    page.wait(&mut session, "Ada").await;
    pair.rename(30).await;
    page.wait(&mut session, "Grace").await;
    drop(owner);
    pair.stop().await;
}

/// VIEW-80, XSPACE-37. A profile on another server that no longer has a name
/// leaves the page that shows the name, and the name returns with the profile's
/// next version.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_stays_when_a_profile_of_another_server_loses_its_name() {
    let mut pair = Pair::start_with("source", TWICE, PROFILE).await;
    let base = pair.profile.base.clone();
    let saved = pair.source.save(&mut pair.owner, &base, 44, DRAWN).await;
    let args = json!({"lineage": saved["lineage"], "bindings": {}, "root": false});
    let reply = call(&mut pair.owner, &format!("{base}/instantiate"), args, 45).await;
    pair.profile.instance = parse_lenient(reply["instance"].as_str().unwrap(), None).unwrap();

    let mut session = pair.session(OWNER).await;
    pair.add(&mut session, 1).await;
    let mut session = pair.open_page().await;
    let mut page = Page::default();
    page.wait(&mut session, "Ada").await;
    let without = DRAWN.replace("name: s.name, ", "");
    assert_ne!(without, DRAWN);
    let mut lock = saved["lock"].clone();
    for (revision, source, shown) in [(1, without.as_str(), "gone"), (2, DRAWN, "Ada")] {
        let save = Save {
            bundle: SourceBundle {
                entry: "main.tsx".into(),
                modules: [("main.tsx".into(), source.into())].into(),
                lock: Some(lock.as_str().unwrap().into()),
            },
            condition: Condition::Revision(revision),
            check: false,
            update_lock: true,
            edits: vec![],
            event_id: [50 + revision as u8; 32],
        };
        let saved = pair.owner.send_save(&base, save).await.unwrap();
        assert_eq!(saved["status"], "committed", "{saved}");
        lock = saved["lock"].clone();
        page.wait(&mut session, shown).await;
    }
    pair.stop().await;
}

/// CLIENT-41. A page with text editors draws the same instances as one without.
#[tokio::test(flavor = "multi_thread")]
async fn a_board_with_editors_draws_the_instances_that_it_lists() {
    let pair = Pair::start_with("source", WRITING, DRAWN).await;
    pair.draws(&[]).await;
    let mut owner = pair.consumer.client(OWNER).await;
    let home = &pair.home.instance;
    let far = pair.consumer.install(&mut owner, 40, DRAWN).await;
    show(&mut owner, home, &far.instance, 50).await;
    show(&mut owner, home, home, 51).await;
    pair.draws(&[]).await;
    let other = pair.neighbor(&mut owner, 44, DRAWN).await;
    show(&mut owner, home, &other, 52).await;
    pair.draws(&[&other]).await;
    let same = pair.neighbor(&mut owner, 46, WRITING).await;
    show(&mut owner, home, &same, 53).await;
    pair.draws(&[&other, &same]).await;
    drop(owner);
    pair.stop().await;
}

/// CLIENT-41. The root of a space draws the same instances as any other page,
/// with a text editor, without one, and with no field beside the list.
#[tokio::test(flavor = "multi_thread")]
async fn a_root_draws_the_instances_that_it_lists() {
    let mut pair = Pair::start_with("consumer", DRAWING, PROFILE).await;
    let mut owner = pair.consumer.client(OWNER).await;
    let bare = DRAWING
        .replace("; note: Default<string, \"none\">", "")
        .replace("<p>{s.note}</p>", "")
        .replace("s.note", "\"none\"");
    for (source, n) in [(WRITING, 50), (DRAWING, 70), (bare.as_str(), 90)] {
        pair.home = pair.install_root(&mut owner, n, source, false).await;
        pair.plan = plan_of(&pair.consumer, &pair.home).await;
        let home = &pair.home.instance;
        let card = pair.neighbor(&mut owner, n + 4, DRAWN).await;
        show(&mut owner, home, &pair.profile.instance, n + 6).await;
        show(&mut owner, home, &card, n + 7).await;
        pair.draws(&[&card]).await;
    }
    drop(owner);
    pair.stop().await;
}
