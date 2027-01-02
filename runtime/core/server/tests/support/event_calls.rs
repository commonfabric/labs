//! Calls that one event makes to instances of its own space. They commit together
//! with the event, and each value and each choice keeps its label on the way.

use super::{
    cross_space_verbs::{holds, refused},
    instance_bindings::{fork_now, instance, pattern, protect},
    older_fields::Older,
    part_lookups, *,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_ir::identity::Id;
use commonfabric_core_protocol::argument::Argument;

const SHELF: &str = r#"
import {
    handler, pattern, type Confidential, type Default, type InstanceRef, type PatternState,
    type RequiresOwner, type Verb,
} from "@commonfabric/pattern-language";
type Owner = readonly [{type: "https://commonfabric.org/cfc/atom/User"; subject: "OWNER"}];
interface Noting { note: Verb<{text: string}> }
interface Drawn { label: string }
type State = {
    notes: Default<{text: string}[], []>;
    drawers: Default<{drawer: InstanceRef<Drawn>}[], []>;
    secret: Confidential<Default<string, "empty">, Owner>;
};
const Drawer = pattern((s: PatternState<{label: Default<string, "Drawer">}>) => ({label: s.label}));
const note = handler<{text: string}, State>(({text}, s) => { s.notes.push({text}); });
const copy = handler<{source: InstanceRef<{notes: string}>}, State>(({source}, s) => {
    s.notes.push({text: source.notes});
});
const sign = handler<RequiresOwner<{text: string}>, State>(({text}, s) => {
    s.notes.push({text});
});
const keep = handler<{text: Confidential<string, Owner>}, State>(({text}, s) => { s.secret = text; });
const pass = handler<{text: string; to: InstanceRef<Noting>}, State>(({text, to}, s) => {
    s.notes.push({text: "passed " + text});
    to.note({text});
    s.notes.push({text: "done"});
});
const extend = handler<{text: string}, State>(({text}, s) => {
    const drawer: InstanceRef<Drawn> = Drawer({});
    s.drawers.push({drawer});
    s.notes.push({text});
});
const refuse = handler<{text: string}, State>(({text}, s) => {
    s.notes.push({text});
    throw new Error("The shelf is full.");
});
const spin = handler<{text: string}, State>(({text}, s) => {
    let turns = 0;
    while (turns < 1e9) turns = turns + 1;
    s.notes.push({text});
});
export const Page = pattern((s: PatternState<State>) => ({
    note: note(s), sign: sign(s), keep: keep(s), pass: pass(s), extend: extend(s),
    refuse: refuse(s), spin: spin(s), copy: copy(s),
    notes: `[${s.notes.map(item => item.text).join(", ")}]`,
    drawers: s.drawers.map(row => row.drawer.label).join(", "),
    secret: s.secret,
}));
"#;

const BOARD: &str = r#"
import {
    handler, pattern, type Confidential, type Default, type InstanceRef, type PatternState,
    type RequiresOwner, type Verb,
} from "@commonfabric/pattern-language";
type Owner = readonly [{type: "https://commonfabric.org/cfc/atom/User"; subject: "OWNER"}];
type Words = Verb<{text: string}>;
interface Noting { note: Words }
interface Notes { notes: string }
interface Shelf {
    copy: Verb<{source: InstanceRef<Notes>}>;
    note: Words; sign: Words; keep: Words; extend: Words; refuse: Words; spin: Words;
    pass: Verb<{text: string; to: InstanceRef<Noting>}>;
}
type State = {
    a: InstanceRef<Shelf>;
    b: InstanceRef<Shelf>;
    target: InstanceRef<Noting>;
    source: InstanceRef<Notes>;
    marks: Default<{text: string}[], []>;
    slips: Default<{slip: InstanceRef<Written>}[], []>;
};
interface Written { note: Words; sign: Words; fail: Words; shown: string }
type SlipState = {lines: Default<{text: string}[], []>; prefix: Default<string, "">};
const line = handler<{text: string}, SlipState>(({text}, s) => {
    const row = s.lines.find(line => line.text === "start");
    if (row !== undefined) row.text = "edited";
    s.lines.push({text: s.prefix + text});
});
const sign = handler<RequiresOwner<{text: string}>, SlipState>(({text}, s) => {
    s.lines.push({text});
});
const fail = handler<{text: string}, SlipState>(({text}, s) => {
    s.lines.push({text});
    throw new Error("The slip is full.");
});
const Slip = pattern((s: PatternState<SlipState>) => ({
    note: line(s), sign: sign(s), fail: fail(s),
    shown: s.lines.map(row => row.text).join(", "),
}));
const several = handler<void, State>((_, s) => {
    s.a.note({text: "one"});
    s.marks.push({text: "marked"});
    s.b.note({text: "two"});
    s.a.note({text: "three"});
});
const copy = handler<void, State>((_, s) => { s.a.copy({source: s.source}); });
const chain = handler<void, State>((_, s) => { s.a.pass({text: "on", to: s.target}); });
const back = handler<{me: InstanceRef<Noting>}, State>(({me}, s) => {
    s.marks.push({text: "before"});
    s.a.pass({text: "back", to: me});
});
const note = handler<{text: string}, State>(({text}, s) => {
    s.marks.push({text: `${text} after ${s.marks.length}`});
});
const make = handler<void, State>((_, s) => {
    const first: InstanceRef<Written> = Slip({});
    const second: InstanceRef<Written> = Slip({});
    s.slips.push({slip: first});
    s.slips.push({slip: second});
});
const fresh = handler<void, State>((_, s) => {
    const slip: InstanceRef<Written> = Slip({prefix: "a ", lines: [{text: "start"}]});
    s.slips.push({slip});
    slip.note({text: "fresh"});
    slip.note({text: "second"});
});
const freshFail = handler<void, State>((_, s) => {
    const slip: InstanceRef<Written> = Slip({});
    s.slips.push({slip});
    slip.note({text: "first"});
    slip.fail({text: "fail"});
});
const freshSign = handler<void, State>((_, s) => {
    const slip: InstanceRef<Written> = Slip({});
    s.slips.push({slip});
    slip.sign({text: "signed"});
});
const freshRelay = handler<{text: string}, State>(({text}, s) => {
    const slip: InstanceRef<Written> = Slip({});
    s.slips.push({slip});
    slip.note({text});
});
const every = handler<void, State>((_, s) => {
    for (const row of s.slips) row.slip.note({text: "every"});
    s.a.extend({text: "extended"});
});
const closed = handler<void, State>((_, s) => {
    s.a.note({text: "open"});
    s.marks.push({text: "marked"});
    s.b.sign({text: "signed"});
});
const failing = handler<void, State>((_, s) => {
    s.a.note({text: "open"});
    s.marks.push({text: "marked"});
    s.b.refuse({text: "full"});
});
const endless = handler<void, State>((_, s) => {
    s.a.note({text: "open"});
    s.b.spin({text: "spun"});
});
const chosenNote = handler<{to: InstanceRef<Shelf>}, State>(({to}) => {
    to.note({text: "chosen"});
});
const chosenKeep = handler<{to: InstanceRef<Shelf>}, State>(({to}) => {
    to.keep({text: "chosen"});
});
const relayNote = handler<{text: string}, State>(({text}, s) => { s.a.note({text}); });
const relayKeep = handler<{text: string}, State>(({text}, s) => { s.a.keep({text}); });
export const Page = pattern((s: PatternState<State>) => ({
    several: several(s), chain: chain(s), back: back(s), note: note(s), make: make(s), fresh: fresh(s),
    freshFail: freshFail(s), freshSign: freshSign(s), freshRelay: freshRelay(s),
    slips: `[${s.slips.map(row => row.slip.shown).join(" / ")}]`,
    every: every(s), closed: closed(s), failing: failing(s), endless: endless(s),
    copy: copy(s), chosenNote: chosenNote(s),
    chosenKeep: chosenKeep(s), relayNote: relayNote(s), relayKeep: relayKeep(s),
    marks: `[${s.marks.map(item => item.text).join(", ")}]`,
}));
"#;

/// A page and a sheet that it lends its list to. Each changes the same rows.
const LENDER: &str = r#"
import {
    handler, pattern, searchText, type Default, type InstanceRef, type PatternState, type Verb,
} from "@commonfabric/pattern-language";
interface Line { text: string; count: number }
interface Counting { bump: Verb<void>; drop: Verb<void>; add: Verb<void> }
type Lent = {lines: Line[]};
const bump = handler<void, Lent>((_, s) => {
    for (const line of s.lines) line.count = line.count + 1;
});
const drop = handler<void, Lent>((_, s) => {
    for (const line of s.lines) s.lines.remove(line);
});
const add = handler<void, Lent>((_, s) => {
    s.lines.push({text: `sheet ${s.lines.length}`, count: 10});
});
const Sheet = pattern((s: PatternState<Lent>) => ({bump: bump(s), drop: drop(s), add: add(s)}));
type State = {lines: Line[]; sheets: Default<{sheet: InstanceRef<Counting>}[], []>};
const lend = handler<void, State>((_, s) => {
    const sheet: InstanceRef<Counting> = Sheet({lines: s.lines});
    s.sheets.push({sheet});
});
const own = handler<void, State>((_, s) => {
    s.lines.push({text: `own ${s.lines.length}`, count: 0});
});
const both = handler<void, State>((_, s) => {
    s.lines.push({text: "new", count: 100});
    for (const line of s.lines) line.count = line.count + 1;
    for (const row of s.sheets) {
        row.sheet.add();
        row.sheet.bump();
        row.sheet.bump();
    }
});
const clear = handler<void, State>((_, s) => {
    s.lines.push({text: "lost", count: 0});
    for (const line of s.lines) line.count = line.count + 1;
    for (const row of s.sheets) row.sheet.drop();
});
export const Page = pattern((s: PatternState<State>) => ({
    lend: lend(s), own: own(s), both: both(s), clear: clear(s),
    shown: `[${s.lines.map(line => `${line.text}: ${line.count}`).join(", ")}]`,
    found: searchText(s.lines, "own", {fields: line => [line.text]}).length,
}));
"#;

/// A board whose rule calls a shelf and writes a row.
const RULE: &str = r#"
import {
    handler, once, pattern, type Default, type InstanceRef, type PatternState, type Verb,
} from "@commonfabric/pattern-language";
interface Shelf { note: Verb<{text: string}> }
type State = {
    shelf: InstanceRef<Shelf>;
    ready: Default<boolean, false>;
    marks: Default<{text: string}[], []>;
};
const start = handler<void, State>((_, s) => { s.ready = true; });
const tell = handler<{text: string}, State>(({text}, s) => {
    s.shelf.note({text});
    s.marks.push({text: "told"});
});
export const Page = pattern((s: PatternState<State>) => {
    const telling = tell(s);
    const sent = once(telling, s.ready ? {text: "ready"} : undefined);
    return {
        start: start(s), telling, pending: sent.pending,
        marks: `[${s.marks.map(item => item.text).join(", ")}]`,
    };
});
"#;

pub(super) const OWNER: u8 = 1;
pub(super) const OTHER: u8 = 2;

/// A board that refers to two shelves, in a space where another person can write.
struct Shelves {
    dir: tempfile::TempDir,
    server: Server,
    space: Space,
    shelf: PlanLock,
    lock: PlanLock,
    board: Space,
    a: Space,
    b: Space,
    next: u8,
}

impl Shelves {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let (mut owner, space) = setup(&server).await;
        let writer = SpaceVerb::Grant(person(OTHER), Role::Writer);
        commit(&mut owner, space, 10, writer).await;
        let own = |source: &str| source.replace("OWNER\"", &format!("{}\"", did(&id(OWNER))));
        let shelf = pattern(&mut owner, space, &own(SHELF), 11).await;
        let a = instance(&mut owner, space, &shelf, 12, &[]).await;
        let b = instance(&mut owner, space, &shelf, 13, &[]).await;
        let lock = pattern(&mut owner, space, &own(BOARD), 14).await;
        let inputs = [
            ("a", Value::Ref(a.1)),
            ("b", Value::Ref(b.1)),
            ("target", Value::Ref(b.1)),
            ("source", Value::Ref(b.1)),
        ];
        let board = instance(&mut owner, space, &lock, 15, &inputs).await;
        Self {
            dir,
            server,
            space,
            shelf,
            lock,
            board,
            a,
            b,
            next: 20,
        }
    }

    async fn call(&mut self, caller: u8, verb: &str) -> FrameMessage {
        let mut caller = self.server.connect(caller).await;
        self.next += 1;
        let event = unit_event(&mut caller, self.board, verb, self.next).await;
        instance_bindings::invoke_when_free(&mut caller, event).await
    }

    async fn commits(&mut self, verb: &str) {
        let reply = self.call(OWNER, verb).await;
        let outcome = &reply.outcomes[0].kind;
        assert_eq!(refused(outcome), None, "{verb}: {reply:?}");
        assert_eq!(result(&reply), &Value::Unit, "{verb}: {reply:?}");
    }

    async fn shows(&self, viewer: u8, on: Space, name: &str, expected: &str) {
        let lock = if on == self.board {
            &self.lock
        } else {
            &self.shelf
        };
        let view = lock.views.active[&format!("entry#Page.{name}")];
        let mut viewer = self.server.connect(viewer).await;
        let shown = rows(&mut viewer, on, view, None).await;
        assert!(
            holds(&shown, expected),
            "{name} has no {expected:?}: {}",
            String::from_utf8_lossy(&shown)
        );
    }

    async fn hides(&self, viewer: u8, on: Space, name: &str) {
        let view = self.shelf.views.active[&format!("entry#Page.{name}")];
        let mut viewer = self.server.connect(viewer).await;
        let shown = read(&mut viewer, on, view, vec![], None).await;
        assert!(matches!(shown, ServerMessage::Refusal(_)), "{shown:?}");
    }

    /// Nothing of the event is stored in any of the instances.
    async fn unchanged(&self) {
        self.shows(OWNER, self.a, "notes", "[]").await;
        self.shows(OWNER, self.b, "notes", "[]").await;
        self.shows(OWNER, self.board, "marks", "[]").await;
        self.shows(OWNER, self.a, "secret", "empty").await;
        self.shows(OWNER, self.b, "secret", "empty").await;
    }
}

