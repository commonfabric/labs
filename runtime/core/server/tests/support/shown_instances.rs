//! Instances that one page shows more than once, also through each other.

use super::*;
use commonfabric_core_server::directory::measurement::{OBSERVER, Observation};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
};

/// How often each instance was read through a reference to it.
static COMPOSED: Mutex<BTreeMap<[u8; 32], usize>> = Mutex::new(BTreeMap::new());
/// The instances that a read left out at a limit, with the limit.
static LEFT_OUT: Mutex<Vec<([u8; 32], &str)>> = Mutex::new(Vec::new());

fn observe() {
    OBSERVER.get_or_init(|| {
        |event| match event {
            Observation::Composed(instance) => {
                *COMPOSED.lock().unwrap().entry(instance).or_default() += 1;
            }
            Observation::LeftOut(instance, limit) => {
                LEFT_OUT.lock().unwrap().push((instance, limit));
            }
            _ => {}
        }
    });
}

/// Counts the reads of these instances. Other tests share the process.
fn composed(apps: &[Space]) -> usize {
    let counts = COMPOSED.lock().unwrap();
    apps.iter().filter_map(|app| counts.get(&app.1)).sum()
}

/// The limits that left out one of these instances.
fn limits(apps: &[Space]) -> BTreeSet<&'static str> {
    let left_out = LEFT_OUT.lock().unwrap();
    let named = |instance: &[u8; 32]| apps.iter().any(|app| app.1 == *instance);
    let named = left_out.iter().filter(|(instance, _)| named(instance));
    named.map(|(_, limit)| *limit).collect()
}

