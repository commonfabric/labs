//! Instances whose plan is older than the installed one, after a save that
//! changed the indexes of a list. All instances keep that list in one table,
//! and the table has the indexes of the installed plan.

use super::instance_bindings::{instance, pattern};
use super::*;
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_ir::{identity::Id, plan::RelationId};
use commonfabric_core_store::{
    binding::{Store, Window},
    image::OrderColumn,
    schema::{Index, RelationKey},
};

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
    if (s.lines.some(line=>line.text === text)) s.hit = "own found"; else s.hit = "own missing";
});
const first = handler<void,CardInput>((_,s)=>{
    const text = "first note";
    if (s.lines.some(line=>line.text === text)) s.hit = "first found"; else s.hit = "first missing";
});
const add = handler<void,CardInput>((_,s)=>{ s.lines.push({text:"own", note:"second note", rank:5}); });
export const Card = pattern<CardInput,Shown>((s:PatternState<CardInput>)=>({
    own:own(s), first:first(s), add:add(s), hit:s.hit,
    notes:s.lines.filter(line=>line.text === "own").toSorted((a,b)=>b.rank-a.rank).slice(0,3).map(line=>({note:line.note})),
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
const lend = handler<void,State>((_,s)=>{
    const piece:InstanceRef<Bare> = Card({lines:s.lines});
    s.cards.push({piece});
});
export const Page = pattern((s:PatternState<State>)=>({
    check:check(s), keep:keep(s), lend:lend(s),
    found:s.linesVIEW.slice(0,3).map(line=>({note:line.note})), [UI]: <main>{s.hit}</main>
}));
"#;

const SORTED: &str = ".toSorted((a,b)=>b.rank-a.rank)";

fn page(lookup: &str, filter: &str) -> String {
    PAGE.replace("LOOKUP", lookup)
        .replace("VIEW", &format!("{filter}{SORTED}"))
}

/// Makes a card, saves the page with other indexes, and uses the card. It
/// shows and finds its own lines, and the ones it adds, as before the save.
async fn check(lookup: &str, filter: &str) {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let same = page(
        "line.text === text",
        r#".filter(line=>line.text === "own")"#,
    );
    let lock = pattern(&mut owner, target, &same, 30).await;
    let app = instance(&mut owner, target, &lock, 41, &[]).await;
    let before = ids(&super::rows(&mut owner, target, 9, None).await);
    invoke_unit(&mut owner, app, "keep", 60).await;
    let after = ids(&super::rows(&mut owner, target, 9, None).await);
    let mut made = after.into_iter().filter(|id| !before.contains(id));
    let card = (target.0, made.next().unwrap());
    assert_eq!(made.next(), None);

    let (saved, _) = save_message(
        &mut owner,
        SourceMessage::SavePattern {
            request_id: 5,
            space: target.0.to_vec(),
            expected_plan_hash: None,
            lock_mode: LockMode::Update,
            bundle: SourceBundle {
                entry: "main.tsx".into(),
                modules: [("main.tsx".into(), page(lookup, filter))].into(),
                lock: Some(lock.to_json().unwrap().into_bytes()),
            },
        },
        options(31, Condition::ExpectedRevision(1)),
    )
    .await;
    let SaveResult::Accepted { lock, .. } = saved else {
        panic!("{saved:?}")
    };
    let lock = PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap();
    let view = |name: &str| lock.views.active[&format!("entry#Card.{name}")];
    let text = |value: &str| Value::text(&value.into());
    for (nonce, notes) in [
        (70, &["first note"][..]),
        (80, &["first note", "second note"]),
    ] {
        let mut card_shows = async |name: &str, value: &str| {
            let rows = super::rows(&mut owner, card, view(name), None).await;
            assert!(
                contains_value(&rows, text(value)),
                "no {value:?} in {}",
                String::from_utf8_lossy(&rows)
            );
        };
        for note in notes {
            card_shows("notes", note).await;
        }
        invoke_unit(&mut owner, card, "own", nonce).await;
        let hit = super::rows(&mut owner, card, view("hit"), None).await;
        assert_value(&hit, text("own found"));
        // The card has this text in another field.
        invoke_unit(&mut owner, card, "first", nonce + 1).await;
        let hit = super::rows(&mut owner, card, view("hit"), None).await;
        assert_value(&hit, text("first missing"));
        if nonce == 70 {
            invoke_unit(&mut owner, card, "add", nonce + 2).await;
            server.stop().await;
            server = Server::start(dir.path(), 99).await;
            owner = server.connect(1).await;
        }
    }
    server.stop().await;

    // Each index of the table leads to both lines of the card.
    let relation = lock.relations.active["entry#Page.lines"];
    let note = lock.fields[&relation].active["note"];
    let file = sharded_path(&dir.path().join("directory/data"), target.0).join("space.sqlite");
    let store = Store::open(&file).unwrap();
    let head = store
        .read(|s| s.instance(Id::from_bytes(card.1)))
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
    assert!(declared > 0);
}

#[tokio::test]
async fn an_older_instance_writes_to_an_index_that_a_save_added() {
    let lookup = "line.text === text || line.note === text";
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
