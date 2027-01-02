//! References to patterns that other instances have bound inputs to and handed
//! over, and that an instance stores (DATA-72).

use super::{
    instance_bindings::{
        fork_now, instance, open_view, pattern, root_instance, save_next, upgrade, upgrade_on,
    },
    part_lookups::{Tab, call, send, send_on, times},
    *,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_ir::{identity::Id, plan::RelationId};
use commonfabric_core_protocol::{administration::LockEdit, argument::Argument};
use commonfabric_core_store::{binding::Store, schema::RelationKey};
use std::collections::{BTreeMap, BTreeSet};

const TYPES: &str = r#"
import {handler,pattern,UI,type Default,type InstanceRef,type JSX,type PatternRef,type PatternState,type Verb} from "@commonfabric/pattern-language";
type Team = {name:string};
type Shown = {title:string};
type Kind = PatternRef<{},Shown>;
type Form = PatternRef<{done:Verb<void>},Shown>;
type Offered = {name:string;kind:Kind;form:Form};
type Names = {from:string;to:string};
"#;

const TEAM: &str = r#"
export const Page = pattern((s:PatternState<{name:string}>)=>({name:s.name,[UI]:<p>{s.name}</p>}));
"#;

/// Offers two patterns for one of its two teams. Each of them is bound at one
/// place in the source.
const INSTALLER: &str = r#"
type State = {chat:InstanceRef<{install:Verb<Offered>;rename:Verb<Names>}>;first:InstanceRef<Team>;second:InstanceRef<Team>};
const Banner = pattern((s:PatternState<{team:InstanceRef<Team>}>)=>({title:s.team.name,[UI]:<b>{s.team}</b>}));
const Reply = pattern((s:PatternState<{team:InstanceRef<Team>;done:Verb<void>}>)=>({title:s.team.name,[UI]:<i>{s.team}</i>}));
const install = handler<{name:string;other:boolean},State>(({name,other},{chat,first,second})=>{
    const team = other ? second : first;
    chat.install({name, kind:Banner.bind({team}), form:Reply.bind({team})});
});
const rename = handler<Names,State>(({from,to},{chat})=>{chat.rename({from,to});});
export const Page = pattern((s:PatternState<State>)=>({install:install(s),rename:rename(s)}));
"#;

/// The same source without its patterns and without a chat to offer them to.
const NO_CHAT: &str = r#"
type State = {first:InstanceRef<Team>;second:InstanceRef<Team>};
const install = handler<{name:string;other:boolean},State>(()=>{});
const rename = handler<Names,State>(()=>{});
export const Page = pattern((s:PatternState<State>)=>({install:install(s),rename:rename(s)}));
"#;

/// Keeps each offer once, except for one with the name "copy". It shows the banner
/// of each entry, and opens the form of one with the name "now" at once.
const CHAT: &str = r#"
interface Entry {name:string;kind:Kind;form:Form;used:Default<number,0>}
type State = {entries:Default<Entry[],[]>;opened:Default<{entry:Entry;use?:InstanceRef<Shown>}[],[]>};
const install = handler<Offered,State>(({name,kind,form},s)=>{
    if (name==="copy" || !s.entries.some(e=>e.kind===kind)) s.entries.push({name,kind,form});
    if (name==="now") {
        const entry = s.entries.at(-1);
        if (entry===undefined) throw new Error("Missing offer.");
        s.opened.push({entry});
        const row = s.opened.at(-1);
        if (row===undefined) throw new Error("Missing row.");
        row.use = entry.form({done:done({entry})});
    }
});
const done = handler<void,{entry:Entry}>((_,{entry})=>{entry.used = entry.used+1;});
const rename = handler<Names,State>(({from,to},s)=>{
    const entry = s.entries.find(e=>e.name===from);
    if (entry!==undefined) entry.name = to;
});
const open = handler<{name:string},State>(({name},s)=>{
    const entry = s.entries.find(e=>e.name===name);
    if (entry===undefined) throw new Error("Missing offer.");
    s.opened.push({entry});
    const row = s.opened.at(-1);
    if (row===undefined) throw new Error("Missing row.");
    row.use = entry.form({done:done({entry})});
});
export const Page = pattern((s:PatternState<State>)=>({
    install:install(s), rename:rename(s), open:open(s),
    names:s.entries.map(e=>({name:e.name})),
    titles:s.opened.map(o=>({title:o.use?.title ?? "none"})),
    [UI]:<ul>{s.entries.map(e=><li>{e.name}<e.kind/></li>)}</ul>
}));
"#;

/// Lets a chat offer patterns of its own source to another chat.
const OWN_OFFERS: &str = r#"
const Banner = pattern((s:PatternState<{team:InstanceRef<Team>}>)=>({title:s.team.name,[UI]:<b>{s.team}</b>}));
const Reply = pattern((s:PatternState<{team:InstanceRef<Team>;done:Verb<void>}>)=>({title:s.team.name,[UI]:<i>{s.team}</i>}));
const send = handler<{name:string},State>(({name},{to,team})=>{
    if (to===undefined) throw new Error("Missing chat.");
    to.install({name, kind:Banner.bind({team}), form:Reply.bind({team})});
});
"#;
const NO_OFFERS: &str = r#"
const send = handler<{name:string},State>((_,{to})=>{
    if (to===undefined) throw new Error("Missing chat.");
});
"#;
const OWN_VERB: &str = "export const Page = pattern((s:PatternState<State>)=>({send:send(s),";

/// Shows two chats.
const HOST: &str = r#"
type State = {left:InstanceRef<{[UI]:JSX.Element}>;right:InstanceRef<{[UI]:JSX.Element}>};
export const Page = pattern((s:PatternState<State>)=>({[UI]:<div>{s.left}{s.right}</div>}));
"#;

struct Room {
    dir: tempfile::TempDir,
    server: Server,
    owner: Socket,
    space: Space,
    chat: (Space, PlanLock),
    installer: PlanLock,
    team: PlanLock,
    teams: [Space; 2],
    events: u8,
}

impl Room {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let mut owner = server.connect(1).await;
        let space = (id(10), create(&mut owner, &genesis(10, 1, 7)).await);
        let source = |text: &str| format!("{TYPES}{text}");
        let team = pattern(&mut owner, space, &source(TEAM), 1).await;
        let installer = pattern(&mut owner, space, &source(INSTALLER), 2).await;
        let lock = pattern(&mut owner, space, &source(CHAT), 3).await;
        let app = instance(&mut owner, space, &lock, 4, &[]).await;
        Self::furnished(dir, server, owner, space, (app, lock), installer, team).await
    }

    /// A room whose chat is the root of the space, with this source. A second
    /// person can write there.
    async fn with_root(chat: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let modules = [("main.tsx", chat)];
        let (mut owner, lock, space) = save_first(&server, 1, 10, "main.tsx", &modules, true).await;
        let app = root_instance(&mut owner, space, &lock, 4).await;
        let source = |text: &str| format!("{TYPES}{text}");
        let team = pattern(&mut owner, space, &source(TEAM), 2).await;
        let installer = pattern(&mut owner, space, &source(INSTALLER), 3).await;
        Self::furnished(dir, server, owner, space, (app, lock), installer, team).await
    }

    async fn furnished(
        dir: tempfile::TempDir,
        server: Server,
        mut owner: Socket,
        space: Space,
        chat: (Space, PlanLock),
        installer: PlanLock,
        team: PlanLock,
    ) -> Self {
        let mut teams = [space; 2];
        for (n, name) in ["Reds", "Blues"].into_iter().enumerate() {
            let name = Value::text(&name.into());
            teams[n] = instance(&mut owner, space, &team, 5 + n as u8, &[("name", name)]).await;
        }
        Self {
            dir,
            server,
            owner,
            space,
            chat,
            installer,
            team,
            teams,
            events: 10,
        }
    }

    fn next(&mut self) -> u8 {
        self.events += 1;
        self.events
    }

    /// Lets the next installers have this source.
    async fn installers(&mut self, source: &str) {
        let n = self.next();
        self.installer = pattern(&mut self.owner, self.space, source, n).await;
    }

    /// Makes an installer that offers for these two teams.
    async fn installer(&mut self, teams: [Space; 2]) -> Space {
        let n = self.next();
        let bindings = [
            ("chat", Value::Ref(self.chat.0.1)),
            ("first", Value::Ref(teams[0].1)),
            ("second", Value::Ref(teams[1].1)),
        ];
        instance(&mut self.owner, self.space, &self.installer, n, &bindings).await
    }

    /// Lets the second person read the space.
    async fn admit_reader(&mut self) {
        let n = self.next();
        let grant = SpaceVerb::Grant(person(2), Role::Reader);
        commit(&mut self.owner, self.space, n, grant).await;
    }

    /// Hands an offer for the first or the other team of an installer to the chat.
    async fn offer(&mut self, installer: Space, name: &str, other: bool) {
        assert_eq!(self.try_offer(installer, name, other).await, None);
    }

    /// Hands over an offer, or returns why that is refused.
    async fn try_offer(
        &mut self,
        installer: Space,
        name: &str,
        other: bool,
    ) -> Option<ReasonClass> {
        let n = self.next();
        let arguments = vec![
            ("name", Argument::Text(name.into())),
            ("other", Argument::Bool(other)),
        ];
        send(&mut self.owner, installer, "install", n, arguments).await
    }

    async fn open(&mut self, name: &str) {
        assert_eq!(self.try_open(name).await, None);
    }

    /// Opens an entry of the chat, or returns why the chat refuses it.
    async fn try_open(&mut self, name: &str) -> Option<ReasonClass> {
        let n = self.next();
        let arguments = vec![("name", Argument::Text(name.into()))];
        send(&mut self.owner, self.chat.0, "open", n, arguments).await
    }

    /// Sends a name to a verb.
    async fn name(&mut self, app: Space, verb: &str, name: &str) {
        let n = self.next();
        let arguments = vec![("name", Argument::Text(name.into()))];
        call(&mut self.owner, app, verb, n, arguments).await;
    }

    /// Renames an entry of the chat through a verb of the chat or an installer.
    async fn rename(&mut self, app: Space, from: &str, to: &str) {
        let n = self.next();
        let arguments = vec![
            ("from", Argument::Text(from.into())),
            ("to", Argument::Text(to.into())),
        ];
        call(&mut self.owner, app, "rename", n, arguments).await;
    }

    /// Presses a button of an open page of the chat. Returns whether that ran.
    async fn press(&mut self, tab: &mut Tab, button: &str) -> bool {
        let n = self.next();
        let (app, lock) = &self.chat;
        let outcome = tab.press(&mut self.owner, *app, lock, button, n).await;
        matches!(outcome, Outcome::Committed { .. })
    }

    async fn remove(&mut self, app: Space) {
        let n = self.next();
        let request = event(self.space, n, SpaceVerbId::Remove, one(app.1), None);
        let reply = invoke(&mut self.owner, request).await;
        assert_eq!(result(&reply), &Value::Unit);
    }

    /// Counts texts in what an export of the chat gives.
    async fn export(&mut self, name: &str, texts: &[&str]) -> Vec<usize> {
        let (app, lock) = &self.chat;
        let view = lock.views.active[&format!("entry#Page.{name}")];
        let rows = rows(&mut self.owner, *app, view, None).await;
        texts.iter().map(|text| times(&rows, text)).collect()
    }

    /// Opens the page of the chat and counts texts in what it paints.
    async fn page(&self, texts: &[&str]) -> Vec<usize> {
        self.page_of(1, texts).await
    }

    /// Opens the page of the chat for a person.
    async fn page_of(&self, person: u8, texts: &[&str]) -> Vec<usize> {
        self.page_on(None, person, texts).await
    }

    async fn page_on(&self, branch: Option<u64>, person: u8, texts: &[&str]) -> Vec<usize> {
        let (app, lock) = &self.chat;
        let url = format!("ws://{}/ws", self.server.addr);
        let socket = socket::authenticate_url(url, person).await;
        let (_, render) = Tab::show_on(socket, "the chat", *app, lock, branch).await;
        texts.iter().map(|text| times(&render, text)).collect()
    }

    /// Saves a source of the room again, unless it does not fit the patterns that
    /// it is linked to. Keeps the lock and the revision of the last save.
    async fn save(&mut self, source: &str, saved: &mut (PlanLock, u64)) -> bool {
        self.save_without(source, saved, &[]).await
    }

    /// Saves a source that no longer has some of its patterns, although it has new
    /// ones. The author confirms this for each name of theirs in the lock.
    async fn save_without(
        &mut self,
        source: &str,
        (lock, revision): &mut (PlanLock, u64),
        removed: &[&str],
    ) -> bool {
        let sections = [
            ("relations", &lock.relations),
            ("derivedSites", &lock.derived_sites),
            ("views", &lock.views),
            ("templates", &lock.templates),
            ("handlers", &lock.handlers),
            ("exports", &lock.exports),
        ];
        let mut edits = vec![];
        for (section, names) in sections {
            // The compiler makes the names of an event's fields itself.
            let names = names.active.keys().filter(|n| !n.starts_with("event:"));
            for name in names.filter(|name| removed.iter().any(|part| name.contains(part))) {
                edits.push(LockEdit {
                    section: section.into(),
                    name: name.clone(),
                    rename_to: None,
                });
            }
        }
        let options = Options {
            edits,
            ..options(self.next(), Condition::ExpectedRevision(*revision))
        };
        let saved = save_next(&mut self.owner, self.space, source, lock, options).await;
        match saved.0 {
            SaveResult::Accepted { lock: next, .. } => {
                *lock = PlanLock::parse(std::str::from_utf8(&next).unwrap()).unwrap();
                *revision += 1;
                true
            }
            SaveResult::Rejected { diagnostics } => {
                let mut rules = diagnostics.iter().map(|d| d.rule.as_str());
                assert!(rules.all(|rule| rule == "upgrade"), "{diagnostics:?}");
                false
            }
            other => panic!("{other:?}"),
        }
    }

    async fn restart(self) -> Self {
        self.server.stop().await;
        let server = Server::start(self.dir.path(), 99).await;
        let owner = server.connect(1).await;
        Self {
            server,
            owner,
            ..self
        }
    }
}