/// Shows another instance, and what that instance shows of its own.
const RING: &str = r#"
import {pattern,handler,isUnavailable,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type State = {title:string;card?:InstanceRef<{title:string,far:string}>};
const rename = handler<{},Pick<State,"title">>((_,s)=>{s.title="renamed "+s.title;});
export const Page = pattern((s:PatternState<State>)=>({
    title:s.title, rename:rename(s),
    far:s.card===undefined ? "none" : s.card.title,
    [UI]: <div>
        <p>{s.card===undefined ? "none" : s.card.title}</p>
        <p>{s.card===undefined ? "none" : isUnavailable(s.card.far) ? "cycle" : s.card.far}</p>
    </div>
}));
"#;

/// Creates the instances in order. Each shows the one created before it.
async fn chain(
    owner: &mut Socket,
    target: Space,
    lock: &PlanLock,
    n: u8,
    titles: &[&str],
) -> Vec<Space> {
    let mut made = Vec::<Space>::new();
    for (title, n) in titles.iter().zip(n..) {
        let mut inputs = vec![("title", text(title))];
        if let Some(previous) = made.last() {
            inputs.push(("card", Value::Ref(previous.1)));
        }
        made.push(instance(owner, target, lock, n, &inputs).await);
    }
    made
}

/// Sends the event `add` with a reference to an instance.
async fn add_card(owner: &mut Socket, app: Space, card: Space, n: u8) {
    use commonfabric_core_protocol::{
        argument::{Argument, encode_arguments},
        describe::Type,
    };
    let described = describe_app(owner, app).await;
    let verb = described.exports.iter().find(|e| e.name == "add").unwrap();
    let Some(Type::Record(fields)) = &verb.event else {
        panic!()
    };
    let card = [(fields[0].id, Argument::Handle(card.1))].into();
    let card = encode_arguments(&card).unwrap();
    let mut call = event(app, n, SpaceVerbId::Leave, card, None);
    call.handler = verb.id;
    call.plan = Some(described.plan_hash.0);
    assert_eq!(result(&invoke(owner, call).await), &Value::Unit);
}

// XSPACE-59 within one space. The input that closes a cycle is unavailable,
// and the other exports on the path keep their values.
#[tokio::test]
async fn instances_that_show_each_other_stay_readable() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    commit(
        &mut owner,
        target,
        10,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    let lock = pattern(&mut owner, target, RING, 1).await;
    let card = lock.exports.active["input:entry#Page.card"];
    let pair = chain(&mut owner, target, &lock, 100, &["ay", "bee"]).await;
    let three = chain(&mut owner, target, &lock, 110, &["one", "two", "three"]).await;
    for (n, ring) in [(20, &pair), (21, &three)] {
        let last = Value::Ref(ring.last().unwrap().1);
        bind_input(&mut owner, target, ring[0].1, card, n, last).await;
    }
    let check = async |server: &Server, first: &str| {
        for viewer in [1, 2] {
            for (app, near, far) in [
                (pair[0], "bee", "cycle"),
                (pair[1], first, "cycle"),
                (three[0], "three", "two"),
                (three[1], "one", "three"),
                (three[2], "two", "one"),
            ] {
                let page = shows(open(server, viewer, app, &lock).await, near);
                assert_value(&page.rows, text(far));
            }
        }
    };
    check(&server, "ay").await;
    let mut reader = watch(&server, 2, pair[1], &lock, "ay").await;
    invoke_unit(&mut owner, pair[0], "rename", 30).await;
    let updated = until(&mut reader, |frame, ended| {
        assert_eq!(ended, 0);
        frame
            .deltas
            .iter()
            .any(|d| contains_value(&d.delta, text("renamed ay")))
    });
    tokio::time::timeout(LIMIT, updated).await.unwrap();
    check(&server, "renamed ay").await;
    drop((owner, reader));
    server.stop().await;
    let server = Server::start(dir.path(), 99).await;
    check(&server, "renamed ay").await;
    server.stop().await;
}

// The end of a path that is too long is unavailable, not the whole page.
#[tokio::test]
async fn a_long_path_of_instances_ends_at_the_limit() {
    observe();
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let lock = pattern(&mut owner, target, RING, 1).await;
    let titles = (0..16).map(|n| format!("page {n}")).collect::<Vec<_>>();
    let titles = titles.iter().map(String::as_str).collect::<Vec<_>>();
    let made = chain(&mut owner, target, &lock, 100, &titles).await;
    for n in 2..made.len() {
        let page = shows(open(&server, 1, made[n], &lock).await, titles[n - 1]);
        assert_value(&page.rows, text(titles[n - 2]));
        // The page of the last instance that the path reaches is complete.
        let limits = limits(&made[..n]);
        assert_eq!(limits.contains("references"), n > 12, "{n}");
    }
    server.stop().await;
}

// Every path through these instances ends in a cycle. Seven instances have
// 1,956 paths from each of them.
#[tokio::test]
async fn a_group_that_shows_all_its_members_composes_few_of_its_paths() {
    observe();
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let source = r#"
import {pattern,handler,isUnavailable,type InstanceRef,type PatternState,type Default,UI} from "@commonfabric/pattern-language";
type Card = {title:string,far:{title:string}[]};
type State = {title:string;cards:Default<{card:InstanceRef<Card>}[],[]>};
const add = handler<{card:InstanceRef<Card>},Pick<State,"cards">>(({card},s)=>{s.cards.push({card});});
export const Page = pattern((s:PatternState<State>)=>({
    title:s.title, add:add(s), far:s.cards.map(row=>({title:row.card.title})),
    [UI]: <div><h1>{s.title}</h1>{s.cards.map(row=><p>{row.card.title}{isUnavailable(row.card.far) ? "cycle" : row.card.far.length}</p>)}</div>
}));
"#;
    let lock = pattern(&mut owner, target, source, 1).await;
    let titles = (0..7).map(|n| format!("member {n}")).collect::<Vec<_>>();
    let mut made = Vec::new();
    for (title, n) in titles.iter().zip(100..) {
        made.push(instance(&mut owner, target, &lock, n, &[("title", text(title))]).await);
    }
    let pairs = made.iter().flat_map(|a| made.iter().map(move |b| (*a, *b)));
    for ((app, card), n) in pairs.filter(|(app, card)| app != card).zip(120..) {
        add_card(&mut owner, app, card, n).await;
    }
    for (app, own) in made.iter().zip(&titles) {
        let before = composed(&made);
        let page = shows(open(&server, 1, *app, &lock).await, own);
        for title in titles.iter().filter(|title| *title != own) {
            assert_value(&page.rows, text(title));
        }
        let composed = composed(&made) - before;
        assert!((1..1000).contains(&composed), "{composed}");
    }
    assert!(limits(&made).contains("repeated"));
    server.stop().await;
}

// Each page contains the other page's view. The view that would contain
// itself is left out.
#[tokio::test]
async fn pages_that_contain_each_other_stay_readable() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let source = r#"
import {pattern,handler,type InstanceRef,type PatternState,type Default,UI} from "@commonfabric/pattern-language";
interface Shown {}
type State = {title:string;cards:Default<{card:InstanceRef<Shown>}[],[]>};
const add = handler<{card:InstanceRef<Shown>},Pick<State,"cards">>(({card},s)=>{s.cards.push({card});});
export const Page = pattern((s:PatternState<State>)=>({
    title:s.title, add:add(s),
    [UI]: <div><p>{s.title}</p>{s.cards.map(row=><div>{row.card}</div>)}</div>
}));
"#;
    let lock = pattern(&mut owner, target, source, 1).await;
    let ay = instance(&mut owner, target, &lock, 2, &[("title", text("ay"))]).await;
    let bee = instance(&mut owner, target, &lock, 3, &[("title", text("bee"))]).await;
    add_card(&mut owner, ay, bee, 4).await;
    add_card(&mut owner, bee, ay, 5).await;
    add_card(&mut owner, ay, ay, 6).await;
    drop(owner);
    server.stop().await;
    let server = Server::start(dir.path(), 99).await;
    for (app, own, other) in [(ay, "ay", "bee"), (bee, "bee", "ay")] {
        let page = shows(open(&server, 1, app, &lock).await, own);
        assert!(
            child_shows(&page.dictionaries.identifiers, false, other),
            "{own}"
        );
    }
    server.stop().await;
}

