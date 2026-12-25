//! Measures the reads of long lists of instances.

use super::*;
use commonfabric_core_ir::identity::content_hash;
use commonfabric_core_protocol::argument::Argument;
use std::collections::BTreeMap;

/// Gives each reference in a stored value the instance that `swap` returns.
fn swap_references(
    value: &mut commonfabric_core_store::schema::Value,
    swap: &impl Fn([u8; 32]) -> [u8; 32],
) {
    use commonfabric_core_store::schema::Value as Stored;
    match value {
        Stored::Ref(id) => *id = swap(*id),
        Stored::Record(fields) => fields.values_mut().for_each(|v| swap_references(v, swap)),
        Stored::Union(_, Some(value)) => swap_references(value, swap),
        _ => {}
    }
}

/// The owner of a copied row, and the instances that replace its references.
type Copied = ([u8; 32], BTreeMap<[u8; 32], [u8; 32]>);

/// Adds copies of the rows of a list that belong to `owner`.
fn copy_rows(store: &mut Store, lock: &PlanLock, list: &str, owner: [u8; 32], copies: &[Copied]) {
    let key = commonfabric_core_store::schema::RelationKey {
        lineage: commonfabric_core_ir::plan::LineageId(
            hex::decode(&lock.lineage).unwrap().try_into().unwrap(),
        ),
        relation: commonfabric_core_ir::plan::RelationId(lock.relations.active[list]),
    };
    let rows = store.read(|s| s.scan_relation(key)).unwrap();
    let rows = rows.into_iter().filter(|r| r.owner == owner);
    let rows = rows.collect::<Vec<_>>();
    assert!(!rows.is_empty());
    let copies = copies.iter().enumerate();
    let copies = copies.flat_map(|(n, (owner, references))| {
        rows.iter().map(move |row| {
            let mut row = row.clone();
            row.id = content_hash(&[&row.id[..], owner, &n.to_le_bytes()].concat());
            row.owner = *owner;
            for value in row.fields.values_mut() {
                swap_references(value, &|id| *references.get(&id).unwrap_or(&id));
            }
            row
        })
    });
    // The size of a commit is limited.
    for part in copies.collect::<Vec<_>>().chunks(50) {
        store
            .write(|w| part.iter().try_for_each(|row| w.upsert(key, row)))
            .unwrap();
    }
}

/// Records other instances with the installation of `instance`.
fn copy_instance(store: &mut Store, instance: [u8; 32], copies: &[[u8; 32]]) {
    use commonfabric_core_ir::identity::Id;
    use commonfabric_core_store::{instances::Instance, space::AdminChange};
    let id = Id::from_bytes(instance);
    let installed = store.read(|s| s.instance(id)).unwrap().unwrap();
    let (batch, actor, lineage) = store
        .admin_changes(0)
        .unwrap()
        .into_iter()
        .find_map(|(batch, actor, change)| match change {
            AdminChange::Instantiate { id, lineage, .. } if id == instance => {
                Some((batch, actor, lineage))
            }
            _ => None,
        })
        .unwrap();
    for copies in copies.chunks(50) {
        store
            .write(|w| {
                for &id in copies {
                    let copy = Instance {
                        id: Id::from_bytes(id),
                        ..installed
                    };
                    w.create_instance(copy, &BTreeMap::new())?;
                    let change = AdminChange::Instantiate {
                        id,
                        lineage,
                        root: false,
                        delegate: None,
                    };
                    w.record_admin(batch, actor, change)?;
                }
                Ok(())
            })
            .unwrap();
    }
}

/// The seconds of processor time that this process has used.
fn used() -> f64 {
    let id = std::process::id().to_string();
    let out = std::process::Command::new("ps")
        .args(["-o", "cputime=", "-p", &id])
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    let parts = text
        .trim()
        .split(':')
        .map(|part| part.parse::<f64>().unwrap());
    parts.fold(0.0, |sum, part| sum * 60.0 + part)
}

const PERSON: &str = r#"
import {pattern,type PatternState,UI} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{name:string}>)=>({name:s.name,[UI]:<p>{s.name}</p>}));
"#;