/// Changes each of `parts` in the text, which has it once.
fn changed(text: &str, parts: &[(&str, &str)]) -> String {
    let change = |text: String, (from, to): &(&str, &str)| {
        assert_eq!(text.matches(from).count(), 1, "{from}");
        text.replace(from, to)
    };
    parts.iter().fold(text.into(), change)
}

#[tokio::test]
async fn offers_from_one_place_keep_their_own_inputs() {
    let mut room = Room::new().await;
    let installer = room.installer(room.teams).await;
    room.offer(installer, "one", false).await;
    assert_eq!(room.page(&["one", "Reds", "Blues"]).await, [1, 1, 0]);
    room.offer(installer, "two", true).await;
    // The chat keeps an offer once, also if another one came between.
    room.offer(installer, "again", false).await;
    for restarted in [false, true] {
        if restarted {
            room = room.restart().await;
        }
        let texts = ["one", "two", "again", "Reds", "Blues"];
        assert_eq!(room.page(&texts).await, [1, 1, 0, 1, 1]);
        assert_eq!(room.export("names", &texts[..3]).await, [1, 1, 0]);
    }
    room.open("one").await;
    room.open("two").await;
    assert_eq!(room.export("titles", &["Reds", "Blues"]).await, [1, 1]);
    // An event that changes another field keeps the reference.
    room.rename(room.chat.0, "two", "second").await;
    assert_eq!(room.page(&["one", "second", "Reds", "Blues"]).await, [1; 4]);
    // Two rows can hold one offer.
    room.offer(installer, "copy", true).await;
    let texts = ["one", "second", "copy", "Reds", "Blues"];
    assert_eq!(room.page(&texts).await, [1, 1, 1, 1, 2]);
}

#[tokio::test]
async fn an_event_opens_the_offer_that_it_brings() {
    let mut room = Room::new().await;
    let installer = room.installer(room.teams).await;
    room.offer(installer, "one", false).await;
    room.offer(installer, "now", true).await;
    assert_eq!(room.export("titles", &["Reds", "Blues"]).await, [0, 1]);
}

#[tokio::test]
async fn offers_from_two_installers_keep_their_own_inputs() {
    let mut room = Room::new().await;
    let [reds, blues] = room.teams;
    let first = room.installer([reds, blues]).await;
    let second = room.installer([blues, reds]).await;
    room.offer(first, "one", false).await;
    room.offer(second, "two", false).await;
    // The other installer binds the same team, so this is the same offer.
    room.offer(second, "again", true).await;
    let texts = ["one", "two", "again", "Reds", "Blues"];
    assert_eq!(room.page(&texts).await, [1, 1, 0, 1, 1]);
    room.open("two").await;
    assert_eq!(room.export("titles", &["Reds", "Blues"]).await, [0, 1]);
}

/// A bound instance gets a new plan when its pattern is saved again.
#[tokio::test]
async fn an_offer_follows_the_next_plan_of_its_team() {
    let mut room = Room::new().await;
    let installer = room.installer(room.teams).await;
    room.offer(installer, "one", false).await;
    let n = room.next();
    let renamed = r#"[UI]:<p>{s.name+" team"}</p>"#;
    let source = format!("{TYPES}{TEAM}").replace("[UI]:<p>{s.name}</p>", renamed);
    let saved = upgrade(&mut room.owner, room.space, &source, &room.team, n, 1).await;
    assert!(matches!(saved, SaveResult::Accepted { .. }), "{saved:?}");
    assert_eq!(room.page(&["one", "Reds team"]).await, [1, 1]);
    // An offer from before and one from after the change are the same.
    room.offer(installer, "again", false).await;
    room.offer(installer, "two", true).await;
    let texts = ["one", "again", "two", "Reds team", "Blues team"];
    assert_eq!(room.page(&texts).await, [1, 0, 1, 1, 1]);
    room.open("one").await;
    assert_eq!(room.export("titles", &["Reds"]).await, [1]);
}

/// Only the offers that need the removed instance show nothing.
#[tokio::test]
async fn a_chat_stays_readable_when_a_bound_team_is_removed() {
    let mut room = Room::new().await;
    let [reds, blues] = room.teams;
    let first = room.installer([reds, blues]).await;
    room.offer(first, "one", true).await;
    let (app, lock) = (room.chat.0, room.chat.1.clone());
    let (mut tab, _) = Tab::open(&room.server, "the chat", app, &lock).await;
    room.remove(blues).await;
    assert_eq!(room.page(&["one", "Blues"]).await, [1, 0]);
    assert_eq!(room.export("names", &["one"]).await, [1]);
    assert_eq!(room.try_open("one").await, Some(ReasonClass::Policy));
    room.offer(first, "two", false).await;
    tab.follow("the chat", vec!["two", "Reds"]).await;
    let texts = ["one", "two", "Reds", "Blues"];
    assert_eq!(room.page(&texts).await, [1, 1, 1, 0]);
    room.open("two").await;
    assert_eq!(room.export("titles", &["Reds"]).await, [1]);
    // An event that changes another field keeps the reference, also if an
    // instance sends it that offers from the same places.
    room.rename(room.chat.0, "one", "former").await;
    room.rename(first, "former", "last").await;
    assert_eq!(room.page(&["last", "two", "Reds"]).await, [1; 3]);
}

/// Two chats number their references alone, and one page shows both.
#[tokio::test]
async fn a_page_that_shows_two_chats_shows_their_offers() {
    let mut room = Room::new().await;
    let [reds, blues] = room.teams;
    let first = room.installer([reds, blues]).await;
    room.offer(first, "one", false).await;
    let n = room.next();
    let source = format!("{TYPES}{HOST}");
    let host = pattern(&mut room.owner, room.space, &source, n).await;
    let n = room.next();
    let other = instance(&mut room.owner, room.space, &room.chat.1, n, &[]).await;
    let chat = std::mem::replace(&mut room.chat.0, other);
    let second = room.installer([reds, blues]).await;
    room.offer(second, "two", true).await;
    let n = room.next();
    let chats = [("left", Value::Ref(chat.1)), ("right", Value::Ref(other.1))];
    let app = instance(&mut room.owner, room.space, &host, n, &chats).await;
    let (mut tab, render) = Tab::open(&room.server, "both chats", app, &host).await;
    let texts = ["one", "Reds", "two", "Blues"];
    assert_eq!(texts.map(|text| times(&render, text)), [1; 4]);
    room.offer(second, "three", false).await;
    tab.follow("both chats", vec!["three", "Reds"]).await;
}