/// The root of a space whose instances wish for its two exports.
const WISHES: &str = r#"
import {pattern,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
type Shown = {title:string,far:string};
export const Page = pattern((s:PatternState<{own:InstanceRef<Shown>}>)=>({own:s.own}));
"#;

// XSPACE-59. A wish can lead back to the instance that makes it.
#[tokio::test]
async fn an_instance_that_wishes_for_itself_stays_readable() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, _) = setup(&server).await;
    let mut space = genesis(1, 1, 7);
    space.genesis.root = Some(commonfabric_core_ir::plan::LineageId([42; 32]));
    space.genesis.sign(&key(1)).unwrap();
    let home = (id(1), create(&mut owner, &space).await);
    let root = pattern_of(&mut owner, home, WISHES, 10, Some([42; 32])).await;
    let source = RING
        .replace("type InstanceRef,", "type InstanceRef,type Wish,")
        .replace(
            "card?:InstanceRef<{title:string,far:string}>",
            r#"card?:Wish<InstanceRef<{title:string,far:string}>,"home","own">"#,
        )
        .replace(
            r#""none" : s.card.title}</p>"#,
            r#""none" : isUnavailable(s.card.title) ? "itself" : s.card.title}</p>"#,
        );
    let lock = pattern(&mut owner, home, &source, 20).await;
    let app = instance(&mut owner, home, &lock, 21, &[("title", text("own"))]).await;
    let other = instance(&mut owner, home, &lock, 22, &[("title", text("other"))]).await;
    let args = [
        (1, Value::Bytes(vec![42; 32])),
        (
            2,
            Value::Record(
                [(
                    root.exports.active["input:entry#Page.own"],
                    Value::Ref(app.1),
                )]
                .into(),
            ),
        ),
        (3, Value::Bool(true)),
    ];
    let args = arguments(&args.into()).unwrap();
    let created = event(home, 23, SpaceVerbId::Instantiate, args, None);
    result(&invoke(&mut owner, created).await);

    // The other instance shows the title of the one that its wish finds. That
    // one finds itself, so its own card is unavailable.
    let page = shows(open(&server, 1, other, &lock).await, "own");
    assert_value(&page.rows, text("cycle"));
    let page = shows(open(&server, 1, app, &lock).await, "itself");
    assert_value(&page.rows, text("cycle"));
    server.stop().await;
}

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

