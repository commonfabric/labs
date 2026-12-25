//! Who is in the lists that labels name, while lists, inputs and labels change.

#![cfg(all(feature = "server", not(target_arch = "wasm32")))]
#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use commonfabric_core_abi::space::Genesis;
use commonfabric_core_identity::MlDsa65Did;
use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_kernel::{Atom, Group, Label};
use commonfabric_core_store::{
    binding::{Error, Row, RowLabels, Store},
    events::PrincipalId,
    instances::{Binding, Instance, Labeled, Link, Source},
    labels::LabelStore,
    schema::{Index, RelationKey, Value},
};

const SPACE: [u8; 32] = [7; 32];
const LINEAGE: LineageId = LineageId([13; 32]);
const STATE: RelationKey = RelationKey {
    lineage: LINEAGE,
    relation: RelationId(1),
};
const BAKERS: InputId = InputId(1);
const FIELD: u32 = 2;
const ANA: PrincipalId = PrincipalId([1; 32]);
const BEN: PrincipalId = PrincipalId([2; 32]);
const CARL: PrincipalId = PrincipalId([3; 32]);

/// A plan whose shared state has a list of people.
fn plan() -> ExecutablePlan {
    let field = FieldDef {
        ty: FieldType {
            ty: TypeId(1),
            optional: false,
            requires_integrity: None,
        },
        nested_path: None,
        storage: StorageClass::Column,
        default: None,
        floor: None,
        write_ceiling: None,
    };
    let state = RelationDef {
        row_type: TypeId(0),
        kind: RowKind::Record,
        scope: Scope::PerSpace,
        fields: [(FieldId(FIELD), field)].into(),
        owner_column: None,
        policies: Default::default(),
        allow_skip: true,
        indexes: BTreeMap::new(),
        source: RelationSource::Stored,
    };
    ExecutablePlan {
        header: Header {
            format_version: 1,
            language_version: 1,
            execution_profile: ProfileHash([0; 32]),
            lineage: LINEAGE,
        },
        types: vec![TypeDef::String, TypeDef::Array { element: TypeId(0) }],
        relations: [(STATE.relation, state)].into(),
        inputs: BTreeMap::new(),
        queries: BTreeMap::new(),
        views: BTreeMap::new(),
        constants: Vec::new(),
        functions: Vec::new(),
        handlers: BTreeMap::new(),
        rules: BTreeMap::new(),
        effects: BTreeMap::new(),
        templates: BTreeMap::new(),
        sub_plans: BTreeMap::new(),
        policies: BTreeMap::new(),
        labels: BTreeMap::new(),
        interface: Default::default(),
    }
}

fn list(people: &[PrincipalId]) -> Value {
    let person = |person: &PrincipalId| {
        let did = MlDsa65Did::from_digest(person.0);
        Some(Value::Text(did.as_str().as_bytes().into()))
    };
    Value::Array(people.iter().map(person).collect())
}

fn given(value: Value) -> Binding {
    Binding {
        source: Source::Value(Labeled { value, label: 0 }),
        fields: Default::default(),
        allow_skip: false,
    }
}

/// The shared state of `instance`, in a row that has the instance's number.
fn state(instance: u8, bakers: Value) -> Row {
    Row {
        id: [instance; 32],
        partition: 0,
        owner: [instance; 32],
        issuer: None,
        labels: RowLabels::default(),
        expiry: None,
        version: 0,
        occurrence: None,
        fields: [(FIELD, bakers)].into(),
        field_labels: [(FIELD, 0)].into(),
        reference_labels: BTreeMap::new(),
        visibility: [(Index::Owner, 0)].into(),
    }
}

/// A link to the list in the shared state of `instance`.
fn link(instance: u8) -> Binding {
    Binding {
        source: Source::Reference(Link {
            instance: [instance; 32],
            relation: STATE.relation.0,
            row: [instance; 32],
            field: FIELD,
            label: 0,
            supplier: 0,
            writable: false,
        }),
        fields: Default::default(),
        allow_skip: false,
    }
}

fn bakers(instance: u8) -> Group {
    Group {
        space: SPACE,
        instance: [instance; 32],
        input: BAKERS.0,
        relation: STATE.relation.0,
        field: FIELD,
    }
}

struct Space {
    _dir: tempfile::TempDir,
    store: Store,
}