fn card(references: usize) -> String {
    let slots = (0..references)
        .map(|n| format!("p{n}?:InstanceRef<Person>;"))
        .collect::<String>();
    let given = (0..references)
        .map(|n| format!("p{n}:InstanceRef<Person>;"))
        .collect::<String>();
    let names = (0..references)
        .map(|n| format!("p{n}"))
        .collect::<Vec<_>>()
        .join(",");
    let set = (0..references)
        .map(|n| format!("s.p{n}=p{n};"))
        .collect::<String>();
    let add = if references == 0 {
        "handler<{},State>((_,s)=>{s.title=\"card\";})".to_owned()
    } else {
        format!("handler<{{{given}}},State>(({{{names}}},s)=>{{{set}}})")
    };
    let who = (0..references)
        .map(|n| format!(r#"+(s.p{n}===undefined ? "none" : s.p{n}.name)"#))
        .collect::<String>();
    format!(
        r#"
import {{pattern,handler,type InstanceRef,type PatternState,type Default,UI}} from "@commonfabric/pattern-language";
type Person = {{name:string}};
type State = {{title:Default<string,"card">;{slots}}};
const add = {add};
export const Page = pattern((s:PatternState<State>)=>({{
    title:s.title, who:"of "{who}, add:add(s), [UI]: <p>{{s.title}}</p>
}}));
"#
    )
}

const BOARD: &str = r#"
import {pattern,handler,type InstanceRef,type PatternState,type Default,UI} from "@commonfabric/pattern-language";
type Card = {title:string;who:string};
type State = {cards:Default<{card:InstanceRef<Card>}[],[]>};
const add = handler<{card:InstanceRef<Card>},State>(({card},s)=>{s.cards.push({card});});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), cards:s.cards, [UI]: <ul>{s.cards.map(row=><li>{row.card.title+" "+row.card.who}</li>)}</ul>
}));
"#;

async fn measured(rows: usize, references: usize) {
    const PEOPLE: usize = 20;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let person = pattern(&mut owner, target, PERSON, 1).await;
    let lock = pattern(&mut owner, target, &card(references), 2).await;
    let board = pattern(&mut owner, target, BOARD, 3).await;
    let mut people = vec![];
    for n in 0..PEOPLE {
        let name = [("name", text(&format!("person {n:02}")))];
        people.push(
            instance(&mut owner, target, &person, 10 + n as u8, &name)
                .await
                .1,
        );
    }
    let first = instance(&mut owner, target, &lock, 40, &[]).await;
    let names = (0..references).map(|n| format!("p{n}")).collect::<Vec<_>>();
    let given = names
        .iter()
        .zip(&people)
        .map(|(name, id)| (name.as_str(), Argument::Handle(*id)));
    super::super::part_lookups::call(&mut owner, first, "add", 41, given.collect()).await;
    let app = instance(&mut owner, target, &board, 42, &[]).await;
    let shown = vec![("card", Argument::Handle(first.1))];
    super::super::part_lookups::call(&mut owner, app, "add", 43, shown).await;
    drop(owner);
    server.stop().await;

    let mut store = Store::open(database(dir.path(), target.0)).unwrap();
    let made = (1..rows as u64)
        .map(|n| content_hash(&n.to_le_bytes()))
        .collect::<Vec<_>>();
    copy_instance(&mut store, first.1, &made);
    println!("{:?}", lock.relations.active.keys().collect::<Vec<_>>());
    let state = lock
        .relations
        .active
        .keys()
        .find(|k| k.contains("Page"))
        .unwrap()
        .clone();
    let cards = made.iter().enumerate().map(|(n, id)| {
        let to = |r: usize| people[((n + 1) * references + r) % PEOPLE];
        (*id, (0..references).map(|r| (people[r], to(r))).collect())
    });
    copy_rows(
        &mut store,
        &lock,
        &state,
        first.1,
        &cards.collect::<Vec<_>>(),
    );
    let listed = made.iter().map(|id| (app.1, [(first.1, *id)].into()));
    copy_rows(
        &mut store,
        &board,
        "entry#Page.cards",
        app.1,
        &listed.collect::<Vec<_>>(),
    );
    drop(store);

    let server = Server::start(dir.path(), 99).await;
    for round in 0..4 {
        let (cpu, wall) = (used(), std::time::Instant::now());
        let reply = open(&server, 1, app, &board).await;
        let ServerMessage::First(page) = reply else {
            panic!("no page: {reply:?}")
        };
        let (cpu, wall) = (used() - cpu, wall.elapsed());
        let all = [&page.rows[..], &page.dictionaries.identifiers].concat();
        let of: Vec<u8> = "card of "
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let times = all.windows(of.len()).filter(|part| *part == of).count();
        println!(
            "MEASURED rows {rows} references {references} round {round}: {cpu:.2} s CPU, {wall:?}, {times} shown, {} bytes",
            all.len()
        );
    }
    server.stop().await;
}

#[tokio::test]
async fn measure_long_lists() {
    for (rows, references) in [(100, 1), (2000, 1), (1500, 3), (5000, 0)] {
        measured(rows, references).await;
    }
}