// XSPACE-59. A list with a page for each row, which shows every person several
// times, is complete. Together the pages refer to the people more often than a
// read may compose instances again.
#[tokio::test]
async fn a_long_list_of_pages_shows_every_row() {
    const ROWS: usize = 56;
    const PEOPLE: usize = 20;
    const TIMES: usize = 4;
    observe();
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let card = r#"
import {pattern,handler,type InstanceRef,type PatternState,type Default,UI} from "@commonfabric/pattern-language";
type Person = {title:string};
type State = {title:Default<string,"card">;cards:Default<{card:InstanceRef<Person>}[],[]>};
const add = handler<{card:InstanceRef<Person>},Pick<State,"cards">>(({card},s)=>{s.cards.push({card});});
const rename = handler<{},Pick<State,"title">>((_,s)=>{s.title="renamed "+s.title;});
export const Page = pattern((s:PatternState<State>)=>({
    title:s.title, add:add(s), rename:rename(s),
    [UI]: <div>{s.cards.map(row=><p>{row.card.title}</p>)}</div>
}));
"#;
    let board = r#"
import {pattern,handler,type InstanceRef,type PatternState,type Default,UI} from "@commonfabric/pattern-language";
interface Shown {}
type State = {cards:Default<{card:InstanceRef<Shown>}[],[]>};
const add = handler<{card:InstanceRef<Shown>},State>(({card},s)=>{s.cards.push({card});});
export const Page = pattern((s:PatternState<State>)=>({
    cards:s.cards, add:add(s), [UI]: <div>{s.cards.map(row=><div>{row.card}</div>)}</div>
}));
"#;
    let card = pattern(&mut owner, target, card, 1).await;
    let board = pattern(&mut owner, target, board, 2).await;
    let mut people = Vec::new();
    for n in 0..PEOPLE {
        let title = text(&format!("person {n:02}"));
        let arguments = [("title", title)];
        people.push(instance(&mut owner, target, &card, 10 + n as u8, &arguments).await);
    }
    let first = instance(&mut owner, target, &card, 3, &[]).await;
    for (n, person) in (60..).zip(&people) {
        add_card(&mut owner, first, *person, n).await;
    }
    let app = instance(&mut owner, target, &board, 4, &[]).await;
    add_card(&mut owner, app, first, 100).await;
    drop(owner);
    server.stop().await;

    let file = sharded_path(&dir.path().join("directory/data"), target.0).join("space.sqlite");
    let made = (1..ROWS as u64).map(|n| content_hash(&n.to_le_bytes()));
    let made = made.collect::<Vec<_>>();
    let mut store = Store::open(&file).unwrap();
    copy_instance(&mut store, first.1, &made);
    let cards = "entry#Page.cards";
    let again = vec![(first.1, BTreeMap::new()); TIMES - 1];
    copy_rows(&mut store, &card, cards, first.1, &again);
    let shown = made.iter().map(|id| (*id, BTreeMap::new()));
    copy_rows(
        &mut store,
        &card,
        cards,
        first.1,
        &shown.collect::<Vec<_>>(),
    );
    let rows = made.iter().map(|id| (app.1, [(first.1, *id)].into()));
    copy_rows(&mut store, &board, cards, app.1, &rows.collect::<Vec<_>>());
    drop(store);

    let pages = |table: &[u8], delta: bool, title: &str| {
        let mounts = commonfabric_core_abi::resolve::mount_delivery(table, delta).unwrap();
        let shows = |w: &std::ops::Range<usize>| contains_value(&table[w.clone()], text(title));
        mounts.windows.iter().filter(|w| shows(w)).count()
    };
    let complete = |first: &FirstMessage, seventh: &str| {
        let table = &first.dictionaries.identifiers;
        for n in 0..PEOPLE {
            let title = format!("person {n:02}");
            let title = if n == 7 { seventh } else { &title };
            assert_eq!(pages(table, false, title), ROWS);
        }
    };
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let before = composed(&people);
    let tab = socket::authenticate_url(format!("ws://{}/ws", server.addr), 1).await;
    let view = board.views.active["entry#Page.[UI]"];
    let (space, id) = (app.0.to_vec(), app.1.to_vec());
    let (mut reader, page) = socket::subscription(tab, space, id, false, view).await;
    complete(&page, "person 07");
    // The read keeps what it has read of a person twice.
    assert_eq!(composed(&people) - before, 2 * PEOPLE);

    invoke_unit(&mut owner, people[7], "rename", 101).await;
    let changed = std::cell::Cell::new(0);
    let update = until(&mut reader, |frame, ended| {
        assert_eq!(ended, 0);
        let table = &frame.dictionaries.identifiers;
        changed.set(changed.get() + pages(table, true, "renamed person 07"));
        changed.get() == ROWS
    });
    tokio::time::timeout(LIMIT, update).await.unwrap();
    let ServerMessage::First(page) = open(&server, 1, app, &board).await else {
        panic!()
    };
    complete(&page, "renamed person 07");
    let made = made.iter().map(|id| (app.0, *id));
    let shown = [first].into_iter().chain(people).chain(made);
    assert_eq!(limits(&shown.collect::<Vec<_>>()), [].into());
    server.stop().await;
}
