//! LIFE-15. An instance that a page created keeps its version when its pattern
//! is saved. Its tables get the layout of the saved version.

use commonfabric_core_ir::plan::{LineageId, RelationId};
use commonfabric_core_store::{
    binding::Store,
    labels::LabelStore,
    schema::{Index, RelationKey},
};

use super::{
    instance_bindings::{instance, pattern},
    refused_plans::{App, Desk, PAGE},
    undone_rows::{cards, press},
    *,
};

/// The page has no view, so a later version of the file can export the card.
const SOURCE: &str = r#"
import {pattern,handler,UI,type InstanceRef,type PatternState,type Default,type Confidential} from "@commonfabric/pattern-language";
type Owner = readonly [{type:"https://commonfabric.org/cfc/atom/User"; subject:"OWNER"}];
type Notes = {notes:Default<{title:string; color:Default<number,0>; rank:Confidential<number,Owner>}[],[]>};
const note = handler<void,Notes>((_,s)=>{s.notes.push({title:"noted",color:4,rank:2});});
const Card = pattern((s:PatternState<Notes>)=>({
    note:note(s), count:s.notes.length, [UI]:<p>{s.notes.map(n=><b>{n.title}{n.color}</b>)}</p>
}));
type CardRef = InstanceRef<{count:number}>;
type State = {items:Default<{card:CardRef}[],[]>};
const add = handler<void,State>((_,s)=>{const card:CardRef = Card({}); s.items.push({card});});
export const Page = pattern((s:PatternState<State>)=>({add:add(s), count:s.items.length}));
"#;

/// Makes a card. Then saves a version of the file that exports the card with
/// the given changes, so that the card's table changes.
async fn card(desk: &mut Desk, root: &App, changes: &[(&str, &str)]) -> (Space, PlanLock) {
    let source = SOURCE.replace("OWNER", &did(&id(1)));
    let n = desk.next();
    let lock = pattern(&mut desk.owner, desk.space, &source, n).await;
    let n = desk.next();
    let page = instance(&mut desk.owner, desk.space, &lock, n, &[]).await;
    press(desk, page, "add").await;
    let card = cards(desk, &[root.address, page])[0];
    let (own, _) = source.split_once("type CardRef").unwrap();
    let mut later = own
        .replace("type InstanceRef,", "")
        .replace("const Card", "export const Card");
    for (from, to) in changes {
        assert!(later.contains(from), "{from}");
        later = later.replace(from, to);
    }
    desk.update(&lock, later).await;
    (card, lock)
}

#[tokio::test]
async fn an_event_that_does_not_fit_a_changed_table_leaves_the_space_open() {
    let retired: &[_] = &[
        (" color:Default<number,0>;", ""),
        (",color:4", ""),
        ("{n.color}", ""),
    ];
    let added = &[
        (
            "color:Default",
            "pinned:Default<boolean,false>; color:Default",
        ),
        ("color:4", "pinned:true,color:4"),
    ];
    for changes in [retired, added] {
        let (mut desk, root) = Desk::rooted(&PAGE.replace("NAME", "root")).await;
        let (card, _) = card(&mut desk, &root, changes).await;
        for restarted in [false, true] {
            if restarted {
                desk = desk.restart().await;
            }
            let n = desk.next();
            let event = unit_event(&mut desk.owner, card, "note", n).await;
            // The client can send the event again and gets the same answer.
            for _ in 0..2 {
                let outcome = desk.outcome(&event).await;
                assert!(
                    matches!(&outcome, Outcome::Refused { reason }
                        if reason.class() == ReasonClass::Unavailable),
                    "{outcome:?}"
                );
            }
            desk.add(&root).await;
        }
        desk.server.stop().await;
    }
}

/// The card's own version has no such index. The entry of its row gets the
/// label of the field by which the table orders it.
#[tokio::test]
async fn a_card_writes_to_a_table_that_has_got_an_index() {
    let (mut desk, root) = Desk::rooted(&PAGE.replace("NAME", "root")).await;
    let sorted = "s.notes.toSorted((a,b)=>b.rank-a.rank).slice(0,3).map(";
    let (card, lock) = card(&mut desk, &root, &[("s.notes.map(", sorted)]).await;
    press(&mut desk, card, "note").await;
    let file = desk.file();
    desk.server.stop().await;

    let number = lock.relations.active["entry#Card.notes"];
    let relation = RelationKey {
        lineage: LineageId(hex::decode(&lock.lineage).unwrap().try_into().unwrap()),
        relation: RelationId(number),
    };
    let rank = lock.fields[&number].active["rank"];
    let store = Store::open(&file).unwrap();
    let (rows, indexes) = store
        .read(|s| Ok((s.scan_relation(relation)?, s.index_keys(relation)?)))
        .unwrap();
    let [row] = &rows[..] else { panic!("{rows:?}") };
    let by_rank = indexes.iter().find(|(_, fields)| fields.contains(&rank));
    let entry = row.visibility[by_rank.unwrap().0];
    let labels = LabelStore::open(&store).unwrap();
    let shape = |class| labels.class_shape(class).unwrap();
    let expected = shape(row.labels.existence).join(shape(row.field_labels[&rank]));
    assert_eq!(shape(entry), &expected);
    assert_ne!(entry, row.visibility[&Index::Owner]);
}