impl Space {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("space")).unwrap();
        let founder = Genesis {
            space_id: SPACE,
            first_owner: ANA,
            root_lineage: None,
            created_at_ms: 0,
        };
        store.initialize_space(founder).unwrap();
        store.prepare_instances().unwrap();
        store.install_plan(&plan()).unwrap();
        Self { _dir: dir, store }
    }

    fn create(&mut self, instance: u8, bakers: Binding) {
        let made = Instance {
            id: Id::from_bytes([instance; 32]),
            plan: executable_hash(&plan()).unwrap(),
            owner: None,
            lineage: LINEAGE,
        };
        let inputs = [(BAKERS, bakers)].into();
        self.store
            .write(|w| w.create_instance(made, &inputs))
            .unwrap();
    }

    /// Stores a label that admits whoever is in the list of `instance`.
    fn name(&mut self, group: Group) {
        let label = Label {
            confidentiality: vec![vec![Atom::Group(Box::new(group))]],
            integrity: vec![],
        };
        let mut labels = LabelStore::open(&self.store).unwrap();
        labels
            .write(&mut self.store, |tx| tx.intern_class(label))
            .unwrap();
    }

    fn save(&mut self, instance: u8, people: &[PrincipalId]) {
        let row = state(instance, list(people));
        self.store.write(|w| w.upsert(STATE, &row)).unwrap();
    }

    fn remove(&mut self, instance: u8) {
        let id = [instance; 32];
        assert!(self.store.write(|w| w.delete(STATE, &id)).unwrap());
    }

    /// The instances whose lists name `person`.
    fn of(&self, person: PrincipalId) -> Vec<u8> {
        match self.store.lists().naming(person, 0) {
            Some(Atom::InGroups { principal, groups }) => {
                assert_eq!(principal, MlDsa65Did::from_digest(person.0).as_str());
                groups.iter().map(|group| group.instance[0]).collect()
            }
            None => vec![],
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn a_stored_list_counts_before_the_given_one() {
    let mut space = Space::new();
    space.create(10, given(list(&[BEN])));
    assert!(space.of(BEN).is_empty(), "no label names the list");

    space.name(bakers(10));
    assert_eq!(space.of(BEN), [10]);

    space.save(10, &[CARL]);
    assert!(space.of(BEN).is_empty());
    assert_eq!(space.of(CARL), [10]);

    space.save(10, &[]);
    assert!(space.of(CARL).is_empty());

    space.remove(10);
    assert_eq!(space.of(BEN), [10]);
}

#[test]
fn a_replaced_input_changes_the_people() {
    let mut space = Space::new();
    space.create(10, given(list(&[BEN])));
    space.name(bakers(10));
    let next = given(list(&[CARL]));
    let id = Id::from_bytes([10; 32]);
    space.store.write(|w| w.rebind(id, BAKERS, &next)).unwrap();
    assert!(space.of(BEN).is_empty());
    assert_eq!(space.of(CARL), [10]);
}

#[test]
fn a_linked_list_has_the_people_of_its_row() {
    let mut space = Space::new();
    space.create(10, given(list(&[])));
    space.save(10, &[BEN]);
    space.create(11, link(10));
    space.name(bakers(11));
    assert_eq!(space.of(BEN), [11]);

    space.save(10, &[CARL]);
    assert!(space.of(BEN).is_empty());
    assert_eq!(space.of(CARL), [11]);

    space.remove(10);
    assert!(space.of(CARL).is_empty());
}

#[test]
fn a_list_that_cannot_be_read_names_nobody() {
    let mut space = Space::new();
    space.create(10, given(list(&[BEN])));
    let mut word = list(&[BEN]);
    let Value::Array(items) = &mut word else {
        unreachable!()
    };
    items.push(Some(Value::Text(b"Ben".as_slice().into())));
    space.create(11, given(word));
    let elsewhere = Group {
        space: [8; 32],
        ..bakers(10)
    };
    let missing = Group {
        input: 9,
        ..bakers(10)
    };
    for group in [bakers(11), bakers(12), elsewhere, missing] {
        space.name(group);
        assert!(space.of(BEN).is_empty(), "{group:?}");
    }

    // The instance can come after the label.
    space.create(12, given(list(&[BEN])));
    assert_eq!(space.of(BEN), [12]);
}

#[test]
fn a_failed_transaction_changes_no_list() {
    let mut space = Space::new();
    space.create(10, given(list(&[BEN])));
    space.name(bakers(10));
    let failed: Result<(), _> = space.store.write(|w| {
        w.upsert(STATE, &state(10, list(&[CARL])))?;
        Err(Error::Format("stop"))
    });
    assert!(failed.is_err());
    assert_eq!(space.of(BEN), [10]);
    assert!(space.of(CARL).is_empty());
}

#[test]
fn an_opened_store_and_every_reader_know_the_lists() {
    let mut space = Space::new();
    space.create(10, given(list(&[])));
    space.save(10, &[BEN]);
    space.name(bakers(10));
    let labels = LabelStore::open(&space.store).unwrap();
    let path = space.store.path().to_owned();

    space.save(10, &[CARL]);
    let facts = labels.reader_facts(CARL, 0);
    assert!(matches!(&facts[..], [Atom::User(_), Atom::InGroups { .. }]));
    assert_eq!(labels.reader_facts(BEN, 0).len(), 1);

    let Space { _dir, store } = space;
    drop((store, labels));
    let store = Store::open(path).unwrap();
    let space = Space { _dir, store };
    assert_eq!(space.of(CARL), [10]);
    assert!(space.of(BEN).is_empty());
}

#[test]
fn a_change_replaces_only_the_entries_of_its_list() {
    let mut space = Space::new();
    for instance in 10..60 {
        space.create(instance, given(list(&[BEN])));
        space.name(bakers(instance));
    }
    let groups = |space: &Space| match space.store.lists().naming(BEN, 0) {
        Some(Atom::InGroups { groups, .. }) => groups,
        other => panic!("{other:?}"),
    };
    let before = groups(&space);
    assert_eq!(before.len(), 50);

    space.save(20, &[BEN, CARL]);
    assert!(std::sync::Arc::ptr_eq(&before, &groups(&space)));
    assert_eq!(space.of(CARL), [20]);
}