#[tokio::test]
async fn several_calls_and_a_write_commit_together() {
    let mut shelves = Shelves::new().await;
    shelves.commits("several").await;
    shelves
        .shows(OTHER, shelves.a, "notes", "[one, three]")
        .await;
    shelves.shows(OTHER, shelves.b, "notes", "[two]").await;
    shelves
        .shows(OTHER, shelves.board, "marks", "[marked]")
        .await;
    shelves.server.stop().await;
}

/// Another person who has a called instance open sees what the calls changed there.
#[tokio::test]
async fn an_open_page_of_a_called_instance_shows_the_calls() {
    let mut shelves = Shelves::new().await;
    let view = shelves.shelf.views.active["entry#Page.notes"];
    let url = format!("ws://{}/ws", shelves.server.addr);
    let viewer = socket::authenticate_url(url, OTHER).await;
    let (space, instance) = (shelves.a.0.to_vec(), shelves.a.1.to_vec());
    let (mut viewer, _) = socket::subscription(viewer, space, instance, false, view).await;
    shelves.commits("several").await;
    let ServerMessage::Frame(update) = socket::receive(&mut viewer).await else {
        panic!("expected a change of the open page")
    };
    assert_eq!(update.deltas.len(), 1);
    assert!(holds(&update.deltas[0].delta, "[one, three]"), "{update:?}");
    shelves.server.stop().await;
}

