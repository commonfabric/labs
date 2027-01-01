//! What an instance input may name, checked in a real SQLite file.

#![cfg(all(feature = "server", not(target_arch = "wasm32")))]
#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use commonfabric_core_ir::{
    identity::Id,
    plan::{InputId, LineageId, PlanHash},
};
use commonfabric_core_store::{
    binding::{Error, Result, Store},
    instances::{Binding, ExternalInstance, Instance, InstanceSource, Labeled, Source, VerbSource},
    schema::Value,
};

const INPUT: InputId = InputId(1);
const PROVIDER: PlanHash = PlanHash([2; 32]);

fn instance(id: u8, plan: PlanHash, owner: Option<Id>) -> Instance {
    Instance {
        id: Id::from_bytes([id; 32]),
        plan,
        owner,
        lineage: LineageId(plan.0),
    }
}

fn consumer() -> Instance {
    instance(10, PlanHash([1; 32]), None)
}

fn provider() -> Instance {
    instance(20, PROVIDER, None)
}

/// The consumer's input, naming `target` as an instance of the provider's plan.
fn edge(target: Id) -> InstanceSource {
    InstanceSource {
        instance: *target.as_bytes(),
        provider: PROVIDER.0,
        consumer: consumer().plan.0,
        input: INPUT.0,
        interface: 0,
        label: 0,
    }
}

fn binding(source: Source) -> BTreeMap<InputId, Binding> {
    let binding = Binding {
        source,
        fields: Default::default(),
        allow_skip: false,
    };
    [(INPUT, binding)].into()
}

fn space() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space")).unwrap();
    store.prepare_instances().unwrap();
    (dir, store)
}

fn create(store: &mut Store, child: Instance, source: Source) -> Result<()> {
    store.write(|w| w.create_instance(child, &binding(source)))
}

fn refused<T: std::fmt::Debug>(result: Result<T>, reason: &str) {
    assert!(
        matches!(&result, Err(Error::Format(text)) if *text == reason),
        "{result:?}, expected {reason}"
    );
}

#[test]
fn a_configured_collection_excludes_only_other_top_level_instances_of_its_lineage() -> Result<()> {
    let (_dir, mut store) = space();
    let root = provider();
    let sibling = instance(30, PROVIDER, None);
    let child = instance(40, PROVIDER, Some(root.id));
    for row in [root, consumer(), sibling, child] {
        store.write(|w| w.create_instance(row, &BTreeMap::new()))?;
    }
    let mut reader = store.reader()?;
    reader.read(|_| Ok(()))?;
    reader.take_work();
    let others = reader.read(|s| s.other_instance_owners(root.lineage, *root.id.as_bytes()))?;
    assert_eq!(others, [*sibling.id.as_bytes()].into());
    // The snapshot version and the sibling.
    assert_eq!(reader.take_work().rows_read, 2);
    Ok(())
}

#[test]
fn the_order_of_two_visits_to_a_page_does_not_change_its_instance_reads() -> Result<()> {
    let (dir, mut store) = space();
    let cards = [consumer(), provider(), instance(30, PROVIDER, None)];
    for card in cards {
        store.write(|w| w.create_instance(card, &BTreeMap::new()))?;
    }
    let other = rusqlite::Connection::open(dir.path().join("space"))?;
    for second in [cards, [cards[2], cards[0], cards[1]]] {
        let mut reader = store.reader()?;
        reader.read(|_| Ok(()))?;
        reader.take_work();
        reader.read(|s| {
            for card in cards.into_iter().chain(second) {
                assert_eq!(s.instance(card.id)?, Some(card));
            }
            Ok(())
        })?;
        // One row of version numbers and one row per instance.
        assert_eq!(reader.take_work().rows_read, 1 + cards.len() as u64);
    }
    let mut reader = store.reader()?;
    reader.read(|s| {
        for card in cards {
            assert_eq!(s.instance(card.id)?, Some(card));
        }
        other.execute("DELETE FROM instances", [])?;
        assert_eq!(s.instance(cards[0].id)?, Some(cards[0]));
        Ok(())
    })?;
    for card in cards {
        assert_eq!(reader.read(|s| s.instance(card.id))?, None);
    }
    Ok(())
}

#[test]
fn a_reader_reuses_inputs_only_for_the_same_instance_and_snapshot() -> Result<()> {
    let (dir, mut store) = space();
    let id = consumer().id;
    let input = |n| {
        Source::Value(Labeled {
            value: Value::Int(n),
            label: 0,
        })
    };
    create(&mut store, consumer(), input(1))?;
    create(&mut store, provider(), input(2))?;
    let mut reader = store.reader()?;
    assert_eq!(
        reader.read(|s| s.authenticated_bindings(provider()))?,
        binding(input(2))
    );
    assert_eq!(
        reader.read(|s| s.authenticated_bindings(consumer()))?,
        binding(input(1))
    );
    reader.take_work();
    reader.read(|s| {
        for _ in 0..5 {
            assert_eq!(s.authenticated_bindings(consumer())?, binding(input(1)));
        }
        Ok(())
    })?;
    // Only the version check reads SQLite.
    let work = reader.take_work();
    assert_eq!(work.rows_read, 1);
    assert!(work.read_steps < 30, "{work:?}");

    store.write(|w| w.rebind(id, INPUT, &binding(input(3))[&INPUT]))?;
    reader.read(|s| {
        assert_eq!(s.authenticated_bindings(consumer())?, binding(input(3)));
        rusqlite::Connection::open(dir.path().join("space"))?
            .execute("DELETE FROM bindings", [])?;
        assert_eq!(s.authenticated_bindings(consumer())?, binding(input(3)));
        Ok(())
    })?;
    assert!(reader.read(|s| s.bindings(id))?.is_empty());
    Ok(())
}