/// A pattern of another source reads fields of the instance that the offer binds,
/// and of one that the chat supplies. The chat reads neither. A part of the offered
/// pattern gets one of them too.
#[tokio::test]
async fn an_offer_shows_fields_of_the_instances_it_gets() {
    let mut room = Room::new().await;
    let types = changed(
        TYPES,
        &[(
            "PatternRef<{},Shown>",
            "PatternRef<{host:InstanceRef<Team>},Shown>",
        )],
    );
    let team = changed(
        TEAM,
        &[
            (
                "export",
                "const rename = handler<{to:string},{name:string}>(({to},s)=>{s.name=to;});\nexport",
            ),
            ("name:s.name,", "name:s.name,rename:rename(s),"),
        ],
    );
    let banner = changed(
        INSTALLER,
        &[
            (
                "Banner = pattern((s:PatternState<{team:InstanceRef<Team>}>)",
                "Host = pattern((s:PatternState<{host:InstanceRef<Team>}>)=>({[UI]:<i>{s.host.name+\" hosts\"}</i>}));
const Plays = pattern((s:PatternState<{team:InstanceRef<Team>}>)=>({[UI]:<em>{s.team.name+\" plays\"}</em>}));
const Banner = pattern((s:PatternState<{team:InstanceRef<Team>;host:InstanceRef<Team>}>)",
            ),
            ("<b>{s.team}</b>", "<b>{s.team.name}<Host host={s.host}/><Plays team={s.team}/></b>"),
        ],
    );
    let chat = changed(
        CHAT,
        &[
            ("type State = {", "type State = {host:InstanceRef<Team>;"),
            ("<e.kind/>", "<e.kind host={s.host}/>"),
        ],
    );
    let n = room.next();
    let team = pattern(&mut room.owner, room.space, &format!("{types}{team}"), n).await;
    let mut apps = [room.chat.0; 3];
    for (app, name) in apps.iter_mut().zip(["Greens", "Whites", "Reds"]) {
        let n = room.next();
        let name = [("name", Value::text(&name.into()))];
        *app = instance(&mut room.owner, room.space, &team, n, &name).await;
    }
    let n = room.next();
    let lock = pattern(&mut room.owner, room.space, &format!("{types}{chat}"), n).await;
    let [greens, whites, host] = apps;
    let n = room.next();
    let bindings = [("host", Value::Ref(host.1))];
    let app = instance(&mut room.owner, room.space, &lock, n, &bindings).await;
    room.chat = (app, lock.clone());
    room.installers(&format!("{types}{banner}")).await;
    let installer = room.installer([greens, whites]).await;
    for (name, other) in [("one", false), ("copy", false), ("two", true)] {
        room.offer(installer, name, other).await;
    }
    let (mut tab, render) = Tab::open(&room.server, "the chat", app, &lock).await;
    // Each offer has a part of its own source that shows the team of that offer.
    let texts = [
        "one",
        "copy",
        "two",
        "Greens plays",
        "Whites plays",
        "Reds hosts",
    ];
    let shown = texts.map(|text| times(&render, text));
    assert_eq!(shown, [1, 1, 1, 2, 1, 3]);
    // An open page shows the new value of a field.
    for (team, name, text) in [
        (greens, "Golds", "Golds plays"),
        (host, "Blacks", "Blacks hosts"),
    ] {
        let n = room.next();
        let to = vec![("to", Argument::Text(name.into()))];
        call(&mut room.owner, team, "rename", n, to).await;
        tab.follow("the chat", vec![text]).await;
    }
    // Only the offer that needs the removed instance shows nothing.
    room.remove(whites).await;
    let texts = [
        "one",
        "copy",
        "two",
        "Golds plays",
        "Whites",
        "Blacks hosts",
    ];
    assert_eq!(room.page(&texts).await, [1, 1, 1, 2, 0, 2]);
}

/// A chat whose offers want other inputs from the chat than a single verb.
/// `inputs` are the types that `open` supplies with `values`.
fn asking(inputs: &str, values: &str) -> String {
    let chat = changed(
        CHAT,
        &[
            (
                "type State = {entries:",
                "type State = {other:InstanceRef<Team>;entries:",
            ),
            ("row.use = entry.form({done:done({entry})});\n    }", "}"),
            (
                "row.use = entry.form({done:done({entry})});",
                &format!("row.use = entry.form({{{values}}});"),
            ),
            (
                "const open = handler<{name:string},State>(({name},s)",
                "const undo = handler<void,{entry:Entry}>((_,{entry})=>{entry.used = 0;});
const open = handler<{name:string;left?:string},State>(({name,left},s)",
            ),
        ],
    );
    let types = changed(TYPES, &[("PatternRef<{done:Verb<void>},", inputs)]);
    format!("{types}{chat}")
}

/// An instance that is created from an offer gets whatever inputs its contract
/// names, and needs no verb among them.
#[tokio::test]
async fn an_offer_opens_with_the_inputs_that_its_chat_supplies() {
    for (inputs, values, title, shown) in [
        ("", "", "s.team.name", "Reds"),
        (
            "note:string",
            "note:\"Go \"+name",
            "s.note+\" \"+s.team.name",
            "Go one Reds",
        ),
        ("note?:string", "", "s.note ?? \"No note\"", "No note"),
        (
            "other?:InstanceRef<Team>",
            "other:s.other",
            "s.other?.name ?? \"No team\"",
            "Blues",
        ),
        // The event leaves the field out.
        (
            "note?:string",
            "note:left",
            "s.note ?? \"No note\"",
            "No note",
        ),
        (
            "at:{x:number;y:number};tags:string[]",
            "at:{x:1,y:2},tags:[\"a\",name]",
            "`${s.at.x}/${s.at.y} ${s.tags.join(\"+\")}`",
            "1/2 a+one",
        ),
        (
            "undo:Verb<void>;done:Verb<void>;note:string",
            "undo:undo({entry}),done:done({entry}),note:\"Both\"",
            "s.note",
            "Both",
        ),
    ] {
        let mut room = Room::new().await;
        let contract = format!("PatternRef<{{{inputs}}},");
        let n = room.next();
        let lock = pattern(&mut room.owner, room.space, &asking(&contract, values), n).await;
        let n = room.next();
        let other = [("other", Value::Ref(room.teams[1].1))];
        room.chat = (
            instance(&mut room.owner, room.space, &lock, n, &other).await,
            lock,
        );
        let types = changed(TYPES, &[("PatternRef<{done:Verb<void>},", &contract)]);
        let reply = [
            (
                "team:InstanceRef<Team>;done:Verb<void>",
                "team:InstanceRef<Team>;REPLY",
            ),
            ("title:s.team.name,[UI]:<i>", "title:TITLE,[UI]:<i>"),
        ];
        let installer = changed(INSTALLER, &reply)
            .replace("REPLY", inputs)
            .replace("TITLE", title);
        room.installers(&format!("{types}{installer}")).await;
        let installer = room.installer(room.teams).await;
        room.offer(installer, "one", false).await;
        room.open("one").await;
        assert_eq!(room.export("titles", &[shown]).await, [1], "{inputs}");
        let mut room = room.restart().await;
        assert_eq!(room.page(&["one"]).await, [1], "{inputs}");
        assert_eq!(room.export("titles", &[shown]).await, [1], "{inputs}");
        if inputs == "other?:InstanceRef<Team>" {
            use commonfabric_core_store::instances::Source;

            // The second team is an authenticated endpoint, including after a restart.
            room.server.stop().await;
            let path = sharded_path(&room.dir.path().join("directory/data"), room.space.0)
                .join("space.sqlite");
            let child = rusqlite::Connection::open(&path)
                .unwrap()
                .query_row("SELECT id FROM linked_instances", [], |row| row.get(0))
                .unwrap();
            let store = Store::open(path).unwrap();
            let child = Id::from_bytes(child);
            let bindings = store.read(|s| s.bindings(child)).unwrap();
            let plan = store.read(|s| s.instance(child)).unwrap().unwrap().plan;
            let team = room.teams[1].1;
            let provider = store
                .read(|s| s.instance(Id::from_bytes(team)))
                .unwrap()
                .unwrap()
                .plan;
            assert!(bindings.iter().any(|(id, binding)| {
                matches!(&binding.source, Source::Instance(edge)
                    if edge.instance == team && edge.input == id.0
                        && edge.consumer == plan.0 && edge.provider == provider.0)
            }));
        }
    }
}

/// A pattern that keeps offers for itself, and hands them to another chat.
const KEEPER: &str = r#"
interface Entry {name:string;kind:Kind;form:Form}
type State = {team:InstanceRef<Team>;to?:InstanceRef<{install:Verb<Offered>}>;entries:Default<Entry[],[]>;opened:Default<{name:string;use?:InstanceRef<Shown>}[],[]>};
const Banner = pattern((s:PatternState<{team:InstanceRef<Team>}>)=>({title:s.team.name,[UI]:<b>{s.team}</b>}));
const Reply = pattern((s:PatternState<{team:InstanceRef<Team>;done:Verb<void>}>)=>({title:s.team.name,[UI]:<i>{s.team}</i>}));
const done = handler<void,{entry:Entry}>((_,{entry})=>{entry.name = "done";});
const add = handler<{name:string},State>(({name},s)=>{
    s.entries.push({name,kind:Banner.bind({team:s.team}),form:Reply.bind({team:s.team})});
});
const open = handler<{name:string},State>(({name},s)=>{
    const entry = s.entries.find(e=>e.name===name);
    if (entry===undefined) throw new Error("Missing offer.");
    s.opened.push({name});
    const row = s.opened.at(-1);
    if (row===undefined) throw new Error("Missing row.");
    row.use = entry.form({done:done({entry})});
});
const send = handler<{name:string},State>(({name},{to,entries})=>{
    const entry = entries.find(e=>e.name===name);
    if (to===undefined || entry===undefined) throw new Error("Missing chat or offer.");
    to.install({name,kind:entry.kind,form:entry.form});
});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), open:open(s), send:send(s),
    titles:s.opened.map(o=>({title:o.use?.title ?? "none"})),
    [UI]:<ul>{s.entries.map(e=><li>{e.name}<e.kind/></li>)}</ul>
}));
"#;

/// An instance stores references to patterns of its own source, and hands a stored
/// reference on to another instance.
#[tokio::test]
async fn an_instance_keeps_offers_of_its_own_and_hands_them_on() {
    let mut room = Room::new().await;
    let source = format!("{TYPES}{KEEPER}");
    let n = room.next();
    let lock = pattern(&mut room.owner, room.space, &source, n).await;
    let n = room.next();
    let given = [
        ("team", Value::Ref(room.teams[0].1)),
        ("to", Value::Ref(room.chat.0.1)),
    ];
    let keeper = instance(&mut room.owner, room.space, &lock, n, &given).await;
    room.name(keeper, "add", "one").await;
    room.name(keeper, "send", "one").await;
    let texts = ["one", "Reds"];
    let chat = std::mem::replace(&mut room.chat, (keeper, lock));
    assert_eq!(room.page(&texts).await, [1, 1]);
    // The store of the space gets no new reference from a branch.
    let n = room.next();
    let branch = Some(fork_now(&mut room.owner, room.space, n).await);
    let n = room.next();
    let new = vec![("name", Argument::Text("two".into()))];
    let sent = send_on(&mut room.owner, keeper, "add", n, new, branch).await;
    let unsupported = ReasonClass::Unsupported(Unsupported::Branch);
    assert_eq!(sent, Some(unsupported));
    assert_eq!(room.page_on(branch, 1, &["one", "two"]).await, [1, 0]);
    room.open("one").await;
    assert_eq!(room.export("titles", &["Reds"]).await, [1]);
    // The chat needs nothing from the instance that handed the offer on.
    room.remove(keeper).await;
    room.chat = chat;
    let mut room = room.restart().await;
    assert_eq!(room.page(&texts).await, [1, 1]);
    room.open("one").await;
    assert_eq!(room.export("titles", &["Reds"]).await, [1]);
}

/// A reference that an instance binds equals the one that it stored before, since
/// both have the same content.
#[tokio::test]
async fn an_own_reference_equals_its_stored_copy() {
    let mut room = Room::new().await;
    let push =
        "s.entries.push({name,kind:Banner.bind({team:s.team}),form:Reply.bind({team:s.team})});";
    let compared = format!(
        "{push}
    const last = s.entries.at(-1);
    if (last!==undefined && s.entries.some(e=>e.name!==name && e.kind===last.kind)) last.name = \"again\";"
    );
    let keeper = changed(KEEPER, &[(push, &compared)]);
    let n = room.next();
    let lock = pattern(&mut room.owner, room.space, &format!("{TYPES}{keeper}"), n).await;
    let n = room.next();
    let team = [("team", Value::Ref(room.teams[0].1))];
    let keeper = instance(&mut room.owner, room.space, &lock, n, &team).await;
    room.name(keeper, "add", "one").await;
    room.name(keeper, "add", "two").await;
    room.chat = (keeper, lock);
    assert_eq!(room.page(&["one", "two", "again"]).await, [1, 0, 1]);
}

/// Holds one reference, or none. An event can bring a new one or leave it out.
const ONE: &str = r#"
type State = {to?:InstanceRef<{use:Verb<{kind?:Kind}>}>;team:InstanceRef<Team>;list:Default<{kind:Kind}[],[]>;note:Default<string,"no note">;latest?:Kind};
const Banner = pattern((s:PatternState<{team:InstanceRef<Team>}>)=>({title:s.team.name,[UI]:<b>{s.team}</b>}));
const use = handler<{kind?:Kind},State>(({kind},s)=>{s.latest = kind;});
const add = handler<{name:string},State>(({name},s)=>{
    if (name==="bind") s.list.push({kind:Banner.bind({team:s.team})});
    if (name==="direct") s.latest = Banner.bind({team:s.team});
    if (name==="copy") s.latest = s.list.at(-1)?.kind;
    if (name==="clear") s.latest = undefined;
    s.note = name;
});
const send = handler<{name:string},State>((_,{to,latest})=>{
    if (to===undefined) throw new Error("Missing receiver.");
    to.use({kind:latest});
});
export const Page = pattern((s:PatternState<State>)=>({
    use:use(s), add:add(s), send:send(s),
    [UI]:<div><p>{s.note}</p>{s.latest===undefined ? <i>nothing</i> : <s.latest/>}</div>
}));
"#;

/// An optional field stores a reference that the pattern bound itself and one that
/// an event brings, in an optional argument.
#[tokio::test]
async fn an_optional_field_stores_a_reference() {
    let mut room = Room::new().await;
    let n = room.next();
    let lock = pattern(&mut room.owner, room.space, &format!("{TYPES}{ONE}"), n).await;
    let [reds, blues] = room.teams;
    let n = room.next();
    let team = [("team", Value::Ref(blues.1))];
    let to = instance(&mut room.owner, room.space, &lock, n, &team).await;
    let n = room.next();
    let bindings = [("team", Value::Ref(reds.1)), ("to", Value::Ref(to.1))];
    let from = instance(&mut room.owner, room.space, &lock, n, &bindings).await;
    let (stored, empty) = ([1, 0], [0, 1]);
    let texts = ["Reds", "nothing"];

    room.chat = (from, lock.clone());
    room.name(from, "add", "direct").await;
    assert_eq!(room.page(&texts).await, stored);
    room.name(from, "add", "clear").await;
    assert_eq!(room.page(&texts).await, empty);
    room.name(from, "add", "bind").await;
    assert_eq!(room.page(&texts).await, empty);
    room.name(from, "add", "copy").await;
    assert_eq!(room.page(&texts).await, stored);
    // An event that writes another field keeps the reference.
    room.name(from, "add", "other").await;
    assert_eq!(room.page(&["other", "Reds"]).await, [1, 1]);

    // The same event a second time changes nothing.
    let n = room.next();
    for _ in 0..2 {
        let name = vec![("name", Argument::Text("again".into()))];
        call(&mut room.owner, from, "send", n, name).await;
    }
    room.chat = (to, lock.clone());
    let mut room = room.restart().await;
    assert_eq!(room.page(&texts).await, stored);
    // The receiver gets no reference if the sender has none, and then one again.
    for (name, shown) in [("clear", empty), ("copy", stored)] {
        room.name(from, "add", name).await;
        room.name(from, "send", name).await;
        assert_eq!(room.page(&texts).await, shown, "{name}");
    }
}

/// An instance cannot store a reference that it reads from another instance. The
/// number of that reference must not give it a pattern of its own.
#[tokio::test]
async fn a_reference_read_from_another_instance_is_not_taken_for_an_own_one() {
    let mut room = Room::new().await;
    let chat = changed(CHAT, &[("names:s", "kind:s.entries.at(0)?.kind,names:s")]);
    let n = room.next();
    let lock = pattern(&mut room.owner, room.space, &format!("{TYPES}{chat}"), n).await;
    let n = room.next();
    room.chat = (
        instance(&mut room.owner, room.space, &lock, n, &[]).await,
        lock,
    );
    let installer = room.installer(room.teams).await;
    room.offer(installer, "one", false).await;
    let source = format!(
        r#"{TYPES}
type State = {{team:InstanceRef<Team>;from:InstanceRef<{{kind?:Kind}}>;entries:Default<{{name:string;kind:Kind}}[],[]>}};
const Own = pattern((s:PatternState<{{team:InstanceRef<Team>}}>)=>({{title:s.team.name,[UI]:<b>Own {{s.team}}</b>}}));
const add = handler<{{name:string}},State>(({{name}},s)=>{{s.entries.push({{name,kind:Own.bind({{team:s.team}})}});}});
const open = handler<{{name:string}},State>(({{name}},s)=>{{
    const kind = s.from.kind;
    if (kind===undefined) throw new Error("Missing offer.");
    s.entries.push({{name,kind}});
}});
export const Page = pattern((s:PatternState<State>)=>({{add:add(s),open:open(s),[UI]:<ul>{{s.entries.map(e=><li>{{e.name}}<e.kind/></li>)}}</ul>}}));
"#
    );
    let n = room.next();
    let lock = pattern(&mut room.owner, room.space, &source, n).await;
    let n = room.next();
    let given = [
        ("team", Value::Ref(room.teams[0].1)),
        ("from", Value::Ref(room.chat.0.1)),
    ];
    let taker = instance(&mut room.owner, room.space, &lock, n, &given).await;
    room.chat = (taker, lock);
    assert_eq!(room.try_open("taken").await, Some(ReasonClass::Invalid));
    room.name(taker, "add", "own").await;
    assert_eq!(room.page(&["taken", "own", "Own "]).await, [0, 1, 1]);
}

/// A branch has the offers that the chat had when the branch was made.
#[tokio::test]
async fn a_branch_shows_the_offers_of_its_chat() {
    let mut room = Room::new().await;
    let [reds, blues] = room.teams;
    let installer = room.installer([reds, blues]).await;
    room.offer(installer, "one", false).await;
    room.offer(installer, "two", true).await;
    let n = room.next();
    let branch = Some(fork_now(&mut room.owner, room.space, n).await);
    let texts = ["one", "two", "Reds", "Blues"];
    assert_eq!(room.page_on(branch, 1, &texts).await, [1; 4]);
    // The call reaches the chat on the branch. It already has the Reds'
    // offer, so it keeps the first name and stores no new reference.
    let n = room.next();
    let new = vec![
        ("name", Argument::Text("three".into())),
        ("other", Argument::Bool(false)),
    ];
    let sent = send_on(&mut room.owner, installer, "install", n, new, branch).await;
    assert_eq!(sent, None);
    assert_eq!(room.page_on(branch, 1, &["one", "three"]).await, [1, 0]);
    // What happens in the space afterwards does not change the branch.
    room.rename(room.chat.0, "one", "first").await;
    room.remove(blues).await;
    let source = format!("{TYPES}{TEAM}").replace("<p>{s.name}", "<p>Team {s.name}");
    let n = room.next();
    let saved = upgrade(&mut room.owner, room.space, &source, &room.team, n, 1).await;
    assert!(matches!(saved, SaveResult::Accepted { .. }), "{saved:?}");
    let texts = ["one", "first", "Reds", "Blues", "Team "];
    assert_eq!(room.page(&texts).await, [0, 1, 1, 0, 1]);
    assert_eq!(room.page_on(branch, 1, &texts).await, [1, 0, 1, 1, 0]);
    // A source that is saved on the branch changes its offers there only.
    let source = format!("{TYPES}{INSTALLER}").replace("<b>{s.team}", "<b>From {s.team}");
    let (n, lock) = (room.next(), &room.installer);
    let saved = upgrade_on(&mut room.owner, room.space, &source, lock, n, 1, branch).await;
    assert!(matches!(saved, SaveResult::Accepted { .. }), "{saved:?}");
    // Both offers use one template, and a page gets its fixed text once.
    let texts = ["one", "Reds", "Blues", "From "];
    assert_eq!(room.page_on(branch, 1, &texts).await, [1; 4]);
    assert_eq!(room.page(&["first", "Reds", "From "]).await, [1, 1, 0]);
}

/// A branch retains both offers across a restart after the space removes
/// one entry, the chat, and the installer.
#[tokio::test]
async fn a_branch_keeps_an_offer_that_the_space_removes() {
    const DROP: &str = r#"
const drop = handler<{name:string},State>(({name},s)=>{
    const entry = s.entries.find(e=>e.name===name);
    if (entry!==undefined) s.entries.remove(entry);
});
export const Page"#;
    let mut room = Room::new().await;
    let edits = [
        ("\nexport const Page", DROP),
        ("open:open(s),", "open:open(s), drop:drop(s),"),
    ];
    let source = format!("{TYPES}{}", changed(CHAT, &edits));
    let n = room.next();
    let lock = pattern(&mut room.owner, room.space, &source, n).await;
    let n = room.next();
    let app = instance(&mut room.owner, room.space, &lock, n, &[]).await;
    room.chat = (app, lock);
    let installer = room.installer(room.teams).await;
    room.offer(installer, "one", false).await;
    room.offer(installer, "two", true).await;
    let n = room.next();
    let branch = Some(fork_now(&mut room.owner, room.space, n).await);
    let texts = ["one", "two", "Reds", "Blues"];
    room.name(app, "drop", "one").await;
    assert_eq!(room.page(&texts).await, [0, 1, 0, 1]);
    assert_eq!(room.page_on(branch, 1, &texts).await, [1; 4]);
    room.remove(app).await;
    room.remove(installer).await;
    assert_eq!(room.page_on(branch, 1, &texts).await, [1; 4]);
    let room = room.restart().await;
    assert_eq!(room.page_on(branch, 1, &texts).await, [1; 4]);
}

/// An event on a branch keeps the references of its row, also when the branch is
/// merged.
#[tokio::test]
async fn an_event_on_a_branch_keeps_the_offer() {
    let mut room = Room::new().await;
    let installer = room.installer(room.teams).await;
    room.offer(installer, "one", false).await;
    let n = room.next();
    let branch = fork_now(&mut room.owner, room.space, n).await;
    let n = room.next();
    let names = vec![
        ("from", Argument::Text("one".into())),
        ("to", Argument::Text("first".into())),
    ];
    let app = room.chat.0;
    let sent = send_on(&mut room.owner, app, "rename", n, names, Some(branch)).await;
    assert_eq!(sent, None);
    let texts = ["one", "first", "Reds"];
    assert_eq!(room.page_on(Some(branch), 1, &texts).await, [0, 1, 1]);
    assert_eq!(room.page(&texts).await, [1, 0, 1]);
    let n = room.next();
    let merge = one(branch.to_le_bytes());
    let merge = event(room.space, n, SpaceVerbId::Merge, merge, None);
    let merged = invoke(&mut room.owner, merge).await;
    assert_merge(result(&merged), &[None]);
    assert_eq!(room.page(&texts).await, [0, 1, 1]);
    room.open("first").await;
    assert_eq!(room.export("titles", &["Reds"]).await, [1]);
}

/// An offer needs nothing from the instance that supplied it.
#[tokio::test]
async fn an_offer_stays_when_its_installer_is_removed() {
    let mut room = Room::new().await;
    let [reds, blues] = room.teams;
    let first = room.installer([reds, blues]).await;
    room.offer(first, "one", false).await;
    room.remove(first).await;
    assert_eq!(room.page(&["one", "Reds"]).await, [1, 1]);
    room.open("one").await;
    assert_eq!(room.export("titles", &["Reds"]).await, [1]);
    // Another installer of the same pattern gives the same offers.
    let second = room.installer([blues, reds]).await;
    room.offer(second, "again", true).await;
    room.offer(second, "two", false).await;
    let texts = ["one", "again", "two", "Reds", "Blues"];
    assert_eq!(room.page(&texts).await, [1, 0, 1, 1, 1]);
}

/// The declaration, the call of `bind` and the numbers of a contract each have the
/// two teams in another order.
#[tokio::test]
async fn an_offer_with_two_teams_keeps_them_apart() {
    let mut room = Room::new().await;
    let [reds, blues] = room.teams;
    let inputs = "team:InstanceRef<Team>";
    let both = "home:InstanceRef<Team>;away:InstanceRef<Team>";
    let source = changed(
        &format!("{TYPES}{INSTALLER}"),
        &[
            (&format!("{{{inputs}}}"), &format!("{{{both}}}")),
            (&format!("{{{inputs};done"), &format!("{{{both};done")),
            (
                "title:s.team.name,[UI]:<b>{s.team}",
                "title:s.home.name,[UI]:<b>{s.home}",
            ),
            (
                "title:s.team.name,[UI]:<i>{s.team}",
                "title:s.home.name+\" against \"+s.away.name,[UI]:<i>{s.home}",
            ),
            (
                "const team = other ? second : first;",
                "const home = other ? second : first; const away = other ? first : second;",
            ),
            ("Banner.bind({team})", "Banner.bind({away,home})"),
            ("Reply.bind({team})", "Reply.bind({away,home})"),
        ],
    );
    room.installers(&source).await;
    let installer = room.installer([reds, blues]).await;
    room.offer(installer, "one", false).await;
    assert_eq!(room.page(&["one", "Reds", "Blues"]).await, [1, 1, 0]);
    room.open("one").await;
    let titles = ["Reds against Blues", "Blues against Reds"];
    assert_eq!(room.export("titles", &titles).await, [1, 0]);
    room.offer(installer, "two", true).await;
    assert_eq!(room.page(&["two", "Reds", "Blues"]).await, [1, 1, 1]);
    room.open("two").await;
    assert_eq!(room.export("titles", &titles).await, [1, 1]);
}

/// An offer gives each reader only what they may read of a bound team, also after
/// its installer is removed.
#[tokio::test]
async fn an_offer_hides_the_private_name_of_its_team() {
    hides_a_private_name(INSTALLER).await;
}

#[tokio::test]
async fn an_offer_that_reads_a_private_name_hides_it() {
    hides_a_private_name(&changed(INSTALLER, &[("<b>{s.team}", "<b>{s.team.name}")])).await;
}

/// The types with one for what only the first person may read.
fn private_types() -> String {
    let owner = format!(
        "type Owner = readonly [{{type:\"https://commonfabric.org/cfc/atom/User\";subject:\"{}\"}}];\n",
        did(&id(1))
    );
    TYPES.replace("type Verb}", "type Verb,type Confidential}") + &owner
}

const TABLE: &str = r#"
import {handler,pattern,UI,type Default,type InstanceRef,type JSX,type PatternRef,type PatternState,type Verb} from "@commonfabric/pattern-language";
type Named = {name:string};
type Label = PatternRef<{who:InstanceRef<Named>},{title:string}>;
"#;

/// Has a card for each row, and gives it to a label of another source.
const TABLE_PAGE: &str = r#"
const Card = pattern((s:PatternState<{name:string}>)=>({name:s.name,[UI]:<p>{s.name}</p>}));
type State = {rows:Default<{who:InstanceRef<Named>;label:Label}[],[]>;labels:Default<{label:Label}[],[]>};
const fill = handler<{name:string},State>(({name},s)=>{
    const first = s.labels[0];
    if (first===undefined) throw new Error("Missing label.");
    const who:InstanceRef<Named> = Card({name});
    s.rows.push({who,label:first.label});
});
const use = handler<{label:Label},State>(({label},s)=>{s.labels.push({label});});
export const Page = pattern((s:PatternState<State>)=>({
    fill:fill(s), use:use(s), [UI]:<ul>{s.rows.map(r=><r.label who={r.who}/>)}</ul>
}));
"#;

const TABLE_LABEL: &str = r#"
type State = {table:InstanceRef<{use:Verb<{label:Label}>}>};
const Here = pattern((s:PatternState<{who:InstanceRef<Named>}>)=>({title:s.who.name,[UI]:<b>{s.who.name+" is here"}</b>}));
const offer = handler<void,State>((_,s)=>{s.table.use({label:Here.bind({})});});
export const Page = pattern((s:PatternState<State>)=>({offer:offer(s)}));
"#;

/// Each row gives a part of another source an instance that the page does not read.
/// The page keeps what it read only for a limited number of them.
#[tokio::test]
async fn each_row_shows_a_field_of_its_own_instance() {
    let mut room = Room::new().await;
    let n = room.next();
    let source = format!("{TABLE}{TABLE_PAGE}");
    let lock = pattern(&mut room.owner, room.space, &source, n).await;
    let n = room.next();
    let table = instance(&mut room.owner, room.space, &lock, n, &[]).await;
    let n = room.next();
    let source = format!("{TABLE}{TABLE_LABEL}");
    let label = pattern(&mut room.owner, room.space, &source, n).await;
    let n = room.next();
    let bound = [("table", Value::Ref(table.1))];
    let label = instance(&mut room.owner, room.space, &label, n, &bound).await;
    let n = room.next();
    call(&mut room.owner, label, "offer", n, vec![]).await;
    let names: Vec<_> = (100..140).map(|n| format!("Card {n}")).collect();
    for name in &names {
        let n = room.next();
        let name = vec![("name", Argument::Text(name.as_str().into()))];
        call(&mut room.owner, table, "fill", n, name).await;
    }
    let (_, render) = Tab::open(&room.server, "the table", table, &lock).await;
    for name in &names {
        assert_eq!(times(&render, &format!("{name} is here")), 1, "{name}");
    }
}

/// A person who may not read which pattern was offered gets no page that shows it,
/// as with any other private value. The names of the offers stay readable.
#[tokio::test]
async fn a_private_offer_is_painted_only_for_its_reader() {
    let mut room = Room::new().await;
    room.admit_reader().await;
    let chat = changed(
        CHAT,
        &[
            (
                "kind:Kind;form:Form;used",
                "kind:Confidential<Kind,Owner>;form:Form;used",
            ),
            // Whether an offer is stored must not depend on the private ones.
            (
                r#"if (name==="copy" || !s.entries.some(e=>e.kind===kind)) "#,
                "",
            ),
        ],
    );
    let source = private_types() + &chat;
    let n = room.next();
    let lock = pattern(&mut room.owner, room.space, &source, n).await;
    let n = room.next();
    let app = instance(&mut room.owner, room.space, &lock, n, &[]).await;
    room.chat = (app, lock);
    let installer = room.installer(room.teams).await;
    room.offer(installer, "one", false).await;
    let texts = ["one", "Reds"];
    assert_eq!(room.page(&texts).await, [1, 1]);
    let (app, lock) = &room.chat;
    let mut reader = room.server.connect(2).await;
    let page = subscription(app.0, app.1, lock.views.active["entry#Page.[UI]"]);
    let page = open_view(&mut reader, page).await;
    let ServerMessage::Refusal(page) = page else {
        panic!("{page:?}")
    };
    // The page shows a private value without a guard, so it is unavailable.
    assert_eq!(page.reason, Refusal::NotFound);
    let names = lock.views.active["entry#Page.names"];
    let names = rows(&mut reader, *app, names, None).await;
    assert_eq!(texts.map(|text| times(&names, text)), [1, 0]);
}

/// Offers one team whose name only its owner may read, and one with a public name.
async fn hides_a_private_name(installer: &str) {
    let mut room = Room::new().await;
    room.installers(&format!("{TYPES}{installer}")).await;
    let [_, blues] = room.teams;
    room.admit_reader().await;
    let types = private_types();
    let team = changed(
        TEAM,
        &[(
            "{name:string}>)",
            "{name:Confidential<string,Owner>}>):{name:Confidential<string,Owner>;[UI]:JSX.Element}",
        )],
    );
    let n = room.next();
    let team = pattern(&mut room.owner, room.space, &format!("{types}{team}"), n).await;
    let n = room.next();
    let name = [("name", Value::text(&"Greens".into()))];
    let greens = instance(&mut room.owner, room.space, &team, n, &name).await;
    let installer = room.installer([greens, blues]).await;
    room.offer(installer, "one", false).await;
    room.offer(installer, "two", true).await;
    let texts = ["one", "two", "Greens", "Blues"];
    for removed in [false, true] {
        if removed {
            room.remove(installer).await;
        }
        assert_eq!(room.page(&texts).await, [1; 4], "{removed}");
        assert_eq!(room.page_of(2, &texts).await, [1, 1, 0, 1], "{removed}");
    }
}

/// A chat whose own source has the patterns that a second instance of it offers.
struct OwnOffer {
    room: Room,
    source: String,
    lock: PlanLock,
    sender: Space,
}

impl OwnOffer {
    async fn new() -> Self {
        Self::of(CHAT).await
    }

    async fn of(chat: &str) -> Self {
        let mut room = Room::new().await;
        let source = changed(
            &format!("{TYPES}{chat}"),
            &[
                (
                    "type State = {",
                    &format!(
                        "{OWN_OFFERS}type State = {{team:InstanceRef<Team>;to?:InstanceRef<{{install:Verb<Offered>}}>;"
                    ),
                ),
                (
                    "export const Page = pattern((s:PatternState<State>)=>({",
                    OWN_VERB,
                ),
            ],
        );
        let n = room.next();
        let lock = pattern(&mut room.owner, room.space, &source, n).await;
        let n = room.next();
        let team = ("team", Value::Ref(room.teams[0].1));
        let given = std::slice::from_ref(&team);
        let app = instance(&mut room.owner, room.space, &lock, n, given).await;
        room.chat = (app, lock.clone());
        let n = room.next();
        let given = [team, ("to", Value::Ref(app.1))];
        let sender = instance(&mut room.owner, room.space, &lock, n, &given).await;
        let n = room.next();
        let name = vec![("name", Argument::Text("one".into()))];
        call(&mut room.owner, sender, "send", n, name).await;
        assert_eq!(room.page(&["one", "Team ", "Reds"]).await, [1, 0, 1]);
        Self {
            room,
            source,
            lock,
            sender,
        }
    }

    async fn save(&mut self, source: &str) {
        let mut lock = (self.lock.clone(), 1);
        assert!(self.room.save(source, &mut lock).await);
        self.lock = lock.0;
    }
}

/// An offer from before an update gives the pattern of the version that the space
/// runs (DATA-78).
#[tokio::test]
async fn an_offer_gives_the_version_that_the_space_runs() {
    let mut own = OwnOffer::new().await;
    // A page of another source is open meanwhile, and the supplier is gone.
    let room = &mut own.room;
    let n = room.next();
    let host = pattern(&mut room.owner, room.space, &format!("{TYPES}{HOST}"), n).await;
    let n = room.next();
    let chats = ["left", "right"].map(|name| (name, Value::Ref(room.chat.0.1)));
    let page = instance(&mut room.owner, room.space, &host, n, &chats).await;
    let (mut tab, render) = Tab::open(&room.server, "both chats", page, &host).await;
    assert_eq!(times(&render, "Reds"), 2);
    room.remove(own.sender).await;
    let next = changed(
        &own.source,
        &[
            ("<b>{s.team}</b>", "<b>Team {s.team}</b>"),
            (
                "title:s.team.name,[UI]:<i>",
                "title:\"The \"+s.team.name,[UI]:<i>",
            ),
        ],
    );
    own.save(&next).await;
    tab.follow("both chats", vec!["Team "]).await;
    let room = &mut own.room;
    assert_eq!(room.page(&["one", "Team ", "Reds"]).await, [1; 3]);
    room.open("one").await;
    assert_eq!(room.export("titles", &["The Reds"]).await, [1]);
}

/// A save can remove a pattern that is on offer. The entry stays, without the
/// pattern (DATA-78).
#[tokio::test]
async fn an_offer_of_a_pattern_that_the_source_no_longer_has_gives_nothing() {
    let mut own = OwnOffer::new().await;
    let without = changed(&own.source, &[(OWN_OFFERS, NO_OFFERS)]);
    own.save(&without).await;
    assert_eq!(own.room.page(&["one", "Reds"]).await, [1, 0]);
    assert_eq!(own.room.try_open("one").await, Some(ReasonClass::Policy));
}

/// Two patterns that have only a view, a list that keeps chosen ones, and the
/// instances that are made of these.
const FIXED: &str = r#"
import {handler,pattern,UI,type Default,type InstanceRef,type JSX,type PatternRef,type PatternState} from "@commonfabric/pattern-language";
type Drawn = {[UI]:JSX.Element};
type Fixed = PatternRef<{},Drawn>;
type State = {kinds:Default<{name:string;kind:Fixed}[],[]>;made:Default<{name:string;use:InstanceRef<Drawn>}[],[]>};
const Rule = pattern((_:PatternState<{}>)=>({[UI]:<i>a rule</i>}));
const Help = pattern((_:PatternState<{}>)=>({[UI]:<b>some help</b>}));
const rule = handler<void,State>((_,s)=>{s.kinds.push({name:"first",kind:Rule.bind({})});});
const help = handler<void,State>((_,s)=>{s.kinds.push({name:"second",kind:Help.bind({})});});
const drop = handler<void,State>((_,s)=>{
    const last = s.kinds[1];
    if (last===undefined) throw new Error("Missing kind.");
    s.kinds.remove(last);
});
const make = handler<void,State>((_,s)=>{
    const chosen = s.kinds[0];
    if (chosen===undefined) throw new Error("Missing kind.");
    s.made.push({name:"chosen",use:chosen.kind({})});
    s.kinds.remove(chosen);
});
const direct = handler<void,State>((_,s)=>{
    const earlier = s.made[0];
    if (earlier===undefined) throw new Error("Missing instance.");
    s.made.remove(earlier);
    const use:InstanceRef<Drawn> = Rule({});
    s.made.push({name:"direct",use});
});
export const Page = pattern((s:PatternState<State>)=>({
    rule:rule(s), help:help(s), drop:drop(s), make:make(s), direct:direct(s),
    [UI]:<main>{s.kinds.map(k=><p>{k.name}<k.kind/></p>)}<hr/>{s.made.map(m=><p>{m.name}{m.use}</p>)}</main>
}));
"#;

/// A chosen pattern can have no input, no verb and no field. Its place shows it,
/// also after the source was saved again (DATA-78), and a handler can make an
/// instance of it. A page names a fixed text once, however many places show it, so
/// each text here has one place.
#[tokio::test]
async fn a_chosen_pattern_that_has_only_a_view_is_shown() {
    let mut room = Room::new().await;
    let n = room.next();
    let lock = pattern(&mut room.owner, room.space, FIXED, n).await;
    let n = room.next();
    let app = instance(&mut room.owner, room.space, &lock, n, &[]).await;
    room.chat = (app, lock.clone());
    let (mut tab, _) = Tab::open(&room.server, "the kinds", app, &lock).await;
    for (verb, shown) in [("rule", "a rule"), ("help", "some help")] {
        let n = room.next();
        call(&mut room.owner, app, verb, n, vec![]).await;
        tab.follow("the kinds", vec![shown]).await;
    }
    let texts = ["first", "second", "a rule", "some help", "more help"];
    assert_eq!(room.page(&texts).await, [1, 1, 1, 1, 0]);

    // The pattern gets a field, and then has none again.
    let mut saved = (lock, 1);
    let field = changed(
        FIXED,
        &[(
            "(_:PatternState<{}>)=>({[UI]:<b>some help</b>})",
            "(s:PatternState<{text:Default<string,\"more help\">}>)=>({[UI]:<b>{s.text}</b>})",
        )],
    );
    assert!(room.save(&field, &mut saved).await);
    assert_eq!(room.page(&texts).await, [1, 1, 1, 0, 1]);
    // Another one is chosen while the pattern has the field.
    for (verb, shown) in [("drop", [1, 0, 1, 0, 0]), ("help", [1, 1, 1, 0, 1])] {
        let n = room.next();
        call(&mut room.owner, app, verb, n, vec![]).await;
        assert_eq!(room.page(&texts).await, shown, "{verb}");
    }
    assert!(
        room.save_without(
            FIXED,
            &mut saved,
            &["entry#Help.text", "entry#Help/PerSpace"]
        )
        .await
    );
    assert_eq!(room.page(&texts).await, [1, 1, 1, 1, 0]);

    // The source can also stop having it. Only its place is empty then.
    let less = changed(
        FIXED,
        &[
            (
                "const Help = pattern((_:PatternState<{}>)=>({[UI]:<b>some help</b>}));\n",
                "",
            ),
            ("Help.bind", "Rule.bind"),
        ],
    );
    assert!(room.save_without(&less, &mut saved, &["entry#Help"]).await);
    assert_eq!(room.page(&texts).await, [1, 1, 1, 0, 0]);

    // Each handler also takes the earlier place of the text away.
    let texts = ["first", "chosen", "direct", "a rule"];
    for (verb, shown) in [("make", [0, 1, 0, 1]), ("direct", [0, 0, 1, 1])] {
        let n = room.next();
        call(&mut room.owner, app, verb, n, vec![]).await;
        assert_eq!(room.page(&texts).await, shown, "{verb}");
    }
}

/// Keeps patterns that a handler chose and instances that it made, and shows the
/// answer of a model. So the directory serves it, also as the root of its space.
const ASKING: &str = r#"
import {generateText,handler,pattern,UI,type Default,type InstanceRef,type JSX,type PatternRef,type PatternState,type PerSession} from "@commonfabric/pattern-language";
type Titled = {title:string;[UI]:JSX.Element};
type Kind = PatternRef<{},Titled>;
type State = {kinds:Default<{kind:Kind}[],[]>;made:Default<{use:InstanceRef<Titled>}[],[]>};
const Rule = pattern((s:PatternState<{text:Default<string,"a rule">}>)=>({title:s.text,[UI]:<i>{s.text}</i>}));
const Help = pattern((s:PatternState<{text:Default<string,"some help">}>)=>({title:s.text,[UI]:<b>{s.text}</b>}));
PART
const rule = handler<void,State>((_,s)=>{s.kinds.push({kind:Rule.bind({})});});
const help = handler<void,State>((_,s)=>{s.kinds.push({kind:Help.bind({})});});
const makeRule = handler<void,State>((_,s)=>{const use:InstanceRef<Titled> = Rule({});s.made.push({use});});
const makeHelp = handler<void,State>((_,s)=>{const use:InstanceRef<Titled> = Help({});s.made.push({use});});
export const Page = pattern((s:PatternState<State>)=>({
    rule:rule(s), help:help(s), makeRule:makeRule(s), makeHelp:makeHelp(s),
    [UI]:<main><h1>{generateText({prompt:""}).result ?? "idle"}</h1>PLACE</main>
}));
"#;

/// The page and a part of it can each show a chosen pattern, an instance, or a
/// field of an instance.
#[tokio::test]
async fn a_page_that_asks_a_model_shows_chosen_patterns_and_made_instances() {
    // A pattern that the page does not use would be a second entry of the source.
    let card = "const Card = pattern((s:PatternState<{kind:Kind}>)=>({[UI]:<p><s.kind/></p>}));";
    let line = "const Line = pattern((s:PatternState<{use:InstanceRef<Titled>}>)=>({[UI]:<p>{s.use.title}</p>}));";
    let side = "const Side = pattern((s:PatternState<{text:PerSession<Default<string,\"beside\">>}>)=>({[UI]:<span>{s.text}</span>}));";
    let cases = [
        ("{s.kinds.map(k=><p><k.kind/></p>)}", "help"),
        ("<Side/>{s.kinds.map(k=><p><k.kind/></p>)}", "help"),
        ("{s.kinds.map(k=><Card kind={k.kind}/>)}", "help"),
        ("{s.made.map(m=><p>{m.use}</p>)}", "makeHelp"),
        ("{s.made.map(m=><p>{m.use.title}</p>)}", "makeHelp"),
        ("{s.made.map(m=><Line use={m.use}/>)}", "makeHelp"),
    ];
    let mut failed = vec![];
    for (place, more) in cases {
        for rooted in [false, true] {
            // The tab stays on its thread.
            let local = tokio::task::LocalSet::new();
            let run = local.spawn_local(async move {
                let dir = tempfile::tempdir().unwrap();
                let server = Server::start(dir.path(), 99).await;
                let parts = [("<Side", side), ("<Card", card), ("<Line", line)];
                let part = parts.iter().find(|(name, _)| place.contains(name));
                let source = ASKING
                    .replace("PLACE", place)
                    .replace("PART", part.map_or("", |(_, source)| source));
                let modules = [("main.tsx", source.as_str())];
                let none = |_: &PlanLock| Default::default();
                let (made, lock, space) =
                    install_instance(&server, 10, "main.tsx", &modules, none, rooted).await;
                let Value::Bytes(app) = result(&made) else {
                    panic!("{made:?}")
                };
                let app = (space.0, app.as_slice().try_into().unwrap());
                let mut owner = server.connect(1).await;
                // Each page has one of the two lists and not the other one.
                call(&mut owner, app, "rule", 20, vec![]).await;
                call(&mut owner, app, "makeRule", 21, vec![]).await;
                let (mut tab, render) = Tab::open(&server, "the page", app, &lock).await;
                assert_eq!(times(&render, "a rule"), 1);
                call(&mut owner, app, more, 22, vec![]).await;
                tab.follow("the page", vec!["some help"]).await;
                let (_, render) = Tab::open(&server, "the page", app, &lock).await;
                let shown = ["a rule", "some help"].map(|text| times(&render, text));
                assert_eq!(shown, [1, 1]);
                let beside = usize::from(place.contains("<Side"));
                assert_eq!(times(&render, "beside"), beside);
            });
            if local.run_until(run).await.is_err() {
                failed.push((place, rooted));
            }
        }
    }
    assert!(failed.is_empty(), "(place, root): {failed:?}");
}

/// The verb `install`, which takes references to patterns, links the two.
#[tokio::test]
async fn linked_patterns_can_be_saved_again() {
    let mut room = Room::new().await;
    let installer = room.installer(room.teams).await;
    room.offer(installer, "one", false).await;
    let [chat, offers] = [CHAT, INSTALLER].map(|text| format!("{TYPES}{text}"));
    let mut chat_lock = (room.chat.1.clone(), 1);
    let mut offers_lock = (room.installer.clone(), 1);
    assert!(room.save(&chat, &mut chat_lock).await);
    assert!(room.save(&offers, &mut offers_lock).await);
    assert_eq!(room.page(&["one", "Reds"]).await, [1, 1]);
    let chat = changed(&chat, &[("<li>{e.name}", "<li>{e.name+\".\"}")]);
    // The offered patterns can also give more than the chat asks for.
    let more: &[_] = &[
        ("{title:string}", "{title:string;more:string}"),
        (
            "title:s.team.name,[UI]:<b>",
            "title:s.team.name,more:\"\",[UI]:<b>Team ",
        ),
        (
            "title:s.team.name,[UI]:<i>",
            "title:\"The \"+s.team.name,more:\"\",[UI]:<i>",
        ),
    ];
    assert!(room.save(&chat, &mut chat_lock).await);
    let first = offers.clone();
    let offers = changed(&offers, more);
    assert!(room.save(&offers, &mut offers_lock).await);
    // An offer from before gives the version that the space runs (DATA-78).
    assert_eq!(room.page(&["one.", "Team ", "Reds"]).await, [1; 3]);
    room.open("one").await;
    assert_eq!(room.export("titles", &["The Reds"]).await, [1]);
    room.offer(installer, "two", true).await;
    // The page has the text of the banner once, for all entries.
    let texts = ["one.", "two.", "Team ", "Reds", "Blues"];
    assert_eq!(room.page(&texts).await, [1; 5]);
    // The chat can ask for all that the other source gives. That source then has
    // to give it until the chat asks for less again. The open form has a verb of
    // the chat for a row that refers to the offered patterns.
    let asks = changed(&chat, &more[..1]);
    assert!(room.save(&asks, &mut chat_lock).await);
    assert!(!room.save(&first, &mut offers_lock).await);
    assert_eq!(room.page(&texts).await, [1; 5]);
    assert!(room.save(&chat, &mut chat_lock).await);
    assert!(room.save(&first, &mut offers_lock).await);
    assert_eq!(room.page(&texts).await, [1, 1, 0, 1, 1]);
}

/// The offered form requires a note as well as the callback.
fn installer_requiring_a_note() -> String {
    changed(
        &format!("{TYPES}{INSTALLER}"),
        &[
            (
                "PatternRef<{done:Verb<void>}",
                "PatternRef<{done:Verb<void>;note:string}",
            ),
            ("done:Verb<void>}>)", "done:Verb<void>;note:string}>)"),
        ],
    )
}

#[tokio::test]
async fn a_save_with_another_contract_for_an_offer_is_refused() {
    let mut room = Room::new().await;
    let installer = room.installer(room.teams).await;
    room.offer(installer, "one", false).await;
    let chat = format!("{TYPES}{CHAT}");
    // The chat asks for a value that the offered patterns do not give.
    let asks = changed(&chat, &[("{title:string}", "{title:string;more:string}")]);
    let mut lock = (room.chat.1.clone(), 1);
    assert!(!room.save(&asks, &mut lock).await);
    // The offered form needs an input that the chat does not give.
    let needs = installer_requiring_a_note();
    let mut lock = (room.installer.clone(), 1);
    assert!(!room.save(&needs, &mut lock).await);
    assert_eq!(room.page(&["one", "Reds"]).await, [1, 1]);
    // The link of a removed instance does not hold the two sources together.
    room.remove(installer).await;
    assert!(room.save(&needs, &mut lock).await);
    assert_eq!(room.page(&["one", "Reds"]).await, [1, 1]);
}

/// An opened form is an instance of Reply. It still has to move with the
/// save after the installer is gone, and has no value for the note (LIFE-15).
#[tokio::test]
async fn an_open_form_still_needs_its_inputs_after_the_installer_is_removed() {
    let mut room = Room::new().await;
    let installer = room.installer(room.teams).await;
    room.offer(installer, "one", false).await;
    room.open("one").await;
    room.remove(installer).await;
    let mut lock = (room.installer.clone(), 1);
    assert!(!room.save(&installer_requiring_a_note(), &mut lock).await);
    assert_eq!(room.page(&["one", "Reds"]).await, [1, 1]);
    assert_eq!(room.export("titles", &["Reds"]).await, [1]);
}

/// The source can also leave out the input that the chat was bound to, and its
/// patterns.
#[tokio::test]
async fn an_offer_stays_when_its_source_has_no_patterns() {
    let mut room = Room::new().await;
    let installer = room.installer(room.teams).await;
    room.offer(installer, "one", false).await;
    room.remove(installer).await;
    let without = format!("{TYPES}{NO_CHAT}");
    let mut lock = (room.installer.clone(), 1);
    assert!(room.save(&without, &mut lock).await);
    assert_eq!(room.page(&["one", "Reds"]).await, [1, 0]);
    // The binding of the removed instance stops no later save of the two sources.
    let without = changed(
        &without,
        &[(
            "second:InstanceRef<Team>}",
            "second:InstanceRef<Team>;more?:string}",
        )],
    );
    assert!(room.save(&without, &mut lock).await);
    let chat = changed(
        &format!("{TYPES}{CHAT}"),
        &[("<li>{e.name}", "<li>{e.name+\".\"}")],
    );
    let mut lock = (room.chat.1.clone(), 1);
    assert!(room.save(&chat, &mut lock).await);
    assert_eq!(room.page(&["one."]).await, [1]);
}

/// A page can stop asking for an instance that was removed.
#[tokio::test]
async fn a_page_can_leave_out_the_input_of_a_removed_instance() {
    let mut room = Room::new().await;
    let n = room.next();
    let host = pattern(&mut room.owner, room.space, &format!("{TYPES}{HOST}"), n).await;
    let [left, right] = room.teams;
    let n = room.next();
    let bound = [("left", Value::Ref(left.1)), ("right", Value::Ref(right.1))];
    let page = instance(&mut room.owner, room.space, &host, n, &bound).await;
    room.remove(right).await;
    let one = changed(
        &format!("{TYPES}{HOST}"),
        &[
            (";right:InstanceRef<{[UI]:JSX.Element}>", ""),
            ("{s.right}", ""),
        ],
    );
    let mut lock = (host, 1);
    assert!(room.save(&one, &mut lock).await);
    for restarted in [false, true] {
        if restarted {
            room = room.restart().await;
        }
        let (_, render) = Tab::open(&room.server, "one team", page, &lock.0).await;
        assert_eq!(times(&render, "Reds"), 1);
    }
    let again = changed(&one, &[("<div>", "<div>Only ")]);
    assert!(room.save(&again, &mut lock).await);
    let (_, render) = Tab::open(&room.server, "one team", page, &lock.0).await;
    assert_eq!(["Only ", "Reds"].map(|text| times(&render, text)), [1, 1]);
}

/// The chat keeps an offer that the changed source of its installer does not
/// support. It shows the rest of the entry.
#[tokio::test]
async fn an_offer_from_before_an_unfit_change_cannot_be_opened() {
    let second = "Reply.bind({team,other:second})";
    let renamed: &[_] = &[
        ("const Banner", "const Sign"),
        ("Banner.bind", "Sign.bind"),
        ("const Reply", "const Answer"),
        ("Reply.bind", "Answer.bind"),
    ];
    let another_input: &[_] = &[
        (
            "done:Verb<void>}>)",
            "done:Verb<void>;other:InstanceRef<Team>}>)",
        ),
        ("Reply.bind({team})", second),
    ];
    // Without its banner, or with it.
    let gone = ["entry#Banner", "entry#Reply"];
    for (change, removed, shown) in [(renamed, &gone[..], 0), (another_input, &[], 1)] {
        let mut room = Room::new().await;
        let installer = room.installer(room.teams).await;
        room.offer(installer, "one", false).await;
        let offers = changed(&format!("{TYPES}{INSTALLER}"), change);
        let mut lock = (room.installer.clone(), 1);
        assert!(room.save_without(&offers, &mut lock, removed).await);
        assert_eq!(room.page(&["one", "Reds"]).await, [1, shown]);
        assert_eq!(room.try_open("one").await, Some(ReasonClass::Policy));
        room.offer(installer, "two", true).await;
        assert_eq!(room.page(&["one", "two", "Blues"]).await, [1; 3]);
        room.open("two").await;
        assert_eq!(room.export("titles", &["Blues"]).await, [1]);
    }
}

/// A chat on an earlier plan changes a row that has a field from the installed one,
/// and an offer that no longer gives a pattern. It keeps both.
#[tokio::test]
async fn an_older_chat_keeps_an_offer_and_a_later_field_that_it_does_not_write() {
    // A list that refers to the entries would stop the save, which adds a field to them.
    let parts = [
        (";opened:", "};\nconst install"),
        ("    if (name===\"now\")", "});\nconst done"),
        ("const done =", "const rename"),
        ("const open =", "export const Page"),
        (" open:open(s),", "\n    names:"),
        ("    titles:", "    [UI]:"),
    ];
    let chat = parts.iter().fold(CHAT.to_owned(), |text, (from, to)| {
        let start = text.find(from).unwrap();
        let end = start + text[start..].find(to).unwrap();
        [&text[..start], &text[end..]].concat()
    });
    let mut own = OwnOffer::of(&chat).await;
    let n = own.room.next();
    let copy = vec![("name", Argument::Text("copy".into()))];
    call(&mut own.room.owner, own.sender, "send", n, copy).await;

    // A save leaves the instances that a handler made on their plan. The chat becomes
    // one of them here, because no handler can make an instance that shares a list
    // with its page and has offers in it.
    let chat = Id::from_bytes(own.room.chat.0.1);
    own.room.server.stop().await;
    let path = sharded_path(
        &own.room.dir.path().join("directory/data"),
        own.room.space.0,
    );
    let path = path.join("space.sqlite");
    let made = rusqlite::Connection::open(&path)
        .unwrap()
        .execute(
            "INSERT INTO linked_instances(id) VALUES(?)",
            [chat.as_bytes()],
        )
        .unwrap();
    assert_eq!(made, 1);
    own.room.server = Server::start(own.room.dir.path(), 99).await;
    own.room.owner = own.room.server.connect(1).await;

    let next = changed(
        &own.source,
        &[
            (OWN_OFFERS, NO_OFFERS),
            (
                "used:Default<number,0>}",
                r#"used:Default<number,0>;color:Default<string,"red">}"#,
            ),
        ],
    );
    own.save(&next).await;
    own.room.rename(own.room.chat.0, "one", "former").await;
    assert_eq!(own.room.export("names", &["former", "copy"]).await, [1, 1]);

    own.room.server.stop().await;
    let store = Store::open(path).unwrap();
    let relation = own.lock.relations.active["entry#Page.entries"];
    let heads = [chat, Id::from_bytes(own.sender.1)]
        .map(|id| store.read(|s| s.instance(id)).unwrap().unwrap());
    assert_ne!(heads[0].plan, heads[1].plan);
    let key = RelationKey {
        lineage: heads[0].lineage,
        relation: RelationId(relation),
    };
    let rows = store.read(|s| s.scan_relation(key)).unwrap();
    let fields = &own.lock.fields[&relation].active;
    let row = |name: &str| {
        let name = Value::text(&name.into());
        rows.iter()
            .find(|row| row.fields.get(&fields["name"]) == Some(&name))
            .unwrap()
    };
    let (written, other) = (row("former"), row("copy"));
    let red = Value::text(&"red".into());
    assert_eq!(written.fields[&fields["color"]], red);
    for name in ["kind", "form", "color"] {
        let field = &fields[name];
        assert_eq!(written.fields[field], other.fields[field], "{name}");
        let labels = [written, other].map(|row| row.field_labels.get(field));
        assert_eq!(labels[0], labels[1], "{name}");
    }
}

/// Keeps patterns in a list and beside a number, and compares and copies them.
const SHELF: &str = r#"
interface Entry {name:string;kind:Kind;used:Default<number,0>}
type State = {count:Default<number,0>;chosen?:Kind;other?:Kind;body:Default<Text,"">;entries:Default<Entry[],[]>};
const install = handler<Offered,State>(({name,kind},s)=>{ s.entries.push({name,kind}); s.chosen = kind; });
const rename = handler<Names,State>(({from,to},s)=>{
    const entry = s.entries.find(e=>e.name===from);
    if (entry!==undefined) entry.name = to;
});
const add = handler<void,State>((_,s)=>{ s.count = s.count+1; });
const use = handler<void,State>((_,s)=>{
    const entry = s.entries.find(e=>e.name==="one");
    if (entry!==undefined) entry.used = entry.used+1;
});
const drop = handler<void,State>((_,s)=>{
    const entry = s.entries.find(e=>e.name==="two");
    if (entry!==undefined) s.entries.remove(entry);
});
const copy = handler<void,State>((_,s)=>{ s.other = s.chosen; });
const match = handler<void,State>((_,s)=>{ if (s.entries.some(e=>e.kind===s.chosen)) s.count = 100; });
const look = handler<void,State>((_,s)=>{ if (s.chosen!==undefined) s.count = 100; });
const same = handler<void,State>((_,s)=>{ if (s.entries.some(e=>e.kind===e.kind)) s.count = 100; });
const again = handler<void,State>((_,s)=>{
    const entry = s.entries.find(e=>e.name==="one");
    if (entry!==undefined) s.entries.push({name:"four",kind:entry.kind});
});
const swap = handler<void,State>((_,s)=>{
    const entry = s.entries.find(e=>e.name==="one");
    const other = s.entries.find(e=>e.name==="three");
    if (entry!==undefined && other!==undefined) entry.kind = other.kind;
});
const clear = handler<void,State>((_,s)=>{ s.chosen = undefined; });
export const Page = pattern((s:PatternState<State>)=>({
    install:install(s), rename:rename(s), names:s.entries.map(e=>({name:e.name})),
    [UI]:<main>EDITOR<p>{`${s.count} added`}</p><i>{s.chosen===undefined ? "none" : "a pattern"}</i>
        <ul>{s.entries.map(e=><li>{`${e.name}: ${e.used}`}DRAWN</li>)}</ul>
        <button onClick={add(s)}>add</button><button onClick={use(s)}>use</button>
        <button onClick={drop(s)}>drop</button><button onClick={copy(s)}>copy</button>
        <button onClick={match(s)}>match</button><button onClick={clear(s)}>clear</button>
        <button onClick={look(s)}>look</button><button onClick={same(s)}>same</button>
        <button onClick={again(s)}>again</button><button onClick={swap(s)}>swap</button></main>
}));
"#;

/// Opens the shelf as the root of its space, with this in its page.
async fn shelf(types: &str, source: &str, editor: &str, drawn: &str) -> Room {
    let types = changed(
        types,
        &[("type Default,", "type Default,type Text,isUnavailable,")],
    );
    let shelf = changed(source, &[("EDITOR", editor), ("DRAWN", drawn)]);
    Room::with_root(&format!("{types}{shelf}export default Page;")).await
}

/// The pattern that each entry has, by the name of the entry, and the one that is
/// chosen. Each is with the label that it is stored with.
async fn kept(room: Room) -> (Room, BTreeMap<String, (Value, u32)>) {
    let ((_, app), lock) = &room.chat;
    let path = sharded_path(&room.dir.path().join("directory/data"), room.space.0);
    let (app, lock) = (Id::from_bytes(*app), lock.clone());
    room.server.stop().await;
    let store = Store::open(path.join("space.sqlite")).unwrap();
    let lineage = store.read(|s| s.instance(app)).unwrap().unwrap().lineage;
    let mut found = BTreeMap::new();
    for (relation, name, pattern) in [
        ("Page/PerSpace", None, "chosen"),
        ("Page.entries", Some("name"), "kind"),
    ] {
        let relation = RelationId(lock.relations.active[&format!("entry#{relation}")]);
        let fields = &lock.fields[&relation.0].active;
        for row in store
            .read(|s| s.scan_relation(RelationKey { lineage, relation }))
            .unwrap()
        {
            let name = match name.map(|name| &row.fields[&fields[name]]) {
                Some(Value::Text(name)) => String::from_utf8(name.clone()).unwrap(),
                _ => pattern.into(),
            };
            if let Some(value) = row.fields.get(&fields[pattern]) {
                let label = row.field_labels.get(&fields[pattern]);
                found.insert(name, (value.clone(), *label.unwrap_or(&row.labels.derived)));
            }
        }
    }
    drop(store);
    let server = Server::start(room.dir.path(), 99).await;
    let owner = server.connect(1).await;
    (
        Room {
            server,
            owner,
            ..room
        },
        found,
    )
}

#[tokio::test]
async fn a_page_keeps_a_pattern_that_it_cannot_show() {
    for (editor, drawn) in [
        ("", ""),
        ("", "<e.kind/>"),
        ("<cf-code-editor $value={s.body}/>", ""),
        (
            "",
            r#"<b>{isUnavailable(e.kind) ? "unavailable" : "readable"}</b>"#,
        ),
        (
            "<b>{`${s.entries.filter(e=>e.kind===s.chosen).length} chosen`}</b>",
            "",
        ),
    ] {
        let title = format!("{editor}{drawn}");
        let mut room = shelf(TYPES, SHELF, editor, drawn).await;
        let (app, lock) = room.chat.clone();
        let installer = room.installer(room.teams).await;
        let (mut open, first) = Tab::open(&room.server, &title, app, &lock).await;
        assert_eq!(times(&first, "none"), 1, "{title}");
        for name in ["one", "two", "three"] {
            room.offer(installer, name, false).await;
            open.follow(&title, vec![&format!("{name}: 0")]).await;
        }
        let shown = [
            "0 added",
            "one: 0",
            "two: 0",
            "three: 0",
            "none",
            "a pattern",
        ];
        assert_eq!(room.page(&shown).await, [1, 1, 1, 1, 0, 0], "{title}");
        let unavailable = 3 * usize::from(drawn.contains("isUnavailable"));
        let kinds = room.page(&["unavailable", "readable"]).await;
        assert_eq!(kinds, [unavailable, 0], "{title}");
        let answer = ["0 chosen", "1 chosen", "3 chosen"];
        assert_eq!(room.page(&answer).await, [0; 3], "{title}");
        assert_eq!(room.page_of(2, &shown).await, [1, 1, 1, 1, 0, 0], "{title}");
        let (mut room, mut before) = kept(room).await;
        assert_eq!(before.len(), 4, "{title}: {before:?}");

        let (mut tab, _) = Tab::open(&room.server, &title, app, &lock).await;
        // Only an event that needs the pattern itself is refused.
        for (button, runs) in [
            ("add", true),
            ("use", true),
            ("drop", true),
            ("copy", false),
            ("match", false),
            ("look", false),
            ("same", false),
            ("again", false),
            ("swap", false),
        ] {
            assert_eq!(
                room.press(&mut tab, button).await,
                runs,
                "{title}: {button}"
            );
        }
        let shown = [
            "1 added",
            "one: 1",
            "two: ",
            "three: 0",
            "none",
            "a pattern",
        ];
        assert_eq!(room.page(&shown).await, [1, 1, 0, 1, 0, 0], "{title}");
        let (mut room, after) = kept(room).await;
        assert!(before.remove("two").is_some(), "{title}: {before:?}");
        assert_eq!(after, before, "{title}");

        let (mut tab, _) = Tab::open(&room.server, &title, app, &lock).await;
        assert!(room.press(&mut tab, "clear").await, "{title}");
        let shown = ["1 added", "one: 1", "none"];
        assert_eq!(room.page(&shown).await, [1; 3], "{title}");
        room.server.stop().await;
    }
}

/// The label of such a value stays too. Someone who may not read the value gets as
/// much of the page as they get if the page can show it.
#[tokio::test]
async fn a_page_keeps_the_label_of_a_pattern_that_it_cannot_show() {
    let source = changed(
        SHELF,
        &[
            (
                "kind:Kind;used",
                "kind:Confidential<Kind,Owner>;secret:Confidential<Default<number,0>,Owner>;used",
            ),
            // The secret decides which pattern is kept, so its label is stored.
            (
                "const add =",
                r#"const seal = handler<void,State>((_,s)=>{
                    const entry = s.entries.find(e=>e.name==="one");
                    if (entry!==undefined) entry.kind = entry.secret===0 ? entry.kind : entry.kind;
                });
                const add ="#,
            ),
            ("install:install(s),", "install:install(s), seal:seal(s),"),
            // What everyone sees cannot depend on the private pattern.
            ("if (s.entries.some(e=>e.kind===s.chosen)) ", ""),
            ("if (s.entries.some(e=>e.kind===e.kind)) ", ""),
            (
                r#"s.entries.push({name:"four",kind:entry.kind})"#,
                "entry.used = 0",
            ),
        ],
    );
    let types = private_types();
    for drawn in ["<e.kind/>", ""] {
        let mut room = shelf(&types, &source, "", drawn).await;
        let (app, lock) = room.chat.clone();
        let installer = room.installer(room.teams).await;
        room.offer(installer, "one", false).await;
        let n = room.next();
        call(&mut room.owner, app, "seal", n, vec![]).await;
        let (mut room, before) = kept(room).await;
        let labels: BTreeSet<_> = before.values().map(|(_, label)| label).collect();
        assert_eq!(labels.len(), 2, "{before:?}");
        let (mut tab, _) = Tab::open(&room.server, "the shelf", app, &lock).await;
        assert!(room.press(&mut tab, "use").await);
        assert_eq!(room.page(&["one: 1"]).await, [1]);
        let url = format!("ws://{}/ws", room.server.addr);
        let other = socket::authenticate_url(url, 2).await;
        match Tab::attempt(other, app, &lock).await {
            Ok((_, page)) => assert_eq!((drawn, times(&page, "one: 1")), ("", 1)),
            Err(reason) => assert_eq!((drawn, reason), ("<e.kind/>", Refusal::Refused)),
        }
        let (room, after) = kept(room).await;
        assert_eq!(after, before);
        room.server.stop().await;
    }
}

