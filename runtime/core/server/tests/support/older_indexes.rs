//! Instances whose plan is older than the installed one, after a save that
//! changed the indexes of a list. All instances keep that list in one table,
//! and the table has the indexes of the installed plan.

use super::instance_bindings::{fork_now, open_view};
use super::older_fields::{Older, text};
use super::*;
use commonfabric_core_ir::{
    identity::Id,
    plan::{RelationId, ViewId},
};
use commonfabric_core_protocol::payload::{Edit, decode_projection};
use commonfabric_core_store::{
    binding::{Store, Window},
    image::OrderColumn,
    schema::{Index, RelationKey},
};
use std::collections::BTreeMap;

/// A page that makes a card. The card has a list of its own, in the table of
/// the page's list, because the page can also hand its list to a card.
const PAGE: &str = r#"
import {handler,pattern,type Default,type InstanceRef,type JSX,type PatternState,type Verb,UI} from "@commonfabric/pattern-language";
interface Bare {}
interface Line {text:string; note:string; rank:number}
interface Shown {
    own:Verb<void>; first:Verb<void>; add:Verb<void>; hit:string;
    notes:{note:string}[]; [UI]:JSX.Element;
}
type CardInput = {lines:Line[]; hit:Default<string,"no search">};
const own = handler<void,CardInput>((_,s)=>{
    const text = "own";
    if (s.lines.some(line=>LOOKUP)) s.hit = "own found"; else s.hit = "own missing";
});
const first = handler<void,CardInput>((_,s)=>{
    const text = "first note";
    if (s.lines.some(line=>LOOKUP)) s.hit = "first found"; else s.hit = "first missing";
});
const add = handler<void,CardInput>((_,s)=>{ s.lines.push({text:"own", note:"second note", rank:5}); });
export const Card = pattern<CardInput,Shown>((s:PatternState<CardInput>)=>({
    own:own(s), first:first(s), add:add(s), hit:s.hit,
    notes:s.linesVIEW.slice(0,3).map(line=>({note:line.note})),
    [UI]: <p>{s.hit}</p>
}));
type State = {lines:Line[]; hit:Default<string,"-">; cards:Default<{piece:InstanceRef<Bare>}[],[]>};
const check = handler<void,State>((_,s)=>{
    const text = "own";
    if (s.lines.some(line=>LOOKUP)) s.hit = "found";
});
const keep = handler<void,State>((_,s)=>{
    const piece:InstanceRef<Bare> = Card({lines:[{text:"own", note:"first note", rank:7}]});
    s.cards.push({piece});
});
const put = handler<void,State>((_,s)=>{ s.lines.push({text:"own", note:"put", rank:9}); });
const lend = handler<void,State>((_,s)=>{
    const piece:InstanceRef<Bare> = Card({lines:s.lines});
    s.cards.push({piece});
});
export const Page = pattern((s:PatternState<State>)=>({
    check:check(s), keep:keep(s), put:put(s), lend:lend(s),
    found:s.linesVIEW.slice(0,3).map(line=>({note:line.note})), [UI]: <main>{s.hit}</main>
}));
"#;

const SORTED: &str = ".toSorted((a,b)=>b.rank-a.rank)";

/// The card reads the list as the page does. If it did not, the table would have
/// the indexes of both (PLAN-101).
fn page(lookup: &str, filter: &str) -> String {
    PAGE.replace("LOOKUP", lookup)
        .replace("VIEW", &format!("{filter}{SORTED}"))
}

const SAME: (&str, &str) = (
    "line.text === text",
    r#".filter(line=>line.text === "own")"#,
);