/// The writes of a handler come before the calls that it makes, and a called verb
/// reads what its instance has at that point.
#[tokio::test]
async fn a_called_verb_calls_another_instance_and_its_caller() {
    let mut shelves = Shelves::new().await;
    shelves.commits("chain").await;
    shelves
        .shows(OTHER, shelves.a, "notes", "[passed on, done]")
        .await;
    shelves.shows(OTHER, shelves.b, "notes", "[on]").await;

    let mut owner = shelves.server.connect(OWNER).await;
    let me = vec![("me", Argument::Handle(shelves.board.1))];
    let reply = part_lookups::verb_reply(&mut owner, shelves.board, "back", 60, me).await;
    assert_eq!(refused(&reply.outcomes[0].kind), None, "{reply:?}");
    shelves
        .shows(
            OTHER,
            shelves.a,
            "notes",
            "[passed on, done, passed back, done]",
        )
        .await;
    shelves
        .shows(OTHER, shelves.board, "marks", "[before, back after 1]")
        .await;
    shelves.server.stop().await;
}

#[tokio::test]
async fn a_new_instance_runs_with_its_inputs_and_keeps_each_call() {
    let mut shelves = Shelves::new().await;
    shelves.commits("fresh").await;
    shelves
        .shows(OTHER, shelves.board, "slips", "[edited, a fresh, a second]")
        .await;
    shelves.commits("every").await;
    shelves
        .shows(
            OTHER,
            shelves.board,
            "slips",
            "[edited, a fresh, a second, a every]",
        )
        .await;
    shelves.server.stop().await;
}

#[tokio::test]
async fn an_event_creates_several_instances_and_calls_each_of_them() {
    let mut shelves = Shelves::new().await;
    shelves.commits("make").await;
    shelves.commits("every").await;
    shelves.shows(OTHER, shelves.a, "notes", "[extended]").await;
    shelves.shows(OTHER, shelves.a, "drawers", "Drawer").await;
    shelves.server.stop().await;
}

/// The page and the sheet write to one list, and each sees what the other did before.
#[tokio::test]
async fn an_event_changes_a_shared_list_from_two_instances() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let lock = pattern(&mut owner, space, LENDER, 11).await;
    let page = instance(&mut owner, space, &lock, 12, &[]).await;
    let view = lock.views.active["entry#Page.shown"];
    let mut n = 20;
    for (verb, expected) in [
        ("own", "[own 0: 0]"),
        ("lend", "[own 0: 0]"),
        ("both", "[own 0: 3, new: 103, sheet 2: 12]"),
        (
            "both",
            "[own 0: 6, new: 106, sheet 2: 15, new: 103, sheet 4: 12]",
        ),
        ("clear", "[]"),
        ("own", "[own 0: 0]"),
    ] {
        n += 1;
        invoke_unit(&mut owner, page, verb, n).await;
        let shown = rows(&mut owner, page, view, None).await;
        assert!(
            holds(&shown, expected),
            "{verb}: {}",
            String::from_utf8_lossy(&shown)
        );
    }
    // The sheets run another plan of the page's lineage, which searches nothing. A
    // read would build the index of the page again.
    invoke_unit(&mut owner, page, "both", 40).await;
    server.stop().await;
    let path = instance_bindings::database(dir.path(), space.0);
    let store = commonfabric_core_store::binding::Store::open(path).unwrap();
    let sites = store.read(|s| {
        let lineage = s.instance(Id::from_bytes(page.1))?.unwrap().lineage;
        s.published_text_sites(&lineage.0)
    });
    assert_eq!(sites.unwrap().len(), 1);
}