/// The references that the fields of the instance hold.
fn references(dir: &std::path::Path, space: Space, app: Space, lock: &PlanLock) -> Vec<Value> {
    let path = sharded_path(&dir.join("directory/data"), space.0);
    let store = Store::open(path.join("space.sqlite")).unwrap();
    let instance = store.read(|s| s.instance(Id::from_bytes(app.1)));
    let lineage = instance.unwrap().unwrap().lineage;
    let mut found = vec![];
    let names = lock.relations.active.iter();
    for (_, &relation) in names.filter(|(name, _)| name.starts_with("entry#Page")) {
        let relation = RelationId(relation);
        let rows = store.read(|s| s.scan_relation(RelationKey { lineage, relation }));
        let values = rows
            .unwrap()
            .into_iter()
            .flat_map(|row| row.fields.into_values());
        found.extend(values.filter(|value| matches!(value, Value::Ref(_))));
    }
    found
}

/// Each form that a field for a pattern can have, all in one page. A pattern inside
/// another value is not stored, so a page never finds one there.
#[tokio::test]
async fn a_page_keeps_a_pattern_in_each_form_of_a_field() {
    let list = |row: &str| format!("Default<{{n:number;{row}}}[],[]>");
    let (some, any) = ("X!==undefined", "X.some(e=>e.kind!==undefined)");
    let same = "X.some(e=>e.kind===e.kind)";
    let push = "X.push({n:1,kind:p.kind});";
    let own = format!("PerUser<{}>", list("kind?:Kind"));
    // The type of a field, how an event sets it, and a condition that reads it.
    let kept = [
        ("Kind|undefined", "X = p.kind;", some),
        ("PerUser<Kind|undefined>", "X = p.kind;", some),
        (&list("kind:Kind"), push, same),
        (&list("kind?:Kind"), push, any),
        (&list("kind:Kind|undefined"), push, any),
        (&own, push, any),
    ];
    let refused = [
        ("Default<Kind|null,null>", "X = p.kind;"),
        ("Default<Kind[],[]>", "X = [p.kind];"),
        ("[Kind,number]|undefined", "X = [p.kind,1];"),
        ("{kind:Kind}|undefined", "X = {kind:p.kind};"),
        ("{n:number;kind?:Kind}|undefined", "X = {n:1,kind:p.kind};"),
        (
            r#"{t:"a";kind:Kind}|{t:"b";n:number}|undefined"#,
            r#"X = {t:"a",kind:p.kind};"#,
        ),
        (&list("kind:Kind|null"), push),
        (&list("kinds:Kind[]"), "X.push({n:1,kinds:[p.kind]});"),
        (&list("r:{kind:Kind}"), "X.push({n:1,r:{kind:p.kind}});"),
    ];
    let (mut state, mut handlers, mut verbs) = <(String, String, String)>::default();
    let mut buttons = "<button onClick={add(s)}>add</button>".to_owned();
    let mut handler = |name: &str, body: String| {
        handlers += &format!("const {name} = handler<void,State>((_,s)=>{{ {body} }});\n");
    };
    let sets = kept.iter().map(|(ty, set, _)| (*ty, *set)).chain(refused);
    for (n, (ty, set)) in sets.enumerate() {
        state += &format!("x{n}:{ty};");
        let set = set.replace('X', &format!("s.x{n}"));
        let set = format!("const p = s.pool[0]; if (p!==undefined) {{ {set} }}");
        handler(&format!("set{n}"), set);
        verbs += &format!("set{n}:set{n}(s),");
    }
    for (n, (_, _, reads)) in kept.iter().enumerate() {
        let reads = reads.replace('X', &format!("s.x{n}"));
        handler(&format!("read{n}"), format!("if ({reads}) s.count = 100;"));
        buttons += &format!("<button onClick={{read{n}(s)}}>read</button>");
    }
    let source = format!(
        r#"import {{handler,pattern,UI,type Default,type JSX,type PatternRef,type PatternState,type PerUser}} from "@commonfabric/pattern-language";
type Kind = PatternRef<{{}},{{[UI]:JSX.Element}}>;
type State = {{count:Default<number,0>;pool:Default<{{kind:Kind}}[],[]>;y?:Kind;z?:PerUser<Kind>;{state}}};
const Rule = pattern((s:PatternState<{{text:Default<string,"a rule">}}>)=>({{[UI]:<i>{{s.text}}</i>}}));
const fill = handler<void,State>((_,s)=>{{
    s.pool.push({{kind:Rule.bind({{}})}});
    const p = s.pool[0];
    if (p!==undefined) {{ s.y = p.kind; s.z = p.kind; }}
}});
const add = handler<void,State>((_,s)=>{{ s.count = s.count+1; }});
{handlers}
export const Page = pattern((s:PatternState<State>)=>({{
    fill:fill(s), {verbs} [UI]:<main>{{`${{s.count}} added`}}{buttons}</main>
}}));
export default Page;"#
    );
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let modules = [("main.tsx", source.as_str())];
    let (mut owner, lock, space) = save_first(&server, 1, 10, "main.tsx", &modules, true).await;
    let app = root_instance(&mut owner, space, &lock, 4).await;
    assert_eq!(send(&mut owner, app, "fill", 11, vec![]).await, None);
    let types = kept.iter().map(|(ty, ..)| *ty);
    for (n, ty) in types.chain(refused.map(|(ty, _)| ty)).enumerate() {
        let answer = send(&mut owner, app, &format!("set{n}"), 12 + n as u8, vec![]).await;
        let expected = (n >= kept.len()).then_some(ReasonClass::Invalid);
        assert_eq!(answer, expected, "{ty}");
    }

    let (mut tab, _) = Tab::open(&server, "the page", app, &lock).await;
    let mut n = 40;
    let mut press = async |button: &str| {
        n += 1;
        let outcome = tab.press(&mut owner, app, &lock, button, n).await;
        matches!(outcome, Outcome::Committed { .. })
    };
    assert!(press("add").await);
    for (n, (ty, ..)) in kept.iter().enumerate() {
        assert!(!press(&format!("read{n}")).await, "{ty}");
    }
    // The refusals do not stop the tab.
    assert!(press("add").await);
    server.stop().await;
    let stored = references(dir.path(), space, app, &lock);
    // One is in the pool, and `y` and `z` hold one each.
    assert_eq!(stored.len(), 3 + kept.len(), "{stored:?}");
    assert!(stored.iter().all(|value| *value == stored[0]));
}