/// Makes a card, saves the page with other indexes, and uses the card. It
/// shows and finds its own lines, and the ones it adds, as before the save.
async fn check(lookup: &str, filter: &str) {
    let mut older = Older::new(&page(SAME.0, SAME.1)).await;
    let mut next = page(lookup, filter);
    if filter.is_empty() {
        // The table has each index that a pattern of the source needs, so the
        // new card must not need one either.
        next = next.replace(SAME.0, lookup).replace(SAME.1, "");
    }
    older.save(next).await;
    for (nonce, notes) in [
        (70, &["first note"][..]),
        (80, &["first note", "second note"]),
    ] {
        for note in notes {
            older.shows("notes", text(note)).await;
        }
        older.call("own", nonce).await;
        older.shows("hit", text("own found")).await;
        // The card has this text in another field.
        older.call("first", nonce + 1).await;
        older.shows("hit", text("first missing")).await;
        if nonce == 70 {
            older.call("add", nonce + 2).await;
            older = older.restart().await;
        }
    }
    let stopped = older.stop().await;

    // Each index of the table leads to both lines of the card.
    let relation = stopped.lock.relations.active["entry#Page.lines"];
    let note = stopped.lock.fields[&relation].active["note"];
    let store = Store::open(stopped.space.join("space.sqlite")).unwrap();
    let head = store
        .read(|s| s.instance(Id::from_bytes(stopped.card)))
        .unwrap()
        .unwrap();
    let key = RelationKey {
        lineage: head.lineage,
        relation: RelationId(relation),
    };
    let mut declared = 0;
    for index in store.indexes(key).unwrap() {
        if !matches!(index, Index::Declared(_)) {
            continue;
        }
        declared += 1;
        let found = store
            .read(|s| {
                let mut found = std::collections::BTreeSet::new();
                for class in s.live_classes(key, index, 0)? {
                    let window = Window {
                        index,
                        class,
                        prefix: &[],
                        reverse: false,
                        limit: 10,
                    };
                    for row in s.window(key, window)? {
                        found.extend(row.fields.get(&note).cloned().map(|v| format!("{v:?}")));
                    }
                }
                Ok(found)
            })
            .unwrap();
        assert_eq!(found.len(), 2, "{index:?} {found:?}");
    }
    let leads = store.image_indexes(key).unwrap();
    let by_note = |keys: &Vec<commonfabric_core_store::image::OrderKey>| matches!(keys.first(), Some(k) if k.column == OrderColumn::Field(note));
    assert_eq!(leads.values().any(by_note), lookup.contains("line.note"));
    assert_eq!(declared == 0, filter.is_empty());
}