/// A page and two sheets that share its list. They change the same rows, texts and
/// personal values.
const SHARED: &str = r#"
import {
    handler, pattern, type Default, type InstanceRef, type PatternState, type PerUser, type Text,
    type Verb,
} from "@commonfabric/pattern-language";
interface Line {
    name: string;
    count: number;
    done: PerUser<Default<boolean, false>>;
    body: Default<Text, "">;
}
interface Marking { add: Verb<void>; bump: Verb<void>; edit: Verb<void>; drop: Verb<void> }
type Lent = {lines: Line[]};
const add = handler<void, Lent>((_, s) => {
    s.lines.push({name: `row ${s.lines.length}`, count: 1, done: true});
});
const bump = handler<void, Lent>((_, s) => {
    for (const line of s.lines) line.count = line.count + 1;
});
const edit = handler<void, Lent>((_, s) => {
    for (const line of s.lines) line.body = `${line.body}s${line.count}`;
});
const drop = handler<void, Lent>((_, s) => {
    for (const line of s.lines) if (line.name === "brief") s.lines.remove(line);
});
const Sheet = pattern((s: PatternState<Lent>) => ({
    add: add(s), bump: bump(s), edit: edit(s), drop: drop(s),
}));
type State = {
    lines: Line[];
    sheets: Default<{sheet: InstanceRef<Marking>}[], []>;
    last?: InstanceRef<Marking>;
};
const lend = handler<void, State>((_, s) => {
    const sheet: InstanceRef<Marking> = Sheet({lines: s.lines});
    s.sheets.push({sheet});
});
const mark = handler<void, State>((_, s) => {
    const last: InstanceRef<Marking> = Sheet({lines: s.lines});
    s.last = last;
});
const turns = handler<void, State>((_, s) => {
    const last = s.last;
    if (last === undefined) return;
    for (const row of s.sheets) row.sheet.bump();
    last.add();
    for (const row of s.sheets) row.sheet.bump();
});
const write = handler<void, State>((_, s) => {
    const last = s.last;
    if (last === undefined) return;
    for (const line of s.lines) line.body = `${line.body}p`;
    for (const row of s.sheets) row.sheet.edit();
    last.edit();
    last.bump();
    for (const row of s.sheets) row.sheet.edit();
});
const passing = handler<void, State>((_, s) => {
    const last = s.last;
    if (last === undefined) return;
    s.lines.push({name: "brief", count: 1, done: false});
    for (const row of s.sheets) row.sheet.edit();
    last.drop();
});
export const Page = pattern((s: PatternState<State>) => ({
    lend: lend(s), mark: mark(s), turns: turns(s), write: write(s), passing: passing(s),
    shown: `[${s.lines.map(line =>
        `${line.name} ${line.count} ${line.done ? "done" : "open"} ${line.body}`).join(", ")}]`,
}));
"#;

/// A row keeps what its creator put into it when an instance that the event called
/// before changes it, and the edits of a text apply in the order of the runs.
#[tokio::test]
async fn an_event_changes_one_new_row_and_one_text_from_several_instances() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let lock = pattern(&mut owner, space, SHARED, 11).await;
    let page = instance(&mut owner, space, &lock, 12, &[]).await;
    let view = lock.views.active["entry#Page.shown"];
    for (n, verb, expected) in [
        (21, "lend", "[]"),
        (22, "mark", "[]"),
        (23, "turns", "[row 0 2 done ]"),
        (24, "write", "[row 0 3 done ps2s2s3]"),
        (25, "turns", "[row 0 5 done ps2s2s3, row 1 2 done ]"),
        (26, "passing", "[row 0 5 done ps2s2s3s5, row 1 2 done s2]"),
    ] {
        invoke_unit(&mut owner, page, verb, n).await;
        let shown = rows(&mut owner, page, view, None).await;
        assert!(
            holds(&shown, expected),
            "{verb}: {}",
            String::from_utf8_lossy(&shown)
        );
    }
    server.stop().await;
}

/// A card that keeps its version after a save added a field to the lines that it
/// shares with its page.
const VERSIONS: &str = r#"
import {
    handler, pattern, UI, type Default, type InstanceRef, type JSX, type PatternState, type Verb,
} from "@commonfabric/pattern-language";
interface Bare {}
interface Line { name: string; rank: number FIELD }
interface Growing { grow: Verb<{card: InstanceRef<Raising>}>; rate: Verb<void> }
interface Raising { raise: Verb<void> }
interface Shown { lines: {name: string; rank: number}[]; [UI]: JSX.Element }
type Lent = {lines: Line[]};
const raise = handler<void, Lent>((_, s) => {
    for (const line of s.lines) line.rank = line.rank + 1;
});
const ask = handler<{page: InstanceRef<Growing>; me: InstanceRef<Raising>}, Lent>(({page, me}) => {
    page.grow({card: me});
});
const add = handler<{page: InstanceRef<Growing>}, Lent>(({page}, s) => {
    s.lines.push({name: "card", rank: 10 VALUE});
    page.rate();
});
export const Card = pattern<Lent, Shown & Raising & {
    ask: Verb<{page: InstanceRef<Growing>; me: InstanceRef<Raising>}>;
    add: Verb<{page: InstanceRef<Growing>}>;
}>((s: PatternState<Lent>) => ({
    raise: raise(s), ask: ask(s), add: add(s),
    lines: s.lines.map(line => ({name: line.name, rank: line.rank})), [UI]: <p>card</p>,
}));
type State = {lines: Line[]; cards: Default<{piece: InstanceRef<Bare>}[], []>};
const lend = handler<void, State>((_, s) => {
    const piece: InstanceRef<Bare> = Card({lines: s.lines});
    s.cards.push({piece});
});
const grow = handler<{card: InstanceRef<Raising>}, State>(({card}, s) => {
    s.lines.push({name: "page", rank: 1 VALUE});
    card.raise();
});
const rate = handler<void, State>((_, s) => {
    for (const line of s.lines) { line.rank = line.rank + 100; line.name = SHOWN; }
});
export const Page = pattern((s: PatternState<State>) => ({
    lend: lend(s), grow: grow(s), rate: rate(s),
    shown: `[${s.lines.map(line => `${SHOWN}: ${line.rank}`).join(", ")}]`,
    [UI]: <main>page</main>,
}));
"#;