pub(super) const OWN_KIND: &str = r#"
import {handler,isUnavailable,pattern,UI,type Default,type JSX,type PatternRef,type PatternState,type PerUser,type Writable} from "@commonfabric/pattern-language";
type Kind = PatternRef<{},{[UI]:JSX.Element}>;
type State = {mine:PerUser<Default<number,0>>;pool:Default<{kind:Kind}[],[]>;own:PerUser<Writable<Kind|undefined>>};
const Rule = pattern((s:PatternState<{text:Default<string,"a rule">}>)=>({[UI]:<i>{s.text}</i>}));
const fill = handler<void,State>((_,s)=>{ s.pool.push({kind:Rule.bind({})}); });
const keep = handler<void,State>((_,s)=>{ const p = s.pool[0]; if (p!==undefined) s.own.set(p.kind); });
const add = handler<void,State>((_,s)=>{ s.mine = s.mine+1; });
const read = handler<void,State>((_,s)=>{ if (s.own.get()!==undefined) s.mine = 100; });
const copy = handler<void,State>((_,s)=>{ s.own.set(s.own.get()); });
const maybe = handler<void,State>((_,s)=>{ s.mine = s.mine+1; if (s.mine<0) s.own.set(undefined); });
export const Page = pattern((s:PatternState<State>)=>({
    fill:fill(s), keep:keep(s),
    [UI]:<main>
        <p>{`${s.mine} added`}</p>
        <p>{isUnavailable(s.own.get()) ? "withheld" : s.own.get()===undefined ? "absent" : "present"}</p>
        <button onClick={add(s)}>add</button><button onClick={read(s)}>read</button>
        <button onClick={copy(s)}>copy</button><button onClick={maybe(s)}>maybe</button>
    </main>
}));
export default Page;"#;

