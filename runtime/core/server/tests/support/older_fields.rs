//! Instances whose plan is older than the installed one, after a save that
//! changed the fields of a list. All instances keep that list in one table,
//! and the table has the fields of the installed plan.

use super::created_upgrades::missing_names;
use super::instance_bindings::{describe_app, instance, pattern, until};
use super::*;
use commonfabric_core_abi::administration::LockEdit;
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_ir::{identity::Id, plan::RelationId};
use commonfabric_core_store::{
    binding::{Row, Store},
    labels::LabelStore,
    schema::{RelationKey, outcome::NotKept},
};
use std::collections::BTreeMap;

/// A page that makes a card. The card has a list of its own, in the table of
/// the page's list, because the page can also hand its list to a card.
const PAGE: &str = r#"
import {handler,pattern,type Confidential,type Default,type InstanceRef,type JSX,type PatternState,type PerSession,type PerUser,type Verb,UI} from "@commonfabric/pattern-language";
type Owner = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}];
interface Bare {}
interface Line {text:string; rank:number FIELD}
interface Shown { add:Verb<void>; change:Verb<void>; turns:number; lines:{text:string; rank:number}[]; whole:Line[]; [UI]:JSX.Element }
type CardInput = {lines:Line[]; turns:Default<number,0> OWN};
const add = handler<void,CardInput>((_,s)=>{ s.lines.push({text:"added", rank:5 VALUE}); });
const change = handler<void,CardInput>((_,s)=>{
    s.turns = s.turns + 1;
    for (const line of s.lines) if (line.text === "first") line.rank = line.rank + 1;
});
export const Card = pattern<CardInput,Shown>((s:PatternState<CardInput>)=>({
    add:add(s), change:change(s), turns:s.turns, lines:s.lines.map(line=>({text:line.text, rank:line.rank})), whole:s.lines, [UI]: <p>card</p>
}));
type State = {lines:Line[]; cards:Default<{piece:InstanceRef<Bare>}[],[]>};
const put = handler<void,State>((_,s)=>{ s.lines.push({text:"put", rank:3 VALUE}); });
const mark = handler<void,State>((_,s)=>{ for (const line of s.lines) line.MARK; });
const keep = handler<void,State>((_,s)=>{
    const piece:InstanceRef<Bare> = Card({lines:FIRST});
    s.cards.push({piece});
});
const lend = handler<void,State>((_,s)=>{
    const piece:InstanceRef<Bare> = Card({lines:s.lines});
    s.cards.push({piece});
});
export const Page = pattern((s:PatternState<State>)=>({
    put:put(s), mark:mark(s), keep:keep(s), lend:lend(s), found:s.lines.map(line=>({text:line.text})), [UI]: <main>page</main>
}));
"#;

/// What `change` does.
const COUNTS: &str = r#"s.turns = s.turns + 1;
    for (const line of s.lines) if (line.text === "first") line.rank = line.rank + 1;
"#;

