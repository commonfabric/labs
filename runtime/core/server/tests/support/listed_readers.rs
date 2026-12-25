//! Who reads a value whose own label names a list of people.
//!
//! No pattern stores such a label yet, so the tests write it into the closed store
//! of a space.

use commonfabric_core_compiler::PlanLock;
use commonfabric_core_kernel::{Atom, Group, Label};
use commonfabric_core_store::{
    binding::Store,
    labels::LabelStore,
    schema::{RelationKey, Value as Stored},
};

use super::{
    cross_space_verbs::holds,
    edited_roles::{
        ANA, BAKERY, BEN, CARL, EVERYWHERE, FIRST, LATER, NOWHERE, admit, gets, gets_words, loses,
        once, people, received, stay,
    },
    instance_bindings::{database, instance, lineage, pattern},
    roles::agent,
    *,
};

/// The bakery without a declaration of readers.
fn plain() -> String {
    BAKERY
        .replace(
            "Confidential<Default<{text: string}[], []>, Bakers>",
            "Default<{text: string}[], []>",
        )
        .replace("Confidential<string, Bakers>", "string")
}

/// The list of bakers of an instance.
fn bakers(app: Space, page: &PlanLock) -> Group {
    let relation = page.relations.active["entry#Page/PerSpace"];
    Group {
        space: app.0,
        instance: app.1,
        input: page.exports.active["input:entry#Page.bakers"],
        relation,
        field: page.fields[&relation].active["bakers"],
    }
}

/// Gives a label to every stored note and recipe that has the words `note`.
fn label(dir: &std::path::Path, space: Space, page: &PlanLock, note: &str, readers: Vec<Atom>) {
    let mut store = Store::open(database(dir, space.0)).unwrap();
    let label = Label {
        confidentiality: vec![readers],
        integrity: vec![],
    };
    let class = LabelStore::open(&store)
        .unwrap()
        .write(&mut store, |tx| tx.intern_class(label))
        .unwrap();
    for list in ["notes", "recipes"] {
        let relation = page.relations.active[&format!("entry#Page.{list}")];
        let field = page.fields[&relation].active["text"];
        let key = RelationKey {
            lineage: lineage(page),
            relation: RelationId(relation),
        };
        let mut found = false;
        for mut row in store.read(|s| s.scan_relation(key)).unwrap() {
            if row.fields[&field] == Stored::Text(note.as_bytes().into()) {
                row.field_labels.insert(field, class);
                store.write(|w| w.upsert(key, &row)).unwrap();
                found = true;
            }
        }
        assert!(found, "{list}");
    }
}

/// The value follows the list at every read, although its label stays the same.
#[tokio::test]
async fn a_value_for_a_list_is_for_whoever_is_in_it_now() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut ana, space) = setup(&server).await;
    admit(&mut ana, space).await;
    let page = pattern(&mut ana, space, &plain(), 20).await;
    let given = [("bakers", people(&[ANA, BEN]))];
    let app = instance(&mut ana, space, &page, 21, &given).await;
    let other = instance(&mut ana, space, &page, 22, &given).await;
    invoke_unit(&mut ana, app, "first", 23).await;
    drop(ana);
    server.stop().await;
    let readers = vec![Atom::Group(Box::new(bakers(app, &page)))];
    label(dir.path(), space, &page, FIRST, readers);

    let mut server = Server::start(dir.path(), 99).await;
    let mut results = vec![];
    for (who, expected) in [(ANA, EVERYWHERE), (BEN, EVERYWHERE), (CARL, NOWHERE)] {
        let found = gets(&server, who, app, &page, FIRST).await;
        results.push((format!("{who} at first"), found, expected));
    }
    let mut ana = server.connect(ANA).await;
    let mut carl = server.connect(CARL).await;
    // The list of another instance does not count.
    invoke_unit(&mut carl, other, "join", 24).await;
    let found = gets(&server, CARL, app, &page, FIRST).await;
    results.push(("Carl, in another list".into(), found, NOWHERE));
    invoke_unit(&mut carl, app, "join", 25).await;
    let found = gets(&server, CARL, app, &page, FIRST).await;
    results.push(("Carl, after joining".into(), found, EVERYWHERE));

    let mut bens_page = stay(&server, BEN, app, &page).await;
    let mut anas_page = stay(&server, ANA, app, &page).await;
    let mut bens_agent = agent(&server, BEN, true).await;
    let read = once(&mut bens_agent, app, &page, "shown").await;
    results.push(("Ben's agent".into(), [holds(&read, FIRST); 4], EVERYWHERE));
    invoke_unit(&mut ana, app, "alone", 26).await;
    let lost = loses(&mut bens_page).await;
    results.push(("Ben's open page loses it".into(), [lost; 4], EVERYWHERE));
    let read = once(&mut bens_agent, app, &page, "shown").await;
    results.push((
        "Ben's agent, after Ben left".into(),
        [holds(&read, FIRST); 4],
        NOWHERE,
    ));
    // The later note has no readers of its own. Ana's page goes on.
    invoke_unit(&mut ana, app, "later", 27).await;
    let shown = gets_words(&mut anas_page, LATER).await;
    results.push(("Ana's open page".into(), [shown; 4], EVERYWHERE));
    let shown = holds(&received(&mut bens_page).await, FIRST);
    results.push(("Ben's open page, later".into(), [shown; 4], NOWHERE));

    drop((ana, carl, bens_page, anas_page, bens_agent));
    server.stop().await;
    server = Server::start(dir.path(), 99).await;
    for (who, expected) in [(ANA, EVERYWHERE), (BEN, NOWHERE), (CARL, NOWHERE)] {
        let found = gets(&server, who, app, &page, FIRST).await;
        results.push((format!("{who} after a restart"), found, expected));
    }
    server.stop().await;
    results.retain(|(_, found, expected)| found != expected);
    assert!(results.is_empty(), "{results:#?}");
}

/// "Me or the bakers" is for the person also while the list is empty.
#[tokio::test]
async fn a_value_for_a_person_or_a_list_needs_only_one_of_them() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut ana, space) = setup(&server).await;
    admit(&mut ana, space).await;
    let page = pattern(&mut ana, space, &plain(), 20).await;
    let given = [("bakers", people(&[]))];
    let app = instance(&mut ana, space, &page, 21, &given).await;
    invoke_unit(&mut ana, app, "first", 22).await;
    drop(ana);
    server.stop().await;
    let readers = vec![
        Atom::User(did(&id(ANA))),
        Atom::Group(Box::new(bakers(app, &page))),
    ];
    label(dir.path(), space, &page, FIRST, readers);

    let server = Server::start(dir.path(), 99).await;
    for (who, expected) in [(ANA, EVERYWHERE), (BEN, NOWHERE)] {
        let found = gets(&server, who, app, &page, FIRST).await;
        assert_eq!(found, expected, "{who}");
    }
    let mut ben = server.connect(BEN).await;
    invoke_unit(&mut ben, app, "join", 23).await;
    for (who, expected) in [(ANA, EVERYWHERE), (BEN, EVERYWHERE), (CARL, NOWHERE)] {
        let found = gets(&server, who, app, &page, FIRST).await;
        assert_eq!(found, expected, "{who} after Ben joined");
    }
    server.stop().await;
}