/// The type of a `Writable` field contains `undefined` itself. A page keeps a pattern
/// there as in any other field: a press on something else in its row leaves it, and
/// one that reads it is refused. One that can only replace it is not.
#[tokio::test]
async fn a_page_keeps_a_pattern_in_a_writable_field() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let modules = [("main.tsx", OWN_KIND)];
    let (mut owner, lock, space) = save_first(&server, 1, 10, "main.tsx", &modules, true).await;
    let app = root_instance(&mut owner, space, &lock, 4).await;
    for (n, verb) in [(11, "fill"), (12, "keep")] {
        assert_eq!(send(&mut owner, app, verb, n, vec![]).await, None, "{verb}");
    }
    let (mut tab, first) = Tab::open(&server, "the page", app, &lock).await;
    let shown = |page: &[u8]| ["withheld", "absent", "present"].map(|text| times(page, text));
    assert_eq!(shown(&first), [1, 0, 0]);
    let presses = [
        ("add", true),
        ("read", false),
        ("copy", false),
        ("maybe", true),
    ];
    for (n, (button, runs)) in presses.into_iter().enumerate() {
        let outcome = tab
            .press(&mut owner, app, &lock, button, 40 + n as u8)
            .await;
        assert_eq!(
            matches!(outcome, Outcome::Committed { .. }),
            runs,
            "{button}"
        );
    }
    let (_, page) = Tab::open(&server, "the page", app, &lock).await;
    assert_eq!((times(&page, "2 added"), shown(&page)), (1, [1, 0, 0]));
    server.stop().await;
    let stored = references(dir.path(), space, app, &lock);
    assert_eq!(stored.len(), 2, "{stored:?}");
    assert_eq!(stored[0], stored[1]);
}