fn version(field: &str, value: &str, shown: &str) -> String {
    let source = VERSIONS.replace("FIELD", field).replace("VALUE", value);
    source.replace("SHOWN", shown)
}

/// The page writes a field that the version of its card does not have, and the card
/// makes a line without it. Both change the line in the same event.
#[tokio::test]
async fn two_versions_change_one_new_row_in_an_event() {
    let mut older = Older::made_by("lend", &version("", "", "line.name")).await;
    let shown = "`${line.name} ${line.color}`";
    let later = version(
        r#"; color: Default<string, "red">"#,
        r#", color: "blue""#,
        shown,
    );
    older.save(later).await;
    let (page, card) = (older.page, older.card);
    let view = older.lock.views.active["entry#Page.shown"];
    let me = ("me", Argument::Handle(card.1));
    let to = || ("page", Argument::Handle(page.1));
    for (n, verb, arguments, expected) in [
        (70, "ask", vec![to(), me], "[page blue: 2]"),
        (
            71,
            "add",
            vec![to()],
            "[page blue blue: 102, card red red: 110]",
        ),
    ] {
        // A session can name only an instance that it has seen.
        rows(&mut older.owner, page, view, None).await;
        let reply = part_lookups::verb_reply(&mut older.owner, card, verb, n, arguments).await;
        let refusal = refused(&reply.outcomes[0].kind);
        assert_eq!(refusal, None, "{verb}: {reply:?}");
        let shown = rows(&mut older.owner, page, view, None).await;
        assert!(
            holds(&shown, expected),
            "{verb}: {}",
            String::from_utf8_lossy(&shown)
        );
    }
    older.stop().await;
}