#[tokio::test]
async fn an_older_instance_writes_to_an_index_that_a_save_added() {
    let lookup = "line.text === text) || s.lines.some(line=>line.note === text";
    check(lookup, r#".filter(line=>line.text === "own")"#).await;
}

#[tokio::test]
async fn an_older_instance_reads_a_list_that_a_save_left_without_its_index() {
    check("line.text >= text && line.text <= text", "").await;
}

#[tokio::test]
async fn an_older_instance_does_not_read_the_index_of_another_field() {
    check(
        "line.note === text",
        r#".filter(line=>line.note === "own")"#,
    )
    .await;
}

/// A card whose views and verbs use the index of its list in several ways.
const LISTED: &str = r#"
import {handler,pattern,type Default,type InstanceRef,type JSX,type PatternState,type Verb,UI} from "@commonfabric/pattern-language";
interface Bare {}
interface Line {text:string; group:string; rank:number}
interface Shown {
    fill:Verb<void>; add:Verb<void>; raise:Verb<void>; drop:Verb<void>; ensure:Verb<void>;
    top:{text:string}[]; all:{text:string}[]; best:string; count:number; none:number; [UI]:JSX.Element;
}
type CardInput = {lines:Line[]};
const fill = handler<void,CardInput>((_,s)=>{
    for (const text of ["one","two","three","four","five","other"]) {
        s.lines.push({text, group:text === "other" ? "b" : "a", rank:text === "five" ? 1 : 2});
    }
});
const add = handler<void,CardInput>((_,s)=>{ s.lines.push({text:"added", group:"a", rank:3}); });
const raise = handler<void,CardInput>((_,s)=>{
    const text = "five";
    for (const line of s.lines.filter(line=>LOOKUP)) line.rank = 7;
});
const drop = handler<void,CardInput>((_,s)=>{
    const text = "five";
    for (const line of s.lines.filter(line=>LOOKUP)) s.lines.remove(line);
});
const ensure = handler<void,CardInput>((_,s)=>{
    const text = "single";
    if (!s.lines.some(line=>LOOKUP)) s.lines.push({text, group:"a", rank:0});
});
export const Card = pattern<CardInput,Shown>((s:PatternState<CardInput>)=>({
    fill:fill(s), add:add(s), raise:raise(s), drop:drop(s), ensure:ensure(s),
    top:s.linesSELECT.slice(0,2).map(line=>({text:line.text})),
    all:s.linesSELECT.map(line=>({text:line.text})),
    best:s.linesSELECT.at(0)?.text ?? "nothing",
    count:s.lines.filter(line=>line.group === "a").length,
    none:s.lines.filter(line=>line.group === "z").length,
    [UI]: <div>{s.linesSELECT.slice(0,2).map(line=><p>{line.text}</p>)}</div>
}));
type State = {lines:Line[]; found:Default<string,"-">; cards:Default<{piece:InstanceRef<Bare>}[],[]>};
const check = handler<void,State>((_,s)=>{
    const text = "five";
    if (s.lines.some(line=>LOOKUP)) s.found = text;
});
const keep = handler<void,State>((_,s)=>{
    const piece:InstanceRef<Bare> = Card({lines:[]});
    s.cards.push({piece});
});
const lend = handler<void,State>((_,s)=>{
    const piece:InstanceRef<Bare> = Card({lines:s.lines});
    s.cards.push({piece});
});
export const Page = pattern((s:PatternState<State>)=>({
    check:check(s), keep:keep(s), lend:lend(s),
    top:s.linesSELECT.slice(0,2).map(line=>({text:line.text})),
    [UI]: <main>page</main>
}));
"#;

/// The first form is the one that a card is made with. The others give the
/// list no index, or one for other fields.
const FORMS: [(&str, &str); 3] = [
    (
        r#".filter(line=>line.group === "a").toSorted((a,b)=>b.rank-a.rank)"#,
        "line.text === text",
    ),
    ("", "line.text >= text && line.text <= text"),
    (
        r#".filter(line=>line.text === "a").toSorted((a,b)=>a.rank-b.rank)"#,
        "line.group === text",
    ),
];

fn listed((select, lookup): (&str, &str)) -> String {
    LISTED.replace("SELECT", select).replace("LOOKUP", lookup)
}

/// What a tab shows of the lists of a view.
#[derive(Default)]
pub(super) struct Lists(BTreeMap<(ViewId, u32), Shown>);

/// The rows of a list in their order, and the texts of each.
type Shown = (Vec<Id>, BTreeMap<Id, Vec<String>>);

/// Each text in a value, which can be a record or a list.
fn texts_in(value: &Value, found: &mut Vec<String>) {
    match value {
        Value::Text(text) => found.push(String::from_utf8(text.clone()).unwrap()),
        Value::Record(fields) => fields.values().for_each(|v| texts_in(v, found)),
        Value::Array(items) => items.iter().flatten().for_each(|v| texts_in(v, found)),
        Value::Union(_, Some(value)) => texts_in(value, found),
        _ => {}
    }
}

impl Lists {
    pub(super) fn apply(&mut self, bytes: &[u8], delta: bool) {
        for (&list, edits) in decode_projection(bytes, delta).unwrap().iter() {
            let (order, texts) = self.0.entry(list).or_default();
            for edit in edits {
                match edit {
                    Edit::Remove(id) => order.retain(|shown| shown != id),
                    Edit::Place { id, at } => {
                        order.retain(|shown| shown != id);
                        order.insert(*at as usize, *id);
                    }
                    Edit::Update {
                        support: None,
                        id,
                        fields,
                        ..
                    } => {
                        let mut found = vec![];
                        let values = fields.values().flatten();
                        values.for_each(|f| f.value.iter().for_each(|v| texts_in(v, &mut found)));
                        if !found.is_empty() {
                            texts.insert(*id, found);
                        }
                    }
                    Edit::Update { .. } | Edit::Existence(_) | Edit::Reason(_) => {}
                }
            }
        }
    }

    pub(super) fn texts(&self) -> Vec<&str> {
        let lists = self.0.values();
        lists
            .flat_map(|(order, texts)| order.iter().filter_map(|id| texts.get(id)))
            .flatten()
            .map(String::as_str)
            .collect()
    }

    /// The last row, from which a tab asks for the next ones.
    fn last(&self) -> Vec<u8> {
        let (order, _) = self.0.values().next().unwrap();
        order.last().unwrap().as_bytes().to_vec()
    }
}

/// A tab that has a view of a card open.
struct Tab {
    socket: Socket,
    lists: Lists,
}

impl Tab {
    async fn open(older: &Older, view: &str) -> Self {
        let url = format!("ws://{}/ws", older.server.addr);
        let mut socket = socket::authenticate_url(url, 1).await;
        let view = older.view(view);
        let request = subscription(older.card.0, older.card.1, view);
        let ServerMessage::First(first) = open_view(&mut socket, request).await else {
            panic!("The view is refused")
        };
        let mut lists = Lists::default();
        lists.apply(&first.rows, false);
        Self { socket, lists }
    }

    /// Follows the view until it shows these texts.
    async fn until(&mut self, texts: &[&str]) {
        while self.lists.texts() != texts {
            self.follow().await;
        }
    }

    async fn follow(&mut self) {
        let bytes = receive(&mut self.socket).await;
        let (frame, ended) = FrameMessage::decode_batch(&bytes).unwrap();
        assert!(ended.is_empty(), "{:?}", self.lists.texts());
        for delta in &frame.deltas {
            self.lists.apply(&delta.delta, true);
        }
    }
}

/// Two rows of a view of the card, after the one that `cursor` names.
async fn window(older: &Older, view: &str, cursor: Vec<u8>) -> FirstMessage {
    let mut tab = older.server.connect(1).await;
    let view = older.view(view);
    let request = subscription(older.card.0, older.card.1, view);
    let ClientMessage::Subscribe(mut request) = ClientMessage::decode(&request).unwrap() else {
        unreachable!()
    };
    request.window = ViewWindow { cursor, count: 2 };
    let request = ClientMessage::Subscribe(request).encode().unwrap();
    match open_view(&mut tab, request).await {
        ServerMessage::First(first) => first,
        other => panic!("{other:?}"),
    }
}

/// Rows with equal keys keep their order, and a tab goes on from the row where
/// it was before the save.
#[tokio::test]
async fn an_older_instance_reads_the_same_windows_after_its_index_is_gone() {
    for form in &FORMS[1..] {
        let mut older = Older::new(&listed(FORMS[0])).await;
        older.call("fill", 70).await;
        let mut before: Vec<FirstMessage> = vec![];
        for step in 0..3 {
            let mut cursor = vec![];
            for (n, texts) in [&["one", "two"][..], &["three", "four"], &["five"]]
                .into_iter()
                .enumerate()
            {
                let first = window(&older, "all", cursor).await;
                let mut lists = Lists::default();
                lists.apply(&first.rows, false);
                assert_eq!(
                    lists.texts(),
                    texts,
                    "{:?}",
                    decode_projection(&first.rows, false)
                );
                cursor = lists.last();
                match before.get(n) {
                    Some(old) => {
                        assert_eq!(first.rows, old.rows);
                        assert_eq!(first.dictionaries, old.dictionaries);
                    }
                    None => before.push(first),
                }
            }
            for (view, value) in [
                ("best", text("one")),
                ("count", Value::number(5.0)),
                ("none", Value::number(0.0)),
            ] {
                older.shows(view, value).await;
            }
            match step {
                0 => older.save(listed(*form)).await,
                1 => older = older.restart().await,
                _ => {}
            }
        }
        older.server.stop().await;
    }
}

/// A tab that was open during the save gets each later change, and so does one
/// that is opened after it.
#[tokio::test]
async fn an_open_view_of_an_older_instance_follows_its_list() {
    for form in &FORMS[1..] {
        let mut older = Older::new(&listed(FORMS[0])).await;
        older.call("fill", 70).await;
        let mut tabs = vec![];
        for (view, shown) in [("top", 2), ("all", 6)] {
            tabs.push((shown, Tab::open(&older, view).await));
        }
        older.save(listed(*form)).await;
        for (view, shown) in [("top", 2), ("all", 6)] {
            tabs.push((shown, Tab::open(&older, view).await));
        }
        for (nonce, verb, texts) in [
            (
                71,
                "add",
                &["added", "one", "two", "three", "four", "five"][..],
            ),
            (
                72,
                "raise",
                &["five", "added", "one", "two", "three", "four"],
            ),
            (73, "drop", &["added", "one", "two", "three", "four"]),
        ] {
            older.call(verb, nonce).await;
            for (shown, tab) in &mut tabs {
                tab.until(&texts[..texts.len().min(*shown)]).await;
            }
        }
        older.server.stop().await;
    }
}

/// The page writes a list that a card shows with its earlier plan.
#[tokio::test]
async fn an_open_view_follows_the_list_that_its_page_shares() {
    let mut older = Older::made_by("lend", &page(SAME.0, SAME.1)).await;
    let mut tab = Tab::open(&older, "notes").await;
    older
        .save(page(
            "line.note === text",
            r#".filter(line=>line.note === "own")"#,
        ))
        .await;
    invoke_unit(&mut older.owner, older.page, "put", 70).await;
    tab.until(&["put"]).await;
    invoke_unit(&mut older.owner, older.page, "put", 71).await;
    tab.until(&["put", "put"]).await;
    older.server.stop().await;
}

/// Each call adds the line only if it finds none.
#[tokio::test]
async fn an_older_instance_finds_a_line_that_another_call_adds() {
    let mut older = Older::new(&listed(FORMS[0])).await;
    older.save(listed(FORMS[1])).await;
    let mut calls = vec![];
    for nonce in 100..108 {
        let mut tab = older.server.connect(1).await;
        let event = unit_event(&mut tab, older.card, "ensure", nonce).await;
        calls.push(async move { invoke(&mut tab, event).await });
    }
    for frame in futures_util::future::join_all(calls).await {
        assert_eq!(result(&frame), &Value::Unit);
    }
    let (rows, _) = older.stop().await.stored("entry#Page.lines");
    assert_eq!(rows.len(), 1);
}

/// A branch from after the save has the card with its earlier plan too.
#[tokio::test]
async fn an_older_instance_writes_on_a_branch() {
    for form in FORMS {
        let mut older = Older::new(&listed(FORMS[0])).await;
        older.call("fill", 70).await;
        if form != FORMS[0] {
            older.save(listed(form)).await;
        }
        let branch = fork_now(&mut older.owner, older.target, 80).await;
        older.call_on(branch, "add", 71).await;
        older.call_on(branch, "raise", 72).await;
        older.shows_on(Some(branch), "best", text("five")).await;
        let count = Value::number(6.0);
        older.shows_on(Some(branch), "count", count).await;
        older.shows("count", Value::number(5.0)).await;
        older.server.stop().await;
    }
}

/// The first line of each group, of which the server keeps the order as long
/// as a tab shows it.
const FIRST: &str = "[...new Set(s.lines.map(line=>line.group))].map(group=>s.lines.filter(line=>line.group === group).toSorted(high)[0]).toSorted(high).slice(0,5).map(line=>({text:line.text}))";

const GROUPED: &str = r#"
import {handler,pattern,type Default,type InstanceRef,type JSX,type PatternState,type Verb,UI} from "@commonfabric/pattern-language";
interface Bare {}
interface Line {text:string; group:string; rank:number}
interface Shown { fill:Verb<void>; add:Verb<void>; other:Verb<void>; firsts:{text:string}[]; [UI]:JSX.Element }
type CardInput = {lines:Line[]};
const high = (a:Line,b:Line)=>b.rank-a.rank;
const fill = handler<void,CardInput>((_,s)=>{
    for (const text of ["one","two"]) {
        s.lines.push({text, group:text === "one" ? "a" : "b", rank:text === "one" ? 1 : 2});
    }
});
const add = handler<void,CardInput>((_,s)=>{ s.lines.push({text:"three", group:"a", rank:3}); });
const other = handler<void,CardInput>((_,s)=>{ s.lines.push({text:"four", group:"b", rank:4}); });
export const Card = pattern<CardInput,Shown>((s:PatternState<CardInput>)=>({
    fill:fill(s), add:add(s), other:other(s), firsts:FIRST, [UI]: <p>card</p>
}));
type State = {lines:Line[]; cards:Default<{piece:InstanceRef<Bare>}[],[]>};
const keep = handler<void,State>((_,s)=>{
    const piece:InstanceRef<Bare> = Card({lines:[]});
    s.cards.push({piece});
});
const lend = handler<void,State>((_,s)=>{
    const piece:InstanceRef<Bare> = Card({lines:s.lines});
    s.cards.push({piece});
});
export const Page = pattern((s:PatternState<State>)=>({
    keep:keep(s), lend:lend(s), firsts:FIRST, [UI]: <main>page</main>
}));
"#;

/// A tab stays open while a save removes the index and another one brings it
/// back. The changes from between the two are not in the log of the index.
#[tokio::test]
async fn an_open_view_is_right_after_its_index_comes_back() {
    let indexed = GROUPED.replace("FIRST", FIRST);
    let mut older = Older::new(&indexed).await;
    older.call("fill", 70).await;
    let mut tab = Tab::open(&older, "firsts").await;
    tab.until(&["two", "one"]).await;
    older
        .save(GROUPED.replace("FIRST", "s.lines.map(line=>({text:line.text}))"))
        .await;
    older.call("add", 71).await;
    older.save(indexed).await;
    older.call("other", 72).await;
    tab.until(&["four", "three"]).await;
    older.server.stop().await;
}