/// An optional pattern that a page leaves out of a part, or that is empty, is absent
/// there. A part that gets a pattern which the page cannot resolve is not drawn, as
/// with any other input that failed. The browser composes the parts of the first
/// page, and the server those of the second.
#[tokio::test]
async fn a_pattern_that_is_left_out_of_a_part_is_absent_there() {
    let card = |name: &str| {
        format!(
            r#"const {name} = pattern((s:PatternState<{{text:string;kind?:Kind}}>)=>({{
    [UI]:<p>{{`${{s.text}} is here`}}<b>{{isUnavailable(s.kind) ? "withheld" : s.kind===undefined ? "absent" : "present"}}</b></p>
}}));
"#
        )
    };
    let cards = ["LeftOut", "Empty", "Chosen"].map(card).concat();
    // The server draws the parts of a page that can show instances.
    for (field, drawn) in [
        ("", ""),
        (
            "cards:Default<{card:InstanceRef<{title:string}>}[],[]>;",
            "{s.cards.map(e=><section>{e.card}</section>)}",
        ),
    ] {
        let source = format!(
            r#"import {{handler,isUnavailable,pattern,UI,type Default,type InstanceRef,type JSX,type PatternRef,type PatternState}} from "@commonfabric/pattern-language";
type Kind = PatternRef<{{}},{{[UI]:JSX.Element}}>;
type State = {{{field}count:Default<number,0>;pool:Default<{{kind:Kind}}[],[]>;chosen?:Kind;empty?:Kind}};
const Rule = pattern((s:PatternState<{{text:Default<string,"a rule">}}>)=>({{[UI]:<i>{{s.text}}</i>}}));
{cards}const fill = handler<void,State>((_,s)=>{{
    s.pool.push({{kind:Rule.bind({{}})}});
    const p = s.pool[0];
    if (p!==undefined) s.chosen = p.kind;
}});
const add = handler<void,State>((_,s)=>{{ s.count = s.count+1; }});
export const Page = pattern((s:PatternState<State>)=>({{
    fill:fill(s),
    [UI]:<main>{{`${{s.count}} added`}}<LeftOut text="one"/><Empty text="two" kind={{s.empty}}/>
        <Chosen text="three" kind={{s.chosen}}/>{drawn}<button onClick={{add(s)}}>add</button></main>
}}));
export default Page;"#
        );
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let modules = [("main.tsx", source.as_str())];
        let (mut owner, lock, space) = save_first(&server, 1, 10, "main.tsx", &modules, true).await;
        let app = root_instance(&mut owner, space, &lock, 4).await;
        let count = |page: &[u8]| {
            let texts = ["one is here", "two is here", "three is here"];
            let states = ["absent", "withheld", "present"];
            (
                texts.map(|text| times(page, text)),
                states.map(|text| times(page, text)),
            )
        };
        let (_, page) = Tab::open(&server, "the empty page", app, &lock).await;
        assert_eq!(count(&page), ([1; 3], [3, 0, 0]), "{drawn}");
        assert_eq!(send(&mut owner, app, "fill", 11, vec![]).await, None);
        let (mut tab, page) = Tab::open(&server, "the page", app, &lock).await;
        assert_eq!(count(&page), ([1, 1, 0], [2, 0, 0]), "{drawn}");
        let (mut other, _) = Tab::open(&server, "a second tab", app, &lock).await;
        let outcome = other.press(&mut owner, app, &lock, "add", 12).await;
        assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
        tab.follow("the changed page", vec!["1 added"]).await;
        server.stop().await;
    }
}