/// A rule runs as the creator of its instance, who can also call the shelf.
#[tokio::test]
async fn an_event_of_a_rule_calls_an_instance_and_writes_a_row() {
    let shelves = Shelves::new().await;
    let mut owner = shelves.server.connect(OWNER).await;
    let lock = pattern(&mut owner, shelves.space, RULE, 60).await;
    let shelf = [("shelf", Value::Ref(shelves.a.1))];
    let board = instance(&mut owner, shelves.space, &lock, 61, &shelf).await;
    let mut other = shelves.server.connect(OTHER).await;
    invoke_unit(&mut other, board, "start", 62).await;
    let view = lock.views.active["entry#Page.marks"];
    let told = async {
        while !holds(&rows(&mut other, board, view, None).await, "[told]") {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    };
    let limit = std::time::Duration::from_secs(20);
    timeout(limit, told).await.expect("The rule ran");
    shelves.shows(OTHER, shelves.a, "notes", "[ready]").await;
    shelves.server.stop().await;
}

/// Nothing is stored if one of the called verbs does not admit the person, fails,
/// or uses up what the whole event may compute.
#[tokio::test]
async fn an_event_stores_nothing_if_one_call_fails() {
    let mut shelves = Shelves::new().await;
    for (caller, verb, class) in [
        (OTHER, "closed", ReasonClass::Role(Role::Owner)),
        (OWNER, "failing", ReasonClass::Handler),
        (OWNER, "endless", ReasonClass::Budget),
        (OTHER, "freshSign", ReasonClass::Role(Role::Owner)),
        (OWNER, "freshFail", ReasonClass::Handler),
    ] {
        let reply = shelves.call(caller, verb).await;
        let refusal = refused(&reply.outcomes[0].kind);
        assert_eq!(refusal, Some(class), "{verb}: {reply:?}");
        shelves.unchanged().await;
        shelves.shows(OWNER, shelves.board, "slips", "[]").await;
    }
    shelves.server.stop().await;
    let path = instance_bindings::database(shelves.dir.path(), shelves.space.0);
    let store = commonfabric_core_store::binding::Store::open(path).unwrap();
    let others = store
        .read(|s| {
            let board = s.instance(Id::from_bytes(shelves.board.1))?.unwrap();
            assert_eq!(board.owner, None);
            s.other_instance_owners(board.lineage, shelves.board.1)
        })
        .unwrap();
    assert!(others.is_empty());
}

/// A person who may not know of one receiver gets the answer for an instance that
/// does not exist, and nothing is stored in the others.
#[tokio::test]
async fn an_event_stores_nothing_if_the_person_may_not_read_one_receiver() {
    let mut shelves = Shelves::new().await;
    shelves.server.stop().await;
    protect(shelves.dir.path(), shelves.b);
    shelves.server = Server::start(shelves.dir.path(), 99).await;
    let reply = shelves.call(OTHER, "several").await;
    let refusal = refused(&reply.outcomes[0].kind);
    assert_eq!(refusal, Some(ReasonClass::NotFound), "{reply:?}");
    shelves.shows(OTHER, shelves.a, "notes", "[]").await;
    shelves.shows(OTHER, shelves.board, "marks", "[]").await;
    shelves.server.stop().await;
}

impl Shelves {
    /// The two calls and the board's own write are visible together on the branch.
    async fn rehearse(&self, branch: u64) {
        let mut owner = self.server.connect(OWNER).await;
        let request = unit_event(&mut owner, self.board, "several", 61).await;
        let event = ClientMessage::Event(request).encode_scoped(Some(branch));
        let reply = exchange(&mut owner, event.unwrap()).await;
        let (reply, _) = FrameMessage::decode_batch(&reply).unwrap();
        assert_eq!(result(&reply), &Value::Unit, "{reply:?}");
        for (app, lock, name, value) in [
            (self.a, &self.shelf, "notes", "[one, three]"),
            (self.b, &self.shelf, "notes", "[two]"),
            (self.board, &self.lock, "marks", "[marked]"),
        ] {
            let view = lock.views.active[&format!("entry#Page.{name}")];
            let shown = rows(&mut owner, app, view, Some(branch)).await;
            assert!(holds(&shown, value), "{name} has no {value}");
        }
        self.unchanged().await;
    }

    async fn merge(&self, branch: u64) -> FrameMessage {
        let mut owner = self.server.connect(OWNER).await;
        let merge = event(
            self.space,
            62,
            SpaceVerbId::Merge,
            one(branch.to_le_bytes()),
            None,
        );
        invoke(&mut owner, merge).await
    }
}

#[tokio::test]
async fn a_branch_keeps_the_calls_and_the_write_private_until_merge() {
    let shelves = Shelves::new().await;
    let mut owner = shelves.server.connect(OWNER).await;
    let branch = fork_now(&mut owner, shelves.space, 60).await;
    shelves.rehearse(branch).await;
    assert_merge(result(&shelves.merge(branch).await), &[None]);
    shelves
        .shows(OTHER, shelves.a, "notes", "[one, three]")
        .await;
    shelves.shows(OTHER, shelves.b, "notes", "[two]").await;
    shelves
        .shows(OTHER, shelves.board, "marks", "[marked]")
        .await;
    shelves.server.stop().await;
}

/// A button names its handler and not an exported verb. The branch stores what the
/// called instance wrote, although the plan of the page has no such rows.
#[tokio::test]
async fn a_button_on_a_page_of_a_branch_calls_an_instance() {
    use super::instance_bindings::{describe_app, open_view};
    let source = r#"
import {handler,pattern,type Default,type InstanceRef,type PatternState,type Verb,UI} from "@commonfabric/pattern-language";
type State={shelf:InstanceRef<{note:Verb<{text:string}>}>;marks:Default<{text:string}[],[]>};
const press=handler<void,State>((_,s)=>{s.marks.push({text:"marked"});s.shelf.note({text:"pressed"});});
export const Page=pattern((s:PatternState<State>)=>({
    marks:`[${s.marks.map(item=>item.text).join(", ")}]`,
    [UI]:<button onClick={press(s)}>Press</button>
}));
"#;
    let shelves = Shelves::new().await;
    let mut owner = shelves.server.connect(OWNER).await;
    let space = shelves.space;
    let lock = pattern(&mut owner, space, source, 51).await;
    let shelf = [("shelf", Value::Ref(shelves.a.1))];
    let page = instance(&mut owner, space, &lock, 52, &shelf).await;
    let plan = describe_app(&mut owner, page).await.plan_hash.0;
    let branch = fork_now(&mut owner, space, 60).await;

    let url = format!("ws://{}/ws", shelves.server.addr);
    let mut tab = socket::authenticate_url(url, OWNER).await;
    let view = subscription(page.0, page.1, lock.views.active["entry#Page.[UI]"]);
    let view = ClientMessage::decode(&view).unwrap();
    let opened = open_view(&mut tab, view.encode_scoped(Some(branch)).unwrap()).await;
    assert!(matches!(opened, ServerMessage::First(_)), "{opened:?}");
    let mut press = event(page, 61, SpaceVerbId::Leave, vec![0; 4], None);
    press.handler = lock.handlers.active["entry#press"];
    press.plan = Some(plan);
    let press = ClientMessage::Event(press).encode_scoped(Some(branch));
    let reply = exchange(&mut tab, press.unwrap()).await;
    let (reply, _) = FrameMessage::decode_batch(&reply).unwrap();
    assert_eq!(refused(&reply.outcomes[0].kind), None, "{reply:?}");

    let notes = shelves.shelf.views.active["entry#Page.notes"];
    let marks = lock.views.active["entry#Page.marks"];
    for (app, view, value) in [(shelves.a, notes, "[pressed]"), (page, marks, "[marked]")] {
        assert!(holds(
            &rows(&mut owner, app, view, Some(branch)).await,
            value
        ));
        assert!(holds(&rows(&mut owner, app, view, None).await, "[]"));
    }
    assert_merge(result(&shelves.merge(branch).await), &[None]);
    shelves.shows(OTHER, shelves.a, "notes", "[pressed]").await;
    assert!(holds(
        &rows(&mut owner, page, marks, None).await,
        "[marked]"
    ));
    shelves.server.stop().await;
}

/// The second event reads the first event's note through a reference in its
/// argument. Only the merge sees the note added on main after the fork.
#[tokio::test]
async fn a_called_verb_reads_the_branch_through_its_argument() {
    let mut shelves = Shelves::new().await;
    let mut owner = shelves.server.connect(OWNER).await;
    let branch = fork_now(&mut owner, shelves.space, 60).await;
    shelves.rehearse(branch).await;
    shelves.commits("chain").await;
    let request = unit_event(&mut owner, shelves.board, "copy", 63).await;
    let event = ClientMessage::Event(request).encode_scoped(Some(branch));
    let reply = exchange(&mut owner, event.unwrap()).await;
    let (reply, _) = FrameMessage::decode_batch(&reply).unwrap();
    assert_eq!(result(&reply), &Value::Unit, "{reply:?}");
    let notes = shelves.shelf.views.active["entry#Page.notes"];
    let shown = rows(&mut owner, shelves.a, notes, Some(branch)).await;
    assert!(holds(&shown, "[one, three, [two]]"), "{shown:?}");
    shelves
        .shows(OTHER, shelves.a, "notes", "[passed on, done]")
        .await;
    assert_merge(result(&shelves.merge(branch).await), &[None, None]);
    shelves
        .shows(
            OTHER,
            shelves.a,
            "notes",
            "[passed on, done, one, three, [on, two]]",
        )
        .await;
    shelves.server.stop().await;
}

/// Rebinding a wrapper on main changes where the merge sends a call, while the
/// branch still sends it to the instance named at the fork.
#[tokio::test]
async fn a_branch_follows_the_binding_of_a_forwarded_verb_at_the_fork() {
    let shelves = Shelves::new().await;
    let mut owner = shelves.server.connect(OWNER).await;
    let space = shelves.space;
    let pass = r#"
import {pattern,type InstanceRef,type PatternState,type Verb} from "@commonfabric/pattern-language";
type Shelf = InstanceRef<{note: Verb<{text: string}>}>;
export const Page = pattern(({shelf}: PatternState<{shelf: Shelf}>) => ({...shelf}));
"#;
    let wrapper = pattern(&mut owner, space, pass, 51).await;
    let through = instance(
        &mut owner,
        space,
        &wrapper,
        52,
        &[("shelf", Value::Ref(shelves.b.1))],
    )
    .await;
    instance_bindings::bind_input(
        &mut owner,
        space,
        shelves.board.1,
        shelves.lock.exports.active["input:entry#Page.target"],
        53,
        Value::Ref(through.1),
    )
    .await;
    let branch = fork_now(&mut owner, space, 60).await;
    instance_bindings::bind_input(
        &mut owner,
        space,
        through.1,
        wrapper.exports.active["input:entry#Page.shelf"],
        54,
        Value::Ref(shelves.a.1),
    )
    .await;
    let request = unit_event(&mut owner, shelves.board, "chain", 61).await;
    let event = ClientMessage::Event(request)
        .encode_scoped(Some(branch))
        .unwrap();
    let reply = exchange(&mut owner, event).await;
    let (reply, _) = FrameMessage::decode_batch(&reply).unwrap();
    assert_eq!(result(&reply), &Value::Unit, "{reply:?}");
    let notes = shelves.shelf.views.active["entry#Page.notes"];
    assert!(holds(
        &rows(&mut owner, shelves.b, notes, Some(branch)).await,
        "[on]"
    ));
    shelves.unchanged().await;
    assert_merge(result(&shelves.merge(branch).await), &[None]);
    shelves.shows(OTHER, shelves.b, "notes", "[]").await;
    shelves
        .shows(OTHER, shelves.a, "notes", "[passed on, done, on]")
        .await;
    shelves.server.stop().await;
}

/// The branch uses its own version of the shelf. The version on main refuses
/// the second call after the first shelf and the board have staged their writes.
#[tokio::test]
async fn a_refusal_during_merge_names_the_branch_event_and_keeps_none_of_its_writes() {
    use commonfabric_core_store::{binding::Store, history::Branch};

    let mut shelves = Shelves::new().await;
    let mut owner = shelves.server.connect(OWNER).await;
    let branch = fork_now(&mut owner, shelves.space, 60).await;
    let source = SHELF
        .replace("OWNER\"", &format!("{}\"", did(&id(OWNER))))
        .replacen(
            "s.notes.push({text});",
            r#"s.notes.push({text}); if (text === "two") throw new Error("The shelf is full.");"#,
            1,
        );
    let lock = shelves.shelf.to_json().unwrap().into_bytes();
    let (saved, _) = save(
        &mut owner,
        shelves.space,
        &source,
        Some(lock),
        options(63, Condition::ExpectedRevision(1)),
    )
    .await;
    assert!(matches!(saved, SaveResult::Accepted { .. }), "{saved:?}");
    shelves.rehearse(branch).await;

    shelves.server.stop().await;
    let data = sharded_path(&shelves.dir.path().join("directory/data"), shelves.space.0);
    let ingress = {
        let store = Store::open(data.join("space.sqlite")).unwrap();
        let log = Branch::open(&store, PrincipalId(id(OWNER)), branch).unwrap();
        assert_eq!(log.events().len(), 1);
        log.events()[0].ingress
    };
    shelves.server = Server::start(shelves.dir.path(), 99).await;
    let reply = shelves.merge(branch).await;
    assert_merge(result(&reply), &[Some(ReasonClass::Handler)]);
    let Value::Array(entries) = result(&reply) else {
        unreachable!()
    };
    let Some(Value::Record(fields)) = &entries[0] else {
        unreachable!()
    };
    assert_eq!(fields[&1], Value::Bytes(ingress.to_le_bytes().to_vec()));
    shelves.unchanged().await;
    shelves.server.stop().await;
}

/// IDENT-26. What a session with a bound on its reads states can come from anything
/// that it may read. The value keeps that bound in the called instance.
#[tokio::test]
async fn what_a_bounded_agent_states_and_chooses_keeps_its_bound_in_the_called_instance() {
    let shelves = Shelves::new().await;
    let start = now() / 1000 * 1000;
    let link = Delegation::issue(
        &key(OWNER),
        key(3).did().clone(),
        Some(key(99).did().clone()),
        Kind::ActsFor,
        Scope::ALL,
        start,
        Some(start + 55000),
    );
    let link = link.unwrap().encode().unwrap();
    let bounded = Scope {
        reads: Some(vec![key(OWNER).did().clone()]),
        ..Scope::ALL
    };
    let mut n = 60;
    let stated = || ("text", Argument::Text("stated".into()));
    // The choice of the receiver shows where something is stored.
    let chosen = || ("to", Argument::Handle(shelves.b.1));
    let policy = Some(ReasonClass::Policy);
    for (scope, verb, argument, class) in [
        (None, "freshRelay", stated(), None),
        (Some(&bounded), "freshRelay", stated(), policy),
        (None, "relayNote", stated(), None),
        (Some(&bounded), "relayNote", stated(), policy),
        (Some(&bounded), "relayKeep", stated(), None),
        (None, "chosenNote", chosen(), None),
        (Some(&bounded), "chosenNote", chosen(), policy),
        (Some(&bounded), "chosenKeep", chosen(), None),
    ] {
        let scope = scope.map(|scope| scope.encode().unwrap());
        let (mut agent, control) = shelves.server.scoped(3, vec![link.clone()], scope).await;
        assert!(matches!(control, Control::Welcome { .. }), "{control:?}");
        // A session can name only an instance that it has seen.
        let notes = shelves.shelf.views.active["entry#Page.notes"];
        rows(&mut agent, shelves.b, notes, None).await;
        n += 1;
        let reply =
            part_lookups::verb_reply(&mut agent, shelves.board, verb, n, vec![argument]).await;
        assert_eq!(refused(&reply.outcomes[0].kind), class, "{verb}: {reply:?}");
    }
    shelves
        .shows(OTHER, shelves.board, "slips", "[stated]")
        .await;
    shelves.shows(OTHER, shelves.a, "notes", "[stated]").await;
    shelves.shows(OWNER, shelves.a, "secret", "stated").await;
    shelves.hides(OTHER, shelves.a, "secret").await;
    shelves.shows(OTHER, shelves.b, "notes", "[chosen]").await;
    shelves.shows(OWNER, shelves.b, "secret", "chosen").await;
    shelves.hides(OTHER, shelves.b, "secret").await;
    shelves.server.stop().await;
}

/// The called instance changes who is in the space.
const DOOR: &str = r#"
import {
    handler, pattern, space, type Default, type InstanceRef, type PatternState, type Principal,
    type Verb,
} from "@commonfabric/pattern-language";
interface Door { out: Verb<void>; open: Verb<{to: Principal}> }
type Used = {uses: Default<number, 0>};
const out = handler<void, Used>((_, s) => { s.uses = s.uses + 1; space().leave(); });
const open = handler<{to: Principal}, Used>(({to}, s) => {
    s.uses = s.uses + 1;
    space().give(to, "writer");
});
const Gate = pattern((s: PatternState<Used>) => ({out: out(s), open: open(s)}));
type State = {door?: InstanceRef<Door>; news: Default<string, "none">};
const build = handler<void, State>((_, s) => {
    const door: InstanceRef<Door> = Gate({});
    s.door = door;
});
const go = handler<void, State>((_, s) => {
    const door = s.door;
    if (door === undefined) return;
    s.news = "gone";
    door.out();
});
const admit = handler<{to: Principal}, State>(({to}, s) => {
    const door = s.door;
    if (door === undefined) return;
    s.news = "admitted";
    door.open({to});
});
export const Page = pattern((s: PatternState<State>) => ({
    build: build(s), go: go(s), admit: admit(s), news: `[${s.news}]`,
}));
"#;

/// A change of the members by a called verb commits with the caller's writes, and needs
/// the same evidence as one by the caller.
#[tokio::test]
async fn a_called_verb_changes_the_members_with_the_event() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let lock = pattern(&mut owner, space, DOOR, 11).await;
    let page = instance(&mut owner, space, &lock, 12, &[]).await;
    let view = lock.views.active["entry#Page.news"];
    commit(
        &mut owner,
        space,
        13,
        SpaceVerb::Grant(person(2), Role::Writer),
    )
    .await;
    invoke_unit(&mut owner, page, "build", 14).await;

    // Nobody was shown this change.
    let to = Argument::Principal(did(&id(4)).as_str().into());
    let reply = part_lookups::verb_reply(&mut owner, page, "admit", 15, vec![("to", to)]).await;
    assert_eq!(
        refused(&reply.outcomes[0].kind),
        Some(ReasonClass::Evidence)
    );
    assert!(holds(&rows(&mut owner, page, view, None).await, "[none]"));

    let mut guest = server.connect(2).await;
    invoke_unit(&mut guest, page, "go", 16).await;
    let reply = exchange(&mut guest, subscription(page.0, page.1, view)).await;
    let reply = ServerMessage::decode(&reply).unwrap();
    assert!(matches!(reply, ServerMessage::Refusal(_)), "{reply:?}");
    assert!(holds(&rows(&mut owner, page, view, None).await, "[gone]"));
    server.stop().await;
}