#[test]
fn a_large_input_is_read_without_retaining_a_second_copy() -> Result<()> {
    let (_dir, mut store) = space();
    let source = Source::Value(Labeled {
        value: Value::Text(vec![b'a'; 8192]),
        label: 0,
    });
    create(&mut store, consumer(), source.clone())?;
    let read =
        |s: &commonfabric_core_store::binding::Snapshot<'_>| s.authenticated_bindings(consumer());
    store.read(read)?;
    let (inputs, work) = store.read_counted(read)?;
    assert_eq!(inputs, binding(source));
    assert_eq!(work.rows_read, 2);
    Ok(())
}

#[test]
fn an_input_names_an_instance_of_another_space_by_its_recorded_address() {
    let (dir, mut store) = space();
    let board = ExternalInstance {
        space: [5; 32],
        instance: provider().id,
    };
    let source = Source::Instance(edge(board.handle()));
    refused(
        create(&mut store, consumer(), source.clone()),
        "Invalid instance binding",
    );

    store.write(|w| w.bind_external_instance(board)).unwrap();
    create(&mut store, consumer(), source.clone()).unwrap();
    let stored = |store: &Store| store.read(|s| s.authenticated_bindings(consumer()));
    assert_eq!(stored(&store).unwrap(), binding(source));

    // The binding names the plan and the input that it is for.
    let mut other_input = edge(board.handle());
    other_input.input += 1;
    let mut other_plan = edge(board.handle());
    other_plan.consumer = [9; 32];
    for (id, edge) in [(11, other_input), (12, other_plan)] {
        let child = instance(id, consumer().plan, None);
        refused(
            create(&mut store, child, Source::Instance(edge)),
            "Invalid instance binding",
        );
    }

    // The handle is a digest, so without the address nothing says which
    // instance the stored input means.
    rusqlite::Connection::open(dir.path().join("space"))
        .unwrap()
        .execute("DELETE FROM external_instances", [])
        .unwrap();
    refused(stored(&store), "Invalid instance binding");
}

#[test]
fn an_input_names_an_instance_of_its_own_space_only_with_the_plan_it_runs() {
    let (_dir, mut store) = space();
    let source = Source::Instance(edge(provider().id));
    refused(
        create(&mut store, consumer(), source.clone()),
        "Invalid instance binding",
    );
    store
        .write(|w| w.create_instance(provider(), &BTreeMap::new()))
        .unwrap();
    let mut other = edge(provider().id);
    other.provider = [9; 32];
    refused(
        create(&mut store, consumer(), Source::Instance(other)),
        "Invalid instance binding",
    );
    refused(
        create(
            &mut store,
            consumer(),
            Source::Instance(edge(consumer().id)),
        ),
        "Invalid instance binding",
    );
    create(&mut store, consumer(), source.clone()).unwrap();
    assert_eq!(
        store
            .read(|s| s.authenticated_bindings(consumer()))
            .unwrap(),
        binding(source)
    );
    let mut stale = consumer();
    stale.plan = PlanHash([9; 32]);
    refused(
        store.read(|s| s.authenticated_bindings(stale)),
        "Stale consumer",
    );
}

#[test]
fn a_captured_verb_belongs_to_its_statement_and_is_published_once() {
    let (_dir, mut store) = space();
    store
        .write(|w| w.create_instance(provider(), &BTreeMap::new()))
        .unwrap();
    let statement = Id::from_bytes([30; 32]);
    let child = instance(10, consumer().plan, Some(statement));
    let verb = VerbSource {
        target: edge(provider().id),
        handle: [31; 32],
        handler: 3,
        captured_input: 4,
        relation: 5,
        statement: *statement.as_bytes(),
        principal: "alice".into(),
        session: b"tab".into(),
    };
    let captured = |verb: &VerbSource| Source::Verb(Box::new(verb.clone()));

    let elsewhere = VerbSource {
        statement: [32; 32],
        ..verb.clone()
    };
    let nobody = VerbSource {
        principal: String::new(),
        ..verb.clone()
    };
    let no_session = VerbSource {
        session: vec![],
        ..verb.clone()
    };
    for invalid in [elsewhere, nobody, no_session] {
        refused(
            create(&mut store, child, captured(&invalid)),
            "Invalid verb owner",
        );
    }

    create(&mut store, child, captured(&verb)).unwrap();
    assert_eq!(
        store.read(|s| s.authenticated_bindings(child)).unwrap(),
        binding(captured(&verb))
    );
    let claim = |store: &mut Store, principal: &str, session: &[u8]| {
        store.write(|w| w.claim_verb(child.id, &verb, principal, session))
    };
    refused(claim(&mut store, "bob", b"tab"), "Wrong publishing session");
    refused(
        claim(&mut store, "alice", b"other tab"),
        "Wrong publishing session",
    );
    claim(&mut store, "alice", b"tab").unwrap();
    refused(
        claim(&mut store, "alice", b"tab"),
        "Stale or consumed capture",
    );
}