/// The page with another field in each line, and `value` for it in new lines.
pub(super) fn page(field: &str, value: &str) -> String {
    page_with(field, value, "", r#"[{text:"first", rank:7 VALUE}]"#)
}

/// `own` is a field of the card, and `first` the lines that a new card has.
fn page_with(field: &str, value: &str, own: &str, first: &str) -> String {
    PAGE.replace("FIRST", first)
        .replace("FIELD", field)
        .replace("VALUE", value)
        .replace("OWN}", &format!("{own}}}"))
        .replace("OWNER", &did(&id(1)))
        .replace("MARK", "rank = 1 + line.rank")
}

/// A card that a page made, and the page that a save changes under it. A save
/// moves the instances of the patterns in its source. This card keeps its plan
/// because each save makes its cards from a pattern with another name.
pub(super) struct Older {
    dir: tempfile::TempDir,
    pub server: Server,
    pub owner: Socket,
    pub target: Space,
    pub lock: PlanLock,
    /// The lock that names the views and the lists of the card.
    pub made: PlanLock,
    revision: u64,
    pub page: Space,
    pub card: Space,
}

impl Older {
    /// The card has a list of its own.
    pub async fn new(source: &str) -> Self {
        Self::made_by("keep", source).await
    }

    pub async fn made_by(verb: &str, source: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let (mut owner, target) = setup(&server).await;
        let lock = pattern(&mut owner, target, source, 30).await;
        let app = instance(&mut owner, target, &lock, 41, &[]).await;
        let before = ids(&super::rows(&mut owner, target, 9, None).await);
        invoke_unit(&mut owner, app, verb, 60).await;
        let after = ids(&super::rows(&mut owner, target, 9, None).await);
        let mut made = after.into_iter().filter(|id| !before.contains(id));
        let card = (target.0, made.next().unwrap());
        assert_eq!(made.next(), None);
        Self {
            dir,
            server,
            owner,
            target,
            made: lock.clone(),
            lock,
            revision: 1,
            page: app,
            card,
        }
    }

    pub async fn save(&mut self, source: String) {
        let saved = self.try_save(source).await;
        let SaveResult::Accepted { lock, .. } = saved else {
            panic!("{saved:?}")
        };
        self.lock = PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap();
        self.revision += 1;
    }

    async fn try_save(&mut self, source: String) -> SaveResult {
        let source = source
            .replace("export const Card =", "export const NewCard =")
            .replace("= Card({", "= NewCard({");
        let mut edits = vec![];
        loop {
            let message = SourceMessage::SavePattern {
                request_id: 5,
                space: self.target.0.to_vec(),
                expected_plan_hash: None,
                lock_mode: LockMode::Update,
                bundle: SourceBundle {
                    entry: "main.tsx".into(),
                    modules: [("main.tsx".into(), source.clone())].into(),
                    lock: Some(self.lock.to_json().unwrap().into_bytes()),
                },
            };
            let options = Options {
                edits: edits.clone(),
                ..options(
                    30 + self.revision as u8,
                    Condition::ExpectedRevision(self.revision),
                )
            };
            let (saved, _) = save_message(&mut self.owner, message, options).await;
            let Some((section, names)) = missing_names(&saved) else {
                return saved;
            };
            edits.extend(names.into_iter().map(|name| LockEdit {
                section: section.clone(),
                rename_to: None,
                name,
            }));
        }
    }

    /// A view of the card.
    pub fn view(&self, name: &str) -> u32 {
        self.made.views.active[&format!("entry#Card.{name}")]
    }

    /// Fails if the space was closed, because the call then has no outcome.
    pub async fn call(&mut self, verb: &str, nonce: u8) {
        invoke_unit(&mut self.owner, self.card, verb, nonce).await;
    }

    pub async fn shows(&mut self, view: &str, value: Value) {
        self.shows_on(None, view, value).await;
    }

    pub async fn shows_on(&mut self, branch: Option<u64>, view: &str, value: Value) {
        let view = self.view(view);
        let rows = super::rows(&mut self.owner, self.card, view, branch).await;
        let shown = contains_value(&rows, value.clone());
        assert!(shown, "no {value:?} in {}", String::from_utf8_lossy(&rows));
    }

    pub async fn call_on(&mut self, branch: u64, verb: &str, nonce: u8) {
        let event = unit_event(&mut self.owner, self.card, verb, nonce).await;
        let event = ClientMessage::Event(event).encode_scoped(Some(branch));
        let reply = exchange(&mut self.owner, event.unwrap()).await;
        let (reply, _) = FrameMessage::decode_batch(&reply).unwrap();
        assert_eq!(result(&reply), &Value::Unit);
    }

    pub async fn restart(self) -> Self {
        self.server.stop().await;
        let server = Server::start(self.dir.path(), 99).await;
        let owner = server.connect(1).await;
        Self {
            server,
            owner,
            ..self
        }
    }

    /// Stops the server, which holds the store as long as it runs.
    pub async fn stop(self) -> Stopped {
        self.server.stop().await;
        Stopped {
            space: sharded_path(&self.dir.path().join("directory/data"), self.target.0),
            _dir: self.dir,
            lock: self.lock,
            card: self.card.1,
        }
    }
}

/// The files of a space without a server.
pub(super) struct Stopped {
    pub space: std::path::PathBuf,
    _dir: tempfile::TempDir,
    pub lock: PlanLock,
    pub card: [u8; 32],
}

impl Stopped {
    /// The stored rows that the card has in `relation`, in their order, and
    /// the fields that the installed plan gives them.
    pub fn stored(&self, relation: &str) -> (Vec<Row>, BTreeMap<String, u32>) {
        self.stored_by(self.card, relation)
    }

    fn stored_by(&self, owner: [u8; 32], relation: &str) -> (Vec<Row>, BTreeMap<String, u32>) {
        self.stored_with(&self.lock, owner, relation)
    }

    fn stored_with(
        &self,
        lock: &PlanLock,
        owner: [u8; 32],
        relation: &str,
    ) -> (Vec<Row>, BTreeMap<String, u32>) {
        let relation = lock.relations.active[relation];
        let store = Store::open(self.space.join("space.sqlite")).unwrap();
        let instance = Id::from_bytes(owner);
        let head = store.read(|s| s.instance(instance)).unwrap().unwrap();
        let key = RelationKey {
            lineage: head.lineage,
            relation: RelationId(relation),
        };
        let mut rows = store.read(|s| s.scan_relation(key)).unwrap();
        rows.retain(|row| row.owner == owner);
        rows.sort_by(|a, b| a.occurrence.cmp(&b.occurrence));
        (rows, lock.fields[&relation].active.clone())
    }
}

pub(super) fn text(value: &str) -> Value {
    Value::text(&value.into())
}

#[tokio::test]
async fn an_older_instance_writes_rows_that_have_a_field_from_a_later_save() {
    let mut older = Older::new(&page("", "")).await;
    let mut tab = older.server.connect(1).await;
    let view = older.view("lines");
    subscribe(&mut tab, older.card, view).await;
    let red = page(r#"; color:Default<string,"red">"#, "");
    older.save(red).await;
    older.shows("lines", text("first")).await;
    older.call("add", 70).await;
    older.shows("lines", text("added")).await;
    // A tab that was open during the save shows the line too.
    until(&mut tab, |frame, _| {
        let mut deltas = frame.deltas.iter();
        deltas.any(|d| contains_value(&d.delta, text("added")))
    })
    .await;
    // Another default does not change the lines that exist, and neither does
    // a card that writes to them.
    let blue = page(r#"; color:Default<string,"blue">"#, "");
    older.save(blue).await;
    older = older.restart().await;
    older.call("change", 71).await;
    older.call("add", 72).await;
    older.shows("turns", Value::number(1.0)).await;
    let stopped = older.stop().await;
    let (rows, fields) = stopped.stored("entry#Page.lines");
    let color = fields["color"];
    let colors: Vec<_> = rows.iter().map(|row| row.fields[&color].clone()).collect();
    assert_eq!(colors, ["red", "red", "blue"].map(text));
    let labels = rows.iter().map(|row| row.field_labels[&color]);
    assert_eq!(labels.collect::<std::collections::BTreeSet<_>>().len(), 1);
    assert_eq!(rows[0].fields[&fields["rank"]], Value::number(8.0));
}

/// Each new line has the values and labels that the save gave to the first.
#[tokio::test]
async fn an_older_instance_writes_rows_as_a_save_converts_them() {
    let mut older = Older::new(&page("", "")).await;
    let mut lines = String::new();
    for (n, field) in [
        "; note?:string",
        "; mine:PerUser<Default<number,3>>",
        r#"; open:PerSession<Default<string,"no">>"#,
        "; piece?:InstanceRef<Bare>",
    ]
    .into_iter()
    .enumerate()
    {
        lines += field;
        older.save(page_with(&lines, "", "", "s.lines")).await;
        older.shows("lines", text("first")).await;
        older.call("change", 70 + n as u8).await;
        older.call("add", 80 + n as u8).await;
    }
    older = older.restart().await;
    older.shows("turns", Value::number(4.0)).await;
    older.shows("lines", text("added")).await;
    older.call("add", 90).await;
    let stopped = older.stop().await;
    let (rows, fields) = stopped.stored("entry#Page.lines");
    assert_eq!(rows.len(), 6);
    for (name, field) in &fields {
        if ["text", "rank"].contains(&name.as_str()) {
            continue;
        }
        for row in &rows[1..] {
            assert_eq!(row.fields.get(field), rows[0].fields.get(field), "{name}");
            assert_eq!(
                row.field_labels.get(field),
                rows[0].field_labels.get(field),
                "{name}"
            );
        }
    }
}

/// The card shows such a field in each line, and in the line that it refers to.
#[tokio::test]
async fn an_older_instance_writes_rows_without_a_field_that_a_save_removed() {
    fn source(field: &str, value: &str, note: &str, chosen: &str) -> String {
        let own = "; chosen:Default<{line:Line}[],[]>";
        let first = format!(r#"[{{text:"first", rank:7{value}}}]"#);
        let mut source = page_with(field, value, own, &first);
        let views = format!(
            r#"chosen:s.chosen.map(one=>({{note:{chosen}}})),
    noted:s.lines.map(line=>({{text:line.text, note:{note}}})), whole:s.lines, [UI]"#
        );
        for (at, with) in [
            ("{handler,", "{handler,isUnavailable,"),
            (
                "whole:Line[]; ",
                "whole:Line[]; chosen:{note:string}[]; noted:{text:string; note:string}[]; ",
            ),
            ("whole:s.lines, [UI]", &views),
            (
                "line.rank = line.rank + 1;",
                "{ line.rank = line.rank + 1; s.chosen.push({line}); }",
            ),
        ] {
            assert_eq!(source.matches(at).count(), 1, "{at}");
            source = source.replace(at, with);
        }
        source
    }
    let guarded = |field: &str| format!(r#"isUnavailable({field}) ? "no note" : {field}"#);
    let earlier = source(
        "; note:string",
        r#", note:"n""#,
        &guarded("line.note"),
        &guarded("one.line.note"),
    );
    let mut older = Older::new(&earlier).await;
    older.shows("noted", text("n")).await;
    older.call("change", 70).await;
    older.shows("chosen", text("n")).await;
    older.save(source("", "", r#""-""#, r#""-""#)).await;
    older.shows("lines", text("first")).await;
    older.call("add", 71).await;
    older.call("change", 72).await;
    older = older.restart().await;
    // Only the field itself is missing in the lines that the card shows.
    older.shows("lines", text("added")).await;
    for line in ["first", "added", "no note"] {
        older.shows("noted", text(line)).await;
    }
    older.shows("chosen", text("no note")).await;
    let stopped = older.stop().await;
    let (rows, fields) = stopped.stored("entry#Page.lines");
    assert_eq!(rows.len(), 2);
    assert!(!fields.contains_key("note"));
    assert_eq!(rows[0].fields[&fields["rank"]], Value::number(9.0));
}

/// The notice in the reply to `event`, if it committed with one.
async fn not_kept(socket: &mut Socket, event: EventMessage) -> Vec<NotKept> {
    let id = event.client_event_id.clone();
    let bytes = ClientMessage::Event(event).encode().unwrap();
    socket.send(Message::Binary(bytes.into())).await.unwrap();
    // A page can get its changed rows before the reply.
    loop {
        let ServerMessage::Frame(frame) = ServerMessage::decode(&receive(socket).await).unwrap()
        else {
            continue;
        };
        let mut replies = frame.replies.into_iter();
        let Some(reply) = replies.find(|reply| reply.client_event_id == id) else {
            continue;
        };
        let Outcome::Receipt(receipt) = reply.kind else {
            panic!("{reply:?}")
        };
        let committed = matches!(receipt.disposition, Disposition::Committed { .. });
        assert!(committed, "{receipt:?}");
        return receipt.not_kept;
    }
}

/// The page with verbs that write to `note` in the lines of the card. `send`
/// adds a line, and a person with the role `sender` may call it.
fn noted(field: &str, value: &str, fill: &str, clear: &str) -> String {
    let mut source = page_with(field, value, "", r#"[{text:"first", rank:7}]"#);
    for (at, with) in [
        ("type Confidential,", "type AdmitsSender,type Confidential,"),
        (
            "change:Verb<void>; ",
            "change:Verb<void>; fill:Verb<void>; clear:Verb<void>; send:Verb<void>; ",
        ),
        (
            "change:change(s), ",
            "change:change(s), fill:fill(s), clear:clear(s), send:send(s), ",
        ),
    ] {
        assert_eq!(source.matches(at).count(), 1, "{at}");
        source = source.replace(at, with);
    }
    let verb = |name: &str, body: &str| {
        format!(
            "const {name} = handler<void,CardInput>((_,s)=>{{ \
             for (const line of s.lines) {body} }});\n"
        )
    };
    let send = format!(
        "const send = handler<AdmitsSender<void>,CardInput>((_,s)=>{{ \
         s.lines.push({{text:\"sent\", rank:1{value}}}); }});\n"
    );
    let verbs = verb("fill", fill) + &verb("clear", clear) + &send;
    let card = "export const Card";
    source.replace(card, &format!("{verbs}{card}"))
}

fn noted_earlier() -> String {
    noted(
        r#"; note:Default<string,"none">"#,
        r#", note:"n""#,
        r#"line.note = "typed";"#,
        r#"line.note = "none";"#,
    )
}

fn noted_later() -> String {
    let same = "line.rank = line.rank;";
    noted("", "", same, same)
}

/// The card stays on its version, so a person can enter a value that no table
/// has a field for. Only the reply to that person's event says so.
#[tokio::test]
async fn an_older_instance_says_when_it_does_not_keep_a_value() {
    let mut older = Older::new(&noted_earlier()).await;
    let grant = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut older.owner, older.target, 240, grant).await;
    let view = older.lock.views.active["entry#Card.lines"];
    let mut other = older.server.connect(2).await;
    subscribe(&mut other, older.card, view).await;
    let card = older.card;
    let fill = unit_event(&mut older.owner, card, "fill", 70).await;
    assert_eq!(not_kept(&mut older.owner, fill).await, []);

    older.save(noted_later()).await;
    for (verb, nonce, lost) in [
        ("fill", 71, true),
        // The log names the field once, and each event gets its own answer.
        ("fill", 72, true),
        ("clear", 73, false),
        ("change", 74, false),
        ("add", 75, true),
    ] {
        let event = unit_event(&mut older.owner, card, verb, nonce).await;
        let reply = not_kept(&mut older.owner, event.clone()).await;
        // A program has no page open, so it does not get the name.
        let expected: &[_] = if lost { &[NotKept::Unnamed] } else { &[] };
        assert_eq!(reply, expected, "{verb}");
        // The log answers a repeated event, and it does not keep the notice.
        assert_eq!(not_kept(&mut older.owner, event).await, [], "{verb}");
    }
    // The rest of the event is stored, and another page gets rows alone.
    until(&mut other, |frame, _| {
        assert!(frame.replies.is_empty() && frame.outcomes.is_empty());
        let mut deltas = frame.deltas.iter();
        deltas.any(|d| contains_value(&d.delta, text("added")))
    })
    .await;
    older.shows("lines", text("added")).await;
}

/// The name of the field goes to a page that can fetch the source of the card.
/// Nobody learns of a value in a row that they may not read.
#[tokio::test]
async fn only_an_open_page_learns_which_field_an_older_instance_does_not_keep() {
    let mut older = Older::new(&noted_earlier()).await;
    let grant = SpaceVerb::Grant(person(2), Role::Sender);
    commit(&mut older.owner, older.target, 240, grant).await;
    let lines = older.lock.views.active["entry#Card.lines"];
    let card = older.card;
    older.save(noted_later()).await;

    let described = describe_app(&mut older.owner, card).await;
    let mut exports = described.exports.iter();
    let ui = exports.find(|export| export.name == "[UI]").unwrap().id;

    let mut sender = older.server.connect(2).await;
    let sent = unit_event(&mut sender, card, "send", 70).await;
    assert_eq!(not_kept(&mut sender, sent).await, []);

    // An agent of the owner, and a browser of the owner with a limited scope.
    let scope = Scope {
        role: Ceiling::Writer,
        ..Scope::ALL
    };
    let start = now() / 1000 * 1000;
    let agent = Delegation::issue(
        &key(1),
        key(3).did().clone(),
        Some(key(99).did().clone()),
        Kind::ActsFor,
        scope.clone(),
        start,
        Some(start + 55000),
    )
    .unwrap();
    for (nonce, n, chain, scope) in [
        (71, 3, vec![agent.encode().unwrap()], None),
        (72, 1, vec![], Some(scope.encode().unwrap())),
    ] {
        let base = vec!["base".into()];
        let addr = older.server.addr;
        let (mut socket, control, _) =
            open_enrolled(addr, n, socket::browser(), chain, scope, vec![], base, None).await;
        assert!(matches!(control, Control::Welcome { .. }), "{control:?}");
        // Such a session can watch the lines of the card, but not its page.
        subscribe(&mut socket, card, lines).await;
        let fill = unit_event(&mut older.owner, card, "fill", nonce).await;
        let reply = not_kept(&mut socket, fill).await;
        assert_eq!(reply, [NotKept::Unnamed], "{n}");
    }

    // The person gets the name as soon as their browser shows the card.
    let url = format!("ws://{}/ws", older.server.addr);
    let mut page = socket::authenticate_url(url, 1).await;
    let fill = unit_event(&mut older.owner, card, "fill", 80).await;
    assert_eq!(not_kept(&mut page, fill).await, [NotKept::Unnamed]);
    let (space, instance) = (card.0.to_vec(), card.1.to_vec());
    let (mut page, _) = socket::subscription(page, space, instance, false, ui).await;
    let named = [NotKept::Named("note".into())];
    for (nonce, verb) in [(81, "fill"), (82, "send")] {
        let event = unit_event(&mut older.owner, card, verb, nonce).await;
        assert_eq!(not_kept(&mut page, event).await, named, "{verb}");
    }
    older.shows("lines", text("sent")).await;
}

/// A card that shows the list of its page does not stop a save that adds a field
/// to it. A field that the card reads cannot be taken away.
#[tokio::test]
async fn a_list_that_an_older_instance_shares_can_get_a_field() {
    for (field, added) in [
        (r#"; color:Default<string,"red">"#, ""),
        ("; note?:string", r#", note:"new""#),
    ] {
        let mut older = Older::made_by("lend", &page("", "")).await;
        invoke_unit(&mut older.owner, older.page, "put", 61).await;
        older.shows("lines", text("put")).await;
        older.save(page(field, added)).await;
        for nonce in [70, 71] {
            invoke_unit(&mut older.owner, older.page, "mark", nonce).await;
            // The line has the rank 3 at first.
            let rank = Value::number(f64::from(nonce) - 66.0);
            older.shows("lines", rank).await;
            older = older.restart().await;
        }
        // A new line has a value for the field, which the card leaves out.
        invoke_unit(&mut older.owner, older.page, "put", 72).await;
        older.shows("lines", Value::number(3.)).await;
        let page = older.page.1;
        let (rows, _) = older.stop().await.stored_by(page, "entry#Page.lines");
        assert_eq!(rows.len(), 2);
    }
    for (field, later) in [("; note:string", ""), ("; note:string", "; note:number")] {
        let value = |field: &str| match field {
            "" => "",
            "; note:string" => r#", note:"n""#,
            _ => ", note:1",
        };
        let mut older = Older::made_by("lend", &page(field, value(field))).await;
        let refused = older.try_save(page(later, value(later))).await;
        let SaveResult::Rejected { diagnostics } = refused else {
            panic!("{later}: {refused:?}")
        };
        if later.is_empty() {
            let reason = &diagnostics[0].message;
            for part in ["`Card`", "the list `lines`"] {
                assert!(reason.contains(part), "{reason}");
            }
        }
        older.server.stop().await;
    }
}

/// A person who may not read a later field does not learn when it changes.
#[tokio::test]
async fn an_older_instance_does_not_tell_that_a_later_private_field_changed() {
    let mut older = Older::made_by("lend", &page_with("", "", "", "[]")).await;
    let grant = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut older.owner, older.target, 240, grant).await;
    let secret = r#"; secret:Confidential<Default<string,"hidden">,Owner>"#;
    let saved = page_with(secret, "", "", "s.lines");
    let mark = "line.rank = 1 + line.rank; });\nconst keep";
    assert!(saved.contains(mark));
    let hides = r#"line.secret = "changed"; });
const keep"#;
    older.save(saved.replace(mark, hides)).await;
    invoke_unit(&mut older.owner, older.page, "put", 70).await;

    let view = older.view("lines");
    let reader = older.server.connect(2).await;
    let (space, card) = (older.card.0.to_vec(), older.card.1.to_vec());
    let (mut reader, first) = socket::subscription(reader, space, card, false, view).await;
    assert_value(&first.rows, text("put"));
    invoke_unit(&mut older.owner, older.page, "mark", 71).await;
    invoke_unit(&mut older.owner, older.page, "put", 72).await;
    // The first update that the reader gets is the one with the second line.
    until(&mut reader, |frame, _| {
        let mut deltas = frame.deltas.iter();
        let line = deltas.any(|d| contains_value(&d.delta, text("put")));
        assert!(line || frame.deltas.is_empty(), "{frame:?}");
        line
    })
    .await;
    let page = older.page.1;
    let (rows, fields) = older.stop().await.stored_by(page, "entry#Page.lines");
    let secrets: Vec<_> = rows
        .iter()
        .map(|row| &row.fields[&fields["secret"]])
        .collect();
    assert_eq!(secrets, [&text("changed"), &text("hidden")]);
}

/// The number of the index that the card uses stands for another key after the
/// save. Each line has the value there that the card looks for, and the line of
/// another person comes first.
#[tokio::test]
async fn an_older_instance_changes_its_own_line_after_a_save_changed_the_index() {
    let source = |field: &str, key: &str| {
        let looks = format!(
            r#"const line = s.lines.find(line => line.{key} === "first");
    if (line === undefined) s.lines.push({{text:"first", rank:7}});
    else if (line.rank > 8) s.lines.remove(line);
    else"#
        );
        let source = page_with(field, "", "", "[]");
        let each = r#"for (const line of s.lines) if (line.text === "first")"#;
        // The page looks for lines in the same way, because a card can only
        // get its list with the indexes that the page declares.
        let hands = "Card({lines:s.lines});";
        let finds = format!(
            r#"{hands}
    const first = s.lines.find(line => line.{key} === "first");
    if (first !== undefined) first.rank = 0;"#
        );
        assert!(source.contains(each) && source.contains(hands));
        source.replace(each, &looks).replace(hands, &finds)
    };
    let mut older = Older::new(&source("", "text")).await;
    let grant = SpaceVerb::Grant(person(2), Role::Writer);
    commit(&mut older.owner, older.target, 240, grant).await;
    let mut other = older.server.connect(2).await;
    invoke_unit(&mut other, older.card, "add", 60).await;
    older.call("change", 70).await;
    // One save cannot give the lines a default and index it.
    let id = r#"; id:Default<string,"first">"#;
    older.save(source(id, "text")).await;
    older.save(source(id, "id")).await;
    older.call("change", 71).await;
    older = older.restart().await;
    older.call("change", 72).await;
    older.shows("lines", text("first")).await;
    // The line has the rank 9 now, so this removes it.
    older.call("change", 73).await;
    let (rows, fields) = older.stop().await.stored("entry#Page.lines");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].fields[&fields["text"]], text("added"));
    assert_eq!(rows[0].fields[&fields["rank"]], Value::number(5.0));
}

/// A person who may not read a later field sees the lines without it, also
/// where a line of the older instance has the default of that field.
#[tokio::test]
async fn an_older_instance_keeps_a_later_private_field_from_its_readers() {
    async fn lines(older: &Older) -> FirstMessage {
        let view = older.view("lines");
        let mut reader = older.server.connect(2).await;
        match read(&mut reader, older.card, view, vec![], None).await {
            ServerMessage::First(first) => first,
            other => panic!("{other:?}"),
        }
    }
    async fn older(first: &str) -> Older {
        let mut older = Older::new(&page_with("", "", "", first)).await;
        let grant = SpaceVerb::Grant(person(2), Role::Reader);
        commit(&mut older.owner, older.target, 240, grant).await;
        older
    }
    let mut full = older(r#"[{text:"first", rank:7}]"#).await;
    let before = lines(&full).await;
    assert_value(&before.rows, text("first"));
    let secret = "; secret?:Confidential<string,Owner>";
    full.save(page_with(secret, "", "", "s.lines")).await;
    let after = lines(&full).await;
    assert_eq!(after.rows, before.rows);
    assert_eq!(after.dictionaries, before.dictionaries);

    // The save also gives the default to the lines that exist. The other card
    // has the same lines without such a field.
    for first in ["[]", r#"[{text:"first", rank:7}]"#] {
        let mut plain = older(first).await;
        plain.call("add", 70).await;
        let plain = lines(&plain).await;
        let mut card = older(first).await;
        let secret = r#"; secret:Confidential<Default<string,"hidden">,Owner>"#;
        card.save(page_with(secret, "", "", "s.lines")).await;
        card.call("add", 70).await;
        let added = lines(&card).await;
        assert_value(&added.rows, text("added"));
        assert_eq!(added.dictionaries.labels, plain.dictionaries.labels);
        for bytes in [&added.rows, &added.support_rows] {
            assert!(!contains_value(bytes, text("hidden")));
        }
        let (rows, fields) = card.stop().await.stored("entry#Page.lines");
        // Each read adds the rule of the field, so no line stores it (LIFE-6).
        let secret = fields["secret"];
        for row in rows {
            assert_eq!(row.fields[&secret], text("hidden"));
            assert_eq!(row.field_labels[&secret], 0);
        }
    }
}

/// Whether a person receives `text` from an output. A withheld value can close
/// the output.
async fn receives(server: &Server, person: u8, target: Space, view: u32, text: &str) -> bool {
    let mut reader = server.connect(person).await;
    match read(&mut reader, target, view, vec![], None).await {
        ServerMessage::First(shown) => {
            let mut parts = [&shown.rows, &shown.support_rows].into_iter();
            parts.any(|bytes| super::stricter_labels::holds(bytes, text))
        }
        ServerMessage::Refusal(_) => false,
        other => panic!("{other:?}"),
    }
}

/// Its own version declares the rule of the field, also after a save removed
/// the field. The rule holds in a list, in a search and in what a handler made
/// of the value.
#[tokio::test]
async fn an_older_instance_keeps_its_own_private_default_from_its_readers() {
    // A new instance cannot get lines that have such a field, so the card
    // starts without any.
    fn source(field: &str, value: &str) -> String {
        let private = r#"Confidential<Default<string,"none">,Owner>"#;
        let own = format!("; copied:{private}; plain:{private}");
        let mut source = page_with(field, "", &own, "s.lines");
        let outputs = format!(
            r#"own:s.lines.map(line=>"own " + {value}).join(","),
    hits:searchText(s.lines, "added", {{fields:line=>[line.text]}}).map(({{row:line}})=>"hit " + {value}), whole:s.lines,"#
        );
        let copies = format!(
            r#"const line = s.lines.find(line => line.text === "added");
    if (line !== undefined) s.copied = {value} + "!";
"#
        );
        for (at, with) in [
            ("{handler,", "{handler,searchText,"),
            (
                "CardInput = {lines:Line[];",
                "CardInput = {lines:Default<Line[],[]>;",
            ),
            ("Card({lines:s.lines})", "Card({})"),
            (
                "whole:Line[];",
                "own:Confidential<string,Owner>; hits:Confidential<string[],Owner>; whole:Line[];",
            ),
            ("whole:s.lines,", &outputs),
            ("rank:5 });", r#"rank:5 }); s.plain = "public";"#),
            (COUNTS, &copies),
        ] {
            assert!(source.contains(at), "{at}");
            source = source.replace(at, with);
        }
        source
    }
    let secret = r#"; secret:Confidential<Default<string,"hidden">,Owner>"#;
    let mut card = Older::new(&source(secret, "line.secret")).await;
    card.call("add", 70).await;
    let grant = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut card.owner, card.target, 240, grant).await;
    let outputs = [("own", "own hidden"), ("hits", "hit hidden")]
        .map(|(name, text)| (card.lock.views.active[&format!("entry#Card.{name}")], text));
    for removed in [false, true] {
        if removed {
            card.save(source("", r#""-""#)).await;
        }
        for (view, text) in outputs {
            for (person, shown) in [(1, true), (2, false)] {
                let received = receives(&card.server, person, card.card, view, text).await;
                assert_eq!(
                    received, shown,
                    "{text}, person {person}, removed: {removed}"
                );
            }
        }
    }
    card.call("change", 71).await;
    // The save retired the card's name. Its own fields still have the numbers
    // that the lock gave them when the page created the card.
    let made = card.made.clone();
    let stopped = card.stop().await;
    let (rows, fields) = stopped.stored_with(&made, stopped.card, "entry#Card/PerSpace");
    let store = Store::open(stopped.space.join("space.sqlite")).unwrap();
    let labels = LabelStore::open(&store).unwrap();
    // The copy keeps the rule of its source. The other text has no rule but the
    // one of its field, which no row stores.
    for (name, value, open) in [("copied", "hidden!", false), ("plain", "public", true)] {
        let field = fields[name];
        assert_eq!(rows[0].fields[&field], text(value));
        let label = labels.class_shape(rows[0].field_labels[&field]).unwrap();
        assert_eq!(label.confidentiality().is_empty(), open, "{name}");
    }
}

/// A card that requires a field keeps working in its own list after a save made
/// the field optional. A card that borrows the page's list stops such a save,
/// because the page could then add a line without the value.
#[tokio::test]
async fn a_field_that_an_older_instance_requires_can_become_optional() {
    // The card shows the field.
    let source = |field: &str, value: &str, shown: &str| {
        page(field, value)
            .replace(
                "lines:{text:string; rank:number}[]",
                "lines:{text:string; rank:number; note:string}[]",
            )
            .replace(
                "rank:line.rank}))",
                &format!("rank:line.rank, note:{shown}}}))"),
            )
    };
    let required = source("; note:string", r#", note:"kept""#, "line.note");
    let optional = source("; note?:string", "", r#"line.note ?? "none""#);
    assert!(required.contains("note:line.note}"));
    let mut older = Older::new(&required).await;
    older.save(optional.clone()).await;
    for nonce in [70, 80] {
        older.shows("lines", text("kept")).await;
        older.call("add", nonce).await;
        older.shows("lines", text("added")).await;
        older.call("change", nonce + 1).await;
        // The first line has the rank 7 before.
        let rank = Value::number(f64::from(nonce / 10 + 1));
        older.shows("lines", rank).await;
        older = older.restart().await;
    }
    let (rows, fields) = older.stop().await.stored("entry#Page.lines");
    assert_eq!(rows.len(), 3);
    for row in rows {
        assert_eq!(row.fields[&fields["note"]], text("kept"));
    }

    let mut older = Older::made_by("lend", &required).await;
    let SaveResult::Rejected { diagnostics } = older.try_save(optional).await else {
        panic!("the card would get lines without a value")
    };
    let reason = &diagnostics[0].message;
    for part in ["`Card`", "the list `lines`"] {
        assert!(reason.contains(part), "{reason}");
    }
    older.call("change", 70).await;
    older.shows("turns", Value::number(1.)).await;
    older.server.stop().await;
}