/// A page that keeps boxes. A wish in a box belongs to whoever stored it.
const BOXES: &str = r#"
import {
    handler, pattern, type Confidential, type CurrentPrincipal, type Default, type InstanceRef,
    type PatternState, type Verb,
} from "@commonfabric/pattern-language";
type Own = readonly [{type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal}];
interface Asking { wish: string; asked: number; ask: Verb<{text: string}> }
type Kept = {wish: Confidential<string, Own>; asked: Default<number, 0>};
const ask = handler<{text: string}, Kept>(({text}, s) => {
    s.wish = text;
    s.asked = s.asked + 1;
});
const Box = pattern((s: PatternState<Kept>) => ({ask: ask(s), wish: s.wish, asked: s.asked + 0}));
type State = {boxes: Default<{box: InstanceRef<Asking>}[], []>; news: Default<string, "none">};
const make = handler<void, State>((_, s) => {
    const first: InstanceRef<Asking> = Box({wish: "rye"});
    const second: InstanceRef<Asking> = Box({wish: "oat"});
    s.boxes.push({box: first});
    s.boxes.push({box: second});
    first.ask({text: "plum"});
    s.news = "made";
});
const change = handler<void, State>((_, s) => {
    for (const row of s.boxes) row.box.ask({text: "spelt"});
    s.news = "changed";
});
export const Page = pattern((s: PatternState<State>) => ({
    make: make(s), change: change(s), news: `[${s.news}]`,
    asked: `[${s.boxes.map(row => `${row.box.asked}`).join(", ")}]`,
    wishes: `[${s.boxes.map(row => row.box.wish).join(", ")}]`,
}));
"#;