/// A press that calls another instance runs where the patterns can be resolved. It
/// reads them there, and it keeps each one that it does not read.
#[tokio::test]
async fn a_press_that_calls_an_instance_reads_and_keeps_the_patterns() {
    let source = r#"import {handler,pattern,UI,type Default,type InstanceRef,type JSX,type PatternRef,type PatternState,type Verb} from "@commonfabric/pattern-language";
type Kind = PatternRef<{},{[UI]:JSX.Element}>;
type Shown = {title:string;mark:Verb<void>};
type State = {count:Default<number,0>;entries:Default<{name:string;kind:Kind;used:Default<number,0>}[],[]>;chosen?:Kind;made:Default<{card:InstanceRef<Shown>}[],[]>};
const Rule = pattern((s:PatternState<{text:Default<string,"a rule">}>)=>({[UI]:<i>{s.text}</i>}));
type Own = {title:Default<string,"new">};
const mark = handler<void,Own>((_,s)=>{ s.title = "marked"; });
const Slip = pattern((s:PatternState<Own>)=>({title:s.title,mark:mark(s)}));
const fill = handler<void,State>((_,s)=>{
    s.entries.push({name:"one",kind:Rule.bind({})});
    const p = s.entries[0];
    if (p!==undefined) { s.chosen = p.kind; s.entries.push({name:"two",kind:p.kind}); }
});
const make = handler<void,State>((_,s)=>{ const card:InstanceRef<Shown> = Slip({}); s.made.push({card}); });
const ring = handler<void,State>((_,s)=>{
    const made = s.made[0];
    if (made!==undefined) made.card.mark();
    const entry = s.entries.find(e=>e.name==="one");
    if (entry!==undefined) entry.used = entry.used+1;
});
const ringAndCompare = handler<void,State>((_,s)=>{
    const made = s.made[0];
    if (made!==undefined) made.card.mark();
    const entry = s.entries.find(e=>e.name==="two");
    if (entry!==undefined && entry.kind===s.chosen) s.count = 100;
});
export const Page = pattern((s:PatternState<State>)=>({
    make:make(s),fill:fill(s),
    [UI]:<main>{`${s.count} added`}<ul>{s.entries.map(e=><li>{`${e.name}: ${e.used}`}</li>)}</ul>
        <button onClick={ring(s)}>ring</button><button onClick={ringAndCompare(s)}>ringAndCompare</button></main>
}));
export default Page;"#;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let modules = [("main.tsx", source)];
    let (mut owner, lock, space) = save_first(&server, 1, 10, "main.tsx", &modules, true).await;
    let app = root_instance(&mut owner, space, &lock, 4).await;
    for (n, verb) in ["make", "fill"].into_iter().enumerate() {
        let answer = send(&mut owner, app, verb, 11 + n as u8, vec![]).await;
        assert_eq!(answer, None, "{verb}");
    }
    let (mut tab, _) = Tab::open(&server, "the page", app, &lock).await;
    for (n, button) in ["ring", "ringAndCompare"].into_iter().enumerate() {
        let outcome = tab
            .press(&mut owner, app, &lock, button, 20 + n as u8)
            .await;
        assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
    }
    let (_, page) = Tab::open(&server, "the changed page", app, &lock).await;
    let texts = ["100 added", "one: 1", "two: 0"];
    assert_eq!(texts.map(|text| times(&page, text)), [1; 3]);
    server.stop().await;
    let kept = references(dir.path(), space, app, &lock);
    // The list `made` holds a reference to the instance.
    let patterns = kept.iter().filter(|value| **value == kept[0]);
    assert_eq!((patterns.count(), kept.len()), (3, 4), "{kept:?}");
}
