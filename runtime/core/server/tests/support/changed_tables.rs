//! LIFE-15. An instance that a page created keeps its version when its pattern
//! is saved. Its tables get the layout of the saved version.

use super::{
    instance_bindings::{instance, pattern},
    refused_plans::{App, Desk, PAGE},
    undone_rows::{cards, press, shows},
    *,
};

/// The page has no view, so a later version of the file can export the card.
const SOURCE: &str = r#"
import {pattern,handler,UI,type InstanceRef,type PatternState,type Default} from "@commonfabric/pattern-language";
type Notes = {notes:Default<{title:string; color:Default<number,0>}[],[]>};
const note = handler<void,Notes>((_,s)=>{s.notes.push({title:"noted",color:4});});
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
async fn card(desk: &mut Desk, root: &App, changes: &[(&str, &str)]) -> Space {
    let n = desk.next();
    let lock = pattern(&mut desk.owner, desk.space, SOURCE, n).await;
    let n = desk.next();
    let page = instance(&mut desk.owner, desk.space, &lock, n, &[]).await;
    press(desk, page, "add").await;
    let card = cards(desk, &[root.address, page])[0];
    let (own, _) = SOURCE.split_once("type CardRef").unwrap();
    let mut later = own
        .replace("type InstanceRef,", "")
        .replace("const Card", "export const Card");
    for (from, to) in changes {
        assert!(later.contains(from), "{from}");
        later = later.replace(from, to);
    }
    desk.update(&lock, later).await;
    card
}

#[tokio::test]
async fn an_event_that_does_not_fit_a_changed_table_leaves_the_space_open() {
    let (mut desk, root) = Desk::rooted(&PAGE.replace("NAME", "root")).await;
    let retired = [
        ("; color:Default<number,0>", ""),
        (",color:4", ""),
        ("{n.color}", ""),
    ];
    let card = card(&mut desk, &root, &retired).await;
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

#[tokio::test]
async fn a_card_writes_to_a_table_that_has_got_an_index() {
    let (mut desk, root) = Desk::rooted(&PAGE.replace("NAME", "root")).await;
    let sorted = "s.notes.toSorted((a,b)=>b.color-a.color).slice(0,3).map(";
    let card = card(&mut desk, &root, &[("s.notes.map(", sorted)]).await;
    press(&mut desk, card, "note").await;
    shows(&mut desk, card, "count", None, 1).await;
    desk.server.stop().await;
}