/// LABEL-130. The values that an event gives to several new instances, and those that
/// called verbs store, belong to the person of the event. Its other writes do not.
#[tokio::test]
async fn what_called_and_new_instances_store_in_a_private_place_belongs_to_the_person() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let lock = pattern(&mut owner, space, BOXES, 11).await;
    let page = instance(&mut owner, space, &lock, 12, &[]).await;
    let writer = SpaceVerb::Grant(person(OTHER), Role::Writer);
    commit(&mut owner, space, 13, writer).await;
    for (n, author, reader, verb, asked, wishes) in [
        (21, OTHER, OWNER, "make", "[1, 0]", "[plum, oat]"),
        (22, OTHER, OWNER, "change", "[2, 1]", "[spelt, spelt]"),
        // Whoever stores a value last has it.
        (23, OWNER, OTHER, "change", "[3, 2]", "[spelt, spelt]"),
    ] {
        let mut author = server.connect(author).await;
        let mut reader = server.connect(reader).await;
        invoke_unit(&mut author, page, verb, n).await;
        for person in [&mut author, &mut reader] {
            let shown = rows(person, page, lock.views.active["entry#Page.asked"], None).await;
            assert!(
                holds(&shown, asked),
                "{verb}: {}",
                String::from_utf8_lossy(&shown)
            );
            let shown = rows(person, page, lock.views.active["entry#Page.news"], None).await;
            assert!(!holds(&shown, "[none]"), "{verb}");
        }
        let view = lock.views.active["entry#Page.wishes"];
        let shown = rows(&mut author, page, view, None).await;
        assert!(
            holds(&shown, wishes),
            "{verb}: {}",
            String::from_utf8_lossy(&shown)
        );
        let shown = read(&mut reader, page, view, vec![], None).await;
        assert!(
            matches!(shown, ServerMessage::Refusal(_)),
            "{verb}: {shown:?}"
        );
    }
    server.stop().await;
}
