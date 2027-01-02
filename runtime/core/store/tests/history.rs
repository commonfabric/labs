//! T-LIFE-8 against a file-backed store, including close and reopen.

#![cfg(all(feature = "server", not(target_arch = "wasm32")))]
#![forbid(unsafe_code)]

use std::{collections::BTreeMap, num::NonZeroU64, path::Path};

use commonfabric_core_ir::identity::Id;
use commonfabric_core_ir::plan::{
    self, AtomParameter, ElementIdentity, Evaluation, ExecutablePlan, FieldDef, FieldId, FieldType,
    Header, IntegrityExpr, LineageId, NodeId, Operator, PlanHash, PolicyAtom, PolicyDef, PolicyId,
    QueryDef, QueryEdge, QueryId, QueryNode, RelationDef, RelationId, RelationSource, RowKind,
    RowSetMode, Scope, StorageClass, Text, TypeDef, TypeId, ViewInput, atom_kind, executable_hash,
};
use commonfabric_core_kernel::{Atom, IntegrityAtom, IntegrityPattern, KernelFault, Label};
use commonfabric_core_store::{
    binding::{self, Row, RowLabels, SenderLimits, Store, Writer},
    events::{AdmissionConfig, EventAdmission, IngressReservations, PrincipalId},
    history::{
        Branch, Error, FloorFailure, HOST, Input, Location, RecoveryRefusalReport, RewindReport,
        SkipReason, UndoReport, merge_branch, recover, rewind_to_timestamp_ms, undo,
    },
    instances::Instance,
    labels::{ConsumedClaim, Grant, LabelStore, PolicyKey},
    log::{self, EventOutcome, LoggedArgument, RefusalReason},
    members::{Role, Subject},
    outbox::{self, Egress, Outbox, OutboxResponse},
    schema::{
        BlobRef, Index, RelationKey, Value,
        outcome::{ReasonClass, Unsupported},
    },
    search,
    sequencer::{
        BatchLimits, BatchOptions, EventOverlay, OutboxEntry, OverlayView, QueuedEvent, Sequencer,
    },
    space::Genesis,
};

const OWNER: PrincipalId = PrincipalId([1; 32]);
const WRITER: PrincipalId = PrincipalId([2; 32]);
const R: RelationKey = RelationKey {
    lineage: LineageId([3; 32]),
    relation: RelationId(1),
};
const P: PolicyKey = (R.lineage, PolicyId(1));
const CLAIM: ConsumedClaim = ConsumedClaim {
    class: 0,
    id: [9; 32],
};

fn declaration(readers: &[&str], author: Option<&str>) -> PolicyDef {
    claim(readers, atom_kind::AUTHORED_BY, author)
}

fn claim(readers: &[&str], kind: u32, author: Option<&str>) -> PolicyDef {
    let atom = |kind, name: &str| PolicyAtom {
        kind,
        parameters: vec![AtomParameter::Principal {
            value: Text::from(name),
        }],
        guards: Default::default(),
        evidence: Default::default(),
    };
    PolicyDef {
        confidentiality: plan::Confidentiality {
            clauses: readers
                .iter()
                .map(|name| plan::PolicyClause {
                    alternatives: [atom(atom_kind::USER, name)].into(),
                })
                .collect(),
        },
        integrity: author.map_or(IntegrityExpr::None, |name| IntegrityExpr::Atom {
            atom: atom(kind, name),
        }),
        authorship: None,
        represented_principal: None,
        authorized_writers: None,
    }
}

fn plan() -> ExecutablePlan {
    let fields: BTreeMap<_, _> = [(1, 0), (2, 0), (3, 1)]
        .into_iter()
        .map(|(id, ty)| {
            (
                FieldId(id),
                FieldDef {
                    ty: FieldType {
                        ty: TypeId(ty),
                        optional: true,
                        requires_integrity: None,
                    },
                    storage: StorageClass::Column,
                    nested_path: None,
                    default: None,
                    floor: (id == 1).then_some(P.1),
                    write_ceiling: None,
                },
            )
        })
        .collect();
    ExecutablePlan {
        header: Header {
            format_version: 1,
            language_version: 1,
            execution_profile: commonfabric_core_ir::plan::BOOTSTRAP_EXECUTION_PROFILE,
            lineage: R.lineage,
        },
        types: vec![
            TypeDef::Int,
            TypeDef::Bytes,
            TypeDef::Row {
                fields: fields.iter().map(|(&id, f)| (id, f.ty.clone())).collect(),
            },
        ],
        relations: BTreeMap::from([(
            R.relation,
            RelationDef {
                row_type: TypeId(2),
                kind: RowKind::Record,
                scope: Scope::PerSpace,
                fields,
                owner_column: None,
                policies: Default::default(),
                allow_skip: false,
                indexes: Default::default(),
                source: RelationSource::Stored,
            },
        )]),
        policies: BTreeMap::from([(P.1, declaration(&[], None))]),
        inputs: Default::default(),
        queries: Default::default(),
        views: Default::default(),
        constants: vec![],
        functions: vec![],
        handlers: Default::default(),
        rules: Default::default(),
        effects: Default::default(),
        templates: Default::default(),
        sub_plans: Default::default(),
        labels: Default::default(),
        interface: Default::default(),
    }
}

fn setup(path: &Path) -> Store {
    let mut s = Store::open(path).unwrap();
    s.install_plan(&plan()).unwrap();
    for (actor, role) in [(OWNER, Role::Owner), (WRITER, Role::Writer)] {
        s.set_member(Subject::Principal(actor), Some(role)).unwrap();
    }
    declare(&mut s, declaration(&[], None));
    s
}

fn declare(s: &mut Store, def: PolicyDef) {
    LabelStore::open(s)
        .unwrap()
        .write(s, |tx| tx.record_policy(P, def))
        .unwrap();
}

fn row(id: u8, n: i64) -> Row {
    Row {
        id: [id; 32],
        partition: 0,
        owner: OWNER.0,
        issuer: None,
        labels: RowLabels::default(),
        expiry: None,
        version: 0,
        occurrence: None,
        fields: BTreeMap::from([(1, Value::Int(n))]),
        field_labels: BTreeMap::new(),
        reference_labels: BTreeMap::new(),
        visibility: BTreeMap::from([(Index::Owner, 0)]),
    }
}

fn get(s: &Store, id: u8) -> Option<Row> {
    s.reader()
        .unwrap()
        .read(|snap| snap.get(R, &[id; 32]))
        .unwrap()
}

fn batch(s: &Store, id: u64) -> Option<log::BatchRecord> {
    s.reader()
        .unwrap()
        .read(|snap| log::read_batch(snap, 0, id))
        .unwrap()
}

fn input(ingress: u64) -> Input {
    Input {
        actor: OWNER,
        ingress,
        now_ms: 100,
        plan_hash: executable_hash(&plan()).unwrap().0,
    }
}

fn event(ingress: u64) -> QueuedEvent {
    QueuedEvent {
        ingress,
        principal: WRITER.0,
        target: b"edit".to_vec(),
        retry_key: None,
        plan_hash: input(ingress).plan_hash,
        arguments: vec![LoggedArgument {
            value: vec![ingress as u8],
            label: 0,
        }],
        evidence: None,
        admitted_at_ms: 10,
        random_seed: [0; 32],
        provenance: None,
    }
}

fn writes(rows: Vec<Row>, deletes: &[u8]) -> EventOverlay {
    let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
    overlay.upserts = rows.into_iter().map(|row| (R, row)).collect();
    overlay.deletes = deletes.iter().map(|&id| (R, [id; 32])).collect();
    overlay
}

fn submit(s: &mut Store, ingress: u64, overlay: EventOverlay) -> EventOutcome {
    submit_input(s, event(ingress), overlay)
}

fn submit_input(s: &mut Store, input: QueuedEvent, overlay: EventOverlay) -> EventOutcome {
    let mut overlay = Some(overlay);
    Sequencer::open(s, BatchLimits::default())
        .unwrap()
        .submit(
            vec![input],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(overlay.take().unwrap()),
            BatchOptions::default(),
        )
        .unwrap()
        .outcomes
        .remove(0)
        .1
}

fn location(id: u8, field: Option<u32>) -> Location {
    Location {
        relation: R,
        id: [id; 32],
        field,
    }
}

/// LIFE-98. The rows are those of a pattern that is not installed on its own, so
/// it has no running plan. Another version of it can declare them differently.
#[test]
fn an_undo_needs_only_the_plans_of_the_lineage_that_it_writes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space");
    let mut store = setup(&path);
    submit(&mut store, 1, writes(vec![row(1, 1)], &[]));
    submit(&mut store, 2, writes(vec![row(2, 2)], &[]));
    drop(store);
    let database = || rusqlite::Connection::open(&path).unwrap();
    let running = "DELETE FROM meta WHERE k GLOB 'active/*'";
    assert_eq!(database().execute(running, []).unwrap(), 1);
    let undecodable = |lineage| {
        let mut other = plan();
        other.header.lineage = lineage;
        let mut bytes = plan::encode_executable(&other).unwrap();
        bytes.push(0);
        let hash = commonfabric_core_ir::bundle::content_hash(&bytes);
        let insert = "INSERT INTO plans (hash, executable) VALUES (?, ?)";
        database().execute(insert, (hash, bytes)).unwrap();
        Store::open(&path).unwrap()
    };

    let mut store = undecodable(LineageId([9; 32]));
    undo(&mut store, 2, input(3)).unwrap();
    assert_eq!(get(&store, 2), None);
    drop(store);

    let mut store = undecodable(R.lineage);
    let refused = undo(&mut store, 1, input(4));
    assert!(
        matches!(refused, Err(Error::Undecoded(lineage)) if lineage == R.lineage),
        "{refused:?}"
    );
    assert!(get(&store, 1).is_some());
}

/// Two versions of a pattern without an installation of its own. The second
/// one lets only the owner write the fields.
fn versions() -> [ExecutablePlan; 2] {
    let mut later = plan();
    let relation = later.relations.get_mut(&R.relation).unwrap();
    relation.fields.get_mut(&FieldId(2)).unwrap().floor = Some(P.1);
    later.policies.insert(P.1, declaration(&[], Some("owner")));
    [plan(), later]
}

const PERSON: [u8; 32] = [6; 32];

/// Creates an instance of each version. Its ID is its place in the list.
fn created(path: &Path, versions: &[ExecutablePlan]) -> Store {
    let mut store = Store::open(path).unwrap();
    store.prepare_instances().unwrap();
    store
        .set_member(Subject::Principal(OWNER), Some(Role::Owner))
        .unwrap();
    store
        .write(|writer| {
            writer.install_child(&versions[0])?;
            for (id, version) in versions.iter().enumerate() {
                let instance = Instance {
                    id: Id::from_bytes([id as u8; 32]),
                    plan: writer.retain_executable(version)?,
                    owner: Some(Id::from_bytes([90; 32])),
                    lineage: version.header.lineage,
                };
                writer.create_linked(instance, &BTreeMap::new())?;
            }
            Ok(())
        })
        .unwrap();
    store
}

/// A shared row, a row of one person and a private request of that person, all
/// of the instance with this ID.
fn owned(instance: u8) -> [Row; 3] {
    let mut shared = row(instance + 10, 1);
    shared.owner = [instance; 32];
    let mut personal = row(instance + 20, 1);
    personal.owner = commonfabric_core_ir::bundle::content_hash(&[[instance; 32], PERSON].concat());
    personal.partition = 7;
    let mut request = row(instance + 30, 1);
    request.owner = [instance; 32];
    request.partition = 7;
    [shared, personal, request]
}

fn submit_owned(store: &mut Store, ingress: u64, rows: Vec<Row>) {
    let mut overlay = Some(writes(rows, &[]));
    Sequencer::open(store, BatchLimits::default())
        .unwrap()
        .submit(
            vec![event(ingress)],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(overlay.take().unwrap()),
            BatchOptions {
                partition_principals: BTreeMap::from([(7, PERSON)]),
                ..Default::default()
            },
        )
        .unwrap()
        .require_accepted()
        .unwrap();
}

/// LIFE-100. The versions declare the relation differently, and neither of
/// them is installed.
#[test]
fn an_undo_uses_the_version_that_owns_each_row() {
    for place in 0..3 {
        let dir = tempfile::tempdir().unwrap();
        let mut store = created(&dir.path().join("space"), &versions());
        let edit = |mut row: Row| {
            row.fields.insert(1, Value::Int(2));
            row
        };
        submit_owned(&mut store, 1, [owned(0), owned(1)].concat());
        for (ingress, version) in [(2, 0), (4, 1)] {
            let row = owned(version)[place].clone();
            submit_owned(&mut store, ingress, vec![edit(row.clone())]);
            let report = undo(&mut store, ingress, input(ingress + 1)).unwrap();
            if version == 0 {
                assert_eq!(get(&store, row.id[0]).unwrap().fields, row.fields);
            } else {
                assert_eq!(
                    report.skipped,
                    [(location(row.id[0], Some(1)), SkipReason::Policy)]
                );
            }
        }
        // Both versions in one batch. Only the earlier one admits an unsigned value.
        let both = [owned(0), owned(1)].map(|rows| {
            let mut row = rows[place].clone();
            row.fields.insert(1, Value::Int(3));
            row
        });
        submit_owned(&mut store, 6, both.to_vec());
        let report = undo(&mut store, 6, input(7)).unwrap();
        assert_eq!(report.restored, [location(both[0].id[0], Some(1))]);
        assert_eq!(
            report.skipped,
            [(location(both[1].id[0], Some(1)), SkipReason::Policy)]
        );
    }
}

/// A version that this build cannot decode counts only for its own rows. A
/// removed instance keeps the version that it ran.
#[test]
fn an_undo_needs_the_version_of_its_row_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space");
    let [first, later] = versions();
    let mut store = created(&path, &[first.clone(), later, first]);
    for version in 0..3 {
        submit_owned(&mut store, u64::from(version) + 1, owned(version).to_vec());
    }
    store
        .write(|writer| writer.remove_owned(Id::from_bytes([90; 32])))
        .unwrap();
    drop(store);
    let mut bytes = plan::encode_executable(&plan()).unwrap();
    bytes.push(0);
    let hash = commonfabric_core_ir::bundle::content_hash(&bytes);
    let database = rusqlite::Connection::open(&path).unwrap();
    database
        .execute(
            "INSERT INTO plans (hash, executable) VALUES (?, ?)",
            (hash, bytes),
        )
        .unwrap();
    let moved = "UPDATE retired_instances SET plan=? WHERE id=?";
    assert_eq!(database.execute(moved, (hash, [2_u8; 32])).unwrap(), 1);
    drop(database);

    let mut store = Store::open(&path).unwrap();
    undo(&mut store, 1, input(4)).unwrap();
    assert_eq!(get(&store, 10), None);
    let refused = undo(&mut store, 3, input(5));
    assert!(
        matches!(refused, Err(Error::Undecoded(lineage)) if lineage == R.lineage),
        "{refused:?}"
    );
    assert!(get(&store, 12).is_some());
}

/// The installed version has a column and an index that the version of a created
/// instance lacks. A row of that instance has both.
#[test]
fn an_undo_accepts_the_column_of_another_version() {
    let dir = tempfile::tempdir().unwrap();
    let mut later = plan();
    let relation = later.relations.get_mut(&R.relation).unwrap();
    let column = relation.fields[&FieldId(2)].clone();
    relation.fields.insert(FieldId(4), column.clone());
    let keys = vec![plan::OrderKey {
        column: plan::OrderColumn::Field { field: FieldId(4) },
        direction: plan::Direction::Ascending,
    }];
    let index = plan::IndexDef::Ordered { keys };
    relation.indexes.insert(plan::SearchIndexId(1), index);
    let TypeDef::Row { fields } = &mut later.types[2] else {
        panic!()
    };
    fields.insert(FieldId(4), column.ty);
    let mut store = created(&dir.path().join("space"), &[later.clone(), plan()]);
    store.install_plan(&later).unwrap();
    for (ingress, version) in [(1, 0), (4, 1)] {
        let mut row = owned(version)[0].clone();
        row.fields.insert(4, Value::Int(5));
        row.visibility.insert(Index::Declared(1), 0);
        submit_owned(&mut store, ingress, vec![row.clone()]);
        let mut edited = row.clone();
        edited.fields.insert(1, Value::Int(2));
        submit_owned(&mut store, ingress + 1, vec![edited]);
        undo(&mut store, ingress + 1, input(ingress + 2)).unwrap();
        assert_eq!(get(&store, row.id[0]).unwrap().fields, row.fields);
    }
    recover(&mut store, 1, input(7)).unwrap();
}

/// The plan with an ordered index over one of its fields.
fn indexed(field: u32) -> ExecutablePlan {
    let mut plan = plan();
    let relation = plan.relations.get_mut(&R.relation).unwrap();
    let keys = vec![plan::OrderKey {
        column: plan::OrderColumn::Field {
            field: FieldId(field),
        },
        direction: plan::Direction::Ascending,
    }];
    let index = plan::IndexDef::Ordered { keys };
    relation.indexes.insert(plan::SearchIndexId(1), index);
    plan
}

/// Stores a label that only one person may read.
fn private(store: &mut Store) -> u32 {
    let label = Label {
        confidentiality: vec![vec![Atom::User("writer".into())]],
        integrity: vec![],
    };
    LabelStore::open(store)
        .unwrap()
        .write(store, |tx| tx.intern_class(label))
        .unwrap()
}

/// Whether only one person may read the entry of a row in the ordered index.
fn entry_is_private(store: &Store, row: &Row) -> bool {
    let labels = LabelStore::open(store).unwrap();
    let label = labels.class_shape(row.visibility[&Index::Declared(1)]);
    label.unwrap().confidentiality() == [vec![Atom::User("writer".into())]]
}

/// A later version can remove an index or add one. The entry of a restored row
/// for an added index has the label of the column that the index orders by,
/// also if the row has no value there.
#[test]
fn a_restored_row_has_the_indexes_of_the_installed_version() {
    for (added, recovery) in [(true, true), (true, false), (false, true), (false, false)] {
        for field in [1, 2] {
            let dir = tempfile::tempdir().unwrap();
            let mut store = setup(&dir.path().join("space"));
            let class = private(&mut store);
            let mut written = row(1, 1);
            written.field_labels.insert(field, class);
            if !added {
                store.install_plan(&indexed(field)).unwrap();
                written.visibility.insert(Index::Declared(1), class);
            }
            submit(&mut store, 1, writes(vec![written.clone()], &[]));
            submit(&mut store, 2, writes(vec![], &[1]));
            let later = if added { indexed(field) } else { plan() };
            store.install_plan(&later).unwrap();

            if recovery {
                recover(&mut store, 1, input(3)).unwrap();
            } else {
                undo(&mut store, 2, input(3)).unwrap();
            }
            let restored = get(&store, 1).unwrap();
            assert_eq!(restored.fields, written.fields);
            assert_eq!(restored.field_labels, written.field_labels);
            assert_eq!(restored.visibility.len(), if added { 2 } else { 1 });
            assert!(!added || entry_is_private(&store, &restored));
        }
    }
}

/// The version of a created instance orders the index by another column than
/// the installed version, whose layout the table has.
#[test]
fn a_restored_index_entry_has_the_label_of_the_column_that_the_table_orders_by() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = created(&dir.path().join("space"), &[indexed(2)]);
    let class = private(&mut store);
    let mut written = owned(0)[0].clone();
    written.field_labels.insert(1, class);
    written.visibility.insert(Index::Declared(1), 0);
    submit_owned(&mut store, 1, vec![written.clone()]);
    submit(&mut store, 2, writes(vec![], &[written.id[0]]));
    store.install_plan(&indexed(1)).unwrap();
    undo(&mut store, 2, input(3)).unwrap();
    let restored = get(&store, written.id[0]).unwrap();
    assert_eq!(restored.fields, written.fields);
    assert!(entry_is_private(&store, &restored));
}

/// A merge that changes a policy gives each row its labels again. The version of
/// a created instance orders the index by another column than the table does.
#[test]
fn a_merged_policy_keeps_the_label_of_the_column_that_the_table_orders_by() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = created(&dir.path().join("space"), &[indexed(2)]);
    store.install_plan(&indexed(1)).unwrap();
    let class = private(&mut store);
    let mut written = owned(0)[0].clone();
    written.field_labels.insert(1, class);
    written.visibility.insert(Index::Declared(1), class);
    submit_owned(&mut store, 1, vec![written.clone()]);

    let mut branch = Branch::fork(&mut store, OWNER, 9, 0).unwrap();
    let readers = declaration(&["member"], None);
    branch.tighten(&mut store, OWNER, P, readers).unwrap();
    let report = merge_branch(&mut store, &branch, input(2), |_, _| unreachable!()).unwrap();
    assert!(report.policy_batch.is_some());
    let merged = get(&store, written.id[0]).unwrap();
    let labels = LabelStore::open(&store).unwrap();
    let entry = labels.class_shape(merged.visibility[&Index::Declared(1)]);
    let writer = vec![Atom::User("writer".into())];
    assert!(entry.unwrap().confidentiality().contains(&writer));
}

/// The first own row of a person can be on a branch. The main line then has no
/// partition for this person.
#[test]
fn a_branch_takes_the_first_row_of_a_person() {
    use commonfabric_core_kernel::{Clearance, make_principal};
    let dir = tempfile::tempdir().unwrap();
    let mut store = created(&dir.path().join("space"), &versions());
    store
        .set_member(Subject::Principal(WRITER), Some(Role::Writer))
        .unwrap();
    let mut branch = Branch::fork(&mut store, OWNER, 9, 0).unwrap();
    let mut first = row(40, 1);
    first.owner = commonfabric_core_ir::bundle::content_hash(&[[0; 32], WRITER.0].concat());
    first.partition = 8;
    let written = writes(vec![first.clone()], &[]);
    branch.record(&mut store, event(1), written).unwrap();
    assert!(branch.events()[0].outcome.applied());
    let public = Clearance::new(&make_principal(10, &[]), &[], Default::default(), None);
    let read = branch.get(&store, WRITER, &public, R, &first.id).unwrap();
    assert_eq!(read, Some(&first));
}

/// Without the version that a created instance runs, its rows have the
/// declarations of the installed version.
#[test]
fn an_undo_falls_back_to_the_installed_version() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space");
    let mut store = created(&path, &[plan()]);
    store.install_plan(&plan()).unwrap();
    submit_owned(&mut store, 1, owned(0).to_vec());
    drop(store);
    let mut bytes = plan::encode_executable(&plan()).unwrap();
    bytes.push(0);
    let hash = commonfabric_core_ir::bundle::content_hash(&bytes);
    let database = rusqlite::Connection::open(&path).unwrap();
    let insert = "INSERT INTO plans (hash, executable) VALUES (?, ?)";
    database.execute(insert, (hash, bytes)).unwrap();
    let moved = "UPDATE instances SET plan=? WHERE id=?";
    assert_eq!(database.execute(moved, (hash, [0_u8; 32])).unwrap(), 1);
    drop(database);

    let mut store = Store::open(&path).unwrap();
    undo(&mut store, 1, input(2)).unwrap();
    assert_eq!(get(&store, 10), None);
}

/// The stored label names the person who wrote a value that is private to its
/// writer. An undo and a branch keep it.
#[test]
fn a_value_for_the_current_person_keeps_the_label_that_it_has() {
    use commonfabric_core_kernel::{Clearance, make_principal};
    let mut version = plan();
    let mut private = declaration(&[], None);
    let writer = PolicyAtom {
        kind: atom_kind::USER,
        parameters: vec![AtomParameter::Context {
            value: plan::ContextValue::Principal,
        }],
        guards: Default::default(),
        evidence: Default::default(),
    };
    private.confidentiality.clauses.insert(plan::PolicyClause {
        alternatives: [writer].into(),
    });
    version.policies.insert(P.1, private);
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space")).unwrap();
    store.install_plan(&version).unwrap();
    for actor in [OWNER, WRITER] {
        store
            .set_member(Subject::Principal(actor), Some(Role::Owner))
            .unwrap();
    }
    let class = LabelStore::open(&store)
        .unwrap()
        .write(&mut store, |tx| {
            tx.intern_class(Label {
                confidentiality: vec![vec![Atom::User("writer".into())]],
                integrity: vec![],
            })
        })
        .unwrap();
    let mut written = row(1, 1);
    written.field_labels.insert(1, class);
    submit(&mut store, 1, writes(vec![written.clone()], &[]));
    written.fields.insert(1, Value::Int(2));
    submit(&mut store, 2, writes(vec![written], &[]));

    undo(&mut store, 2, input(3)).unwrap();
    let restored = get(&store, 1).unwrap();
    assert_eq!(restored.fields[&1], Value::Int(1));
    assert_eq!(restored.field_labels[&1], class);

    submit(&mut store, 4, writes(vec![row(2, 1)], &[]));
    let branch = Branch::fork(&mut store, OWNER, 9, 4).unwrap();
    // The label of the value withholds it from everybody else.
    let read = |person: &str, id: u8| {
        let user = Atom::User(person.into());
        let clearance = Clearance::new(&make_principal(10, &[user]), &[], Default::default(), None);
        branch.get(&store, OWNER, &clearance, R, &[id; 32])
    };
    for person in ["writer", "other"] {
        assert_eq!(read(person, 1).unwrap(), Some(&restored));
    }
    // Nobody is added to a value whose label names no person.
    let public = get(&store, 2).unwrap();
    assert_eq!(read("other", 2).unwrap(), Some(&public));
    submit(&mut store, 5, writes(vec![], &[2]));
    undo(&mut store, 5, input(6)).unwrap();
    assert_eq!(get(&store, 2).unwrap().field_labels, public.field_labels);

    // A proposal cannot be compared with a declaration that names no one yet.
    let open = declaration(&[], None);
    let mut branch = branch;
    assert!(matches!(
        branch.tighten(&mut store, OWNER, P, open),
        Err(Error::PolicyUnavailable(P))
    ));
}

fn for_readers(editor: Option<&str>) -> ExecutablePlan {
    let mut version = plan();
    let input_id = plan::InputId(1);
    version.types.push(TypeDef::Principal);
    version.types.push(TypeDef::Array { element: TypeId(3) });
    let relation = version.relations.get_mut(&R.relation).unwrap();
    relation.fields.get_mut(&FieldId(1)).unwrap().write_ceiling = Some(P.1);
    version.inputs.insert(
        input_id,
        plan::InputDef {
            ty: TypeId(4),
            kind: plan::InputKind::Value,
            default: None,
            requires_integrity: None,
            wish: None,
            scope: None,
        },
    );
    let readers = PolicyAtom {
        kind: atom_kind::USER,
        parameters: vec![AtomParameter::Input { input: input_id }],
        guards: Default::default(),
        evidence: Default::default(),
    };
    let mut private = declaration(editor.as_slice(), None);
    let mut clause = private
        .confidentiality
        .clauses
        .pop_first()
        .unwrap_or_else(|| plan::PolicyClause {
            alternatives: Default::default(),
        });
    clause.alternatives.insert(readers);
    private.confidentiality.clauses.insert(clause);
    version.policies.insert(P.1, private);
    version
}

/// A change can replace both a value and the people of its input.
#[test]
fn an_undo_keeps_the_recorded_people_of_an_input() {
    use commonfabric_core_kernel::{Clearance, make_principal};

    let version = for_readers(Some("editor"));
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space")).unwrap();
    store.install_plan(&version).unwrap();
    store
        .set_member(Subject::Principal(OWNER), Some(Role::Owner))
        .unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    let mut write = |n, people: &[&str]| {
        let class = labels
            .write(&mut store, |tx| {
                tx.intern_class(Label {
                    confidentiality: vec![people.iter().map(|s| Atom::User((*s).into())).collect()],
                    integrity: vec![],
                })
            })
            .unwrap();
        let mut value = row(1, n);
        value.field_labels.insert(1, class);
        submit(&mut store, n as u64, writes(vec![value], &[]));
        class
    };
    let first = write(1, &["editor", "anna", "ben"]);
    write(2, &["editor", "charlie"]);

    let report = undo(&mut store, 2, input(3)).unwrap();
    assert!(report.skipped.is_empty());
    let restored = get(&store, 1).unwrap();
    assert_eq!(restored.fields[&1], Value::Int(1));
    assert_eq!(restored.field_labels[&1], first);
    let labels = LabelStore::open(&store).unwrap();
    let shape = labels.class_shape(first).unwrap();
    for person in ["anna", "ben", "editor", "charlie", "other"] {
        let user = Atom::User(person.into());
        let clearance = Clearance::new(&make_principal(10, &[user]), &[], Default::default(), None);
        assert_eq!(
            clearance.allows(shape),
            matches!(person, "anna" | "ben" | "editor")
        );
    }
    submit(&mut store, 4, writes(vec![], &[1]));
    undo(&mut store, 4, input(5)).unwrap();
    assert_eq!(get(&store, 1).unwrap().field_labels[&1], first);
}

/// A write ceiling alone leaves no record of the input's people. The
/// earlier value can carry a different restriction with the same shape.
#[test]
fn an_undo_cannot_infer_an_input_of_a_ceiling_from_the_value() {
    let mut version = for_readers(Some("editor"));
    let relation = version.relations.get_mut(&R.relation).unwrap();
    relation.fields.get_mut(&FieldId(1)).unwrap().floor = None;
    unavailable_readers(
        version,
        vec![vec![Atom::User("editor".into()), Atom::User("anna".into())]],
    );
}

/// Either clause could have come from the input. Their order is immaterial.
#[test]
fn an_undo_cannot_pick_the_first_of_two_possible_sets_of_readers() {
    unavailable_readers(
        for_readers(None),
        vec![
            vec![Atom::User("anna".into())],
            vec![Atom::User("ben".into()), Atom::User("charlie".into())],
        ],
    );
}

fn unavailable_readers(version: ExecutablePlan, confidentiality: Vec<Vec<Atom>>) {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space")).unwrap();
    store.install_plan(&version).unwrap();
    store
        .set_member(Subject::Principal(OWNER), Some(Role::Owner))
        .unwrap();
    let mut value = row(1, 1);
    let class = LabelStore::open(&store)
        .unwrap()
        .write(&mut store, |tx| {
            tx.intern_class(Label {
                confidentiality,
                integrity: vec![],
            })
        })
        .unwrap();
    value.field_labels.insert(1, class);
    submit(&mut store, 1, writes(vec![value], &[]));
    submit(&mut store, 2, writes(vec![], &[1]));
    assert!(matches!(
        undo(&mut store, 2, input(3)),
        Err(Error::PolicyUnavailable(P))
    ));
    assert!(get(&store, 1).is_none());
}

/// A projection of the branch withholds the value, as one of the main line.
#[test]
fn a_branch_reads_a_row_with_a_value_declared_for_somebody_else() {
    use commonfabric_core_kernel::{Clearance, make_principal};
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space")).unwrap();
    let mut version = plan();
    version.policies.insert(P.1, declaration(&["member"], None));
    store.install_plan(&version).unwrap();
    store
        .set_member(Subject::Principal(OWNER), Some(Role::Owner))
        .unwrap();
    submit(&mut store, 1, writes(vec![row(1, 1)], &[]));
    let mut branch = Branch::fork(&mut store, OWNER, 9, 1).unwrap();
    let clearance = |names: &[&str]| {
        let users = names.iter().map(|&name| Atom::User(name.into()));
        let users = users.collect::<Vec<_>>();
        Clearance::new(&make_principal(10, &users), &[], Default::default(), None)
    };
    let other = clearance(&["other"]);
    let read = branch.get(&store, OWNER, &other, R, &[1; 32]).unwrap();
    assert_eq!(read, get(&store, 1).as_ref());

    // No projection knows a policy that the branch only proposes.
    let proposed = declaration(&["member", "second"], None);
    branch.tighten(&mut store, OWNER, P, proposed).unwrap();
    for (names, refused) in [
        (&["member"][..], true),
        (&["other"], true),
        (&["member", "second"], false),
    ] {
        let read = branch.get(&store, OWNER, &clearance(names), R, &[1; 32]);
        assert_eq!(read.is_err(), refused, "{names:?} {read:?}");
    }
}

#[test]
fn upgrade_preserves_builtin_history_without_a_handler_plan() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space");
    let mut store = setup(&path);
    let builtin = |ingress| Input {
        plan_hash: [0; 32],
        ..input(ingress)
    };
    submit(&mut store, 1, writes(vec![row(1, 1)], &[]));
    undo(&mut store, 1, builtin(2)).unwrap();
    recover(&mut store, 1, builtin(3)).unwrap();
    let mut branch = Branch::fork(&mut store, OWNER, 42, 3).unwrap();
    branch
        .tighten(&mut store, OWNER, P, declaration(&["member"], None))
        .unwrap();
    let report = merge_branch(&mut store, &branch, builtin(4), |_, _| panic!()).unwrap();
    assert_eq!(report.policy_batch, Some(4));
    let history = |s: &Store| (2..=4).map(|i| batch(s, i).unwrap()).collect::<Vec<_>>();
    let before = history(&store);
    assert!(
        before
            .iter()
            .all(|b| b.events[0].outcome.applied() && b.events[0].plan_hash == [0; 32])
    );
    store.park().unwrap();
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute("UPDATE meta SET v=x'35' WHERE k='format'", [])
        .unwrap();
    let store = Store::open(&path).unwrap();
    assert_eq!(history(&store), before);
}

#[test]
fn undo_columns_and_redo() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test");
    let mut s = setup(&path);
    let mut original = row(1, 10);
    original.fields.insert(3, Value::Bytes(vec![7; 2048]));
    submit(&mut s, 1, writes(vec![original.clone()], &[]));
    let mut update = row(1, 20);
    update.fields.insert(2, Value::Int(42));
    let mut original_event = event(2);
    original_event.principal = OWNER.0;
    submit_input(&mut s, original_event, writes(vec![update.clone()], &[]));
    let mut intervening = update.clone();
    intervening.fields.insert(1, Value::Int(30));
    submit(&mut s, 3, writes(vec![intervening], &[]));
    submit(&mut s, 4, writes(vec![update.clone()], &[]));
    drop(s);
    let mut s = Store::open(&path).unwrap();
    let report = undo(&mut s, 2, input(5)).unwrap();
    assert_eq!(
        report.restored,
        [location(1, Some(2)), location(1, Some(3))]
    );
    assert_eq!(
        report.skipped,
        [(
            location(1, Some(1)),
            SkipReason::ModifiedSince { by_batch: 3 }
        )]
    );
    let result = get(&s, 1).unwrap();
    assert_eq!(result.version, 5);
    assert_eq!(result.fields[&1], Value::Int(20));
    assert!(!result.fields.contains_key(&2));
    assert_eq!(result.fields[&3], original.fields[&3]);
    let record = batch(&s, 5).unwrap();
    assert_eq!(record.events[0].principal, OWNER.0);
    let EventOutcome::Accepted(bytes) = &record.events[0].outcome else {
        panic!()
    };
    assert_eq!(rmp_serde::from_slice::<UndoReport>(bytes).unwrap(), report);
    undo(&mut s, 5, input(6)).unwrap();
    assert_eq!(get(&s, 1).unwrap().fields, update.fields);
}

#[test]
fn undo_row_lifetimes() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = setup(&dir.path().join("test"));
    submit(&mut s, 1, writes(vec![row(1, 1), row(2, 2)], &[]));
    submit(&mut s, 2, writes(vec![row(3, 3), row(4, 4)], &[1, 2]));
    submit(&mut s, 3, writes(vec![row(2, 20), row(4, 40)], &[]));
    let report = undo(&mut s, 2, input(4)).unwrap();
    assert_eq!(report.restored, [location(1, None), location(3, None)]);
    assert_eq!(
        report.skipped,
        [2, 4].map(|id| (
            location(id, None),
            SkipReason::ModifiedSince { by_batch: 3 }
        ))
    );
    assert!(get(&s, 3).is_none());
    for (id, n) in [(1, 1), (2, 20), (4, 40)] {
        assert_eq!(get(&s, id).unwrap().fields, row(id, n).fields);
    }
}

/// A table without rows takes another type for a field. The rows that it lost
/// have the old one, so neither an undo nor a recovery brings them back.
#[test]
fn a_deleted_row_does_not_return_to_a_field_with_another_type() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = setup(&dir.path().join("test"));
    let mut written = row(1, 1);
    written.fields.insert(2, Value::Int(2));
    submit(&mut s, 1, writes(vec![written], &[]));
    submit(&mut s, 2, writes(vec![], &[1]));
    let mut p = plan();
    let fields = &mut p.relations.get_mut(&R.relation).unwrap().fields;
    fields.get_mut(&FieldId(2)).unwrap().ty.ty = TypeId(1);
    let mut row_type = BTreeMap::new();
    row_type.extend(fields.iter().map(|(&id, field)| (id, field.ty.clone())));
    p.types[2] = TypeDef::Row { fields: row_type };
    s.install_plan(&p).unwrap();
    for restored in [
        undo(&mut s, 2, input(3)).map(|_| ()),
        recover(&mut s, 1, input(4)).map(|_| ()),
    ] {
        assert!(
            matches!(&restored, Err(Error::LayoutChanged(at)) if *at == location(1, None)),
            "{restored:?}"
        );
    }
    assert!(get(&s, 1).is_none());
}

/// The store keeps the default of an added column for the rows from before. It
/// does not apply to a field that has another type now.
#[test]
fn a_recovery_ignores_the_default_of_a_field_with_another_type() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = setup(&dir.path().join("test"));
    submit(&mut s, 1, writes(vec![row(1, 1)], &[]));
    submit(&mut s, 2, writes(vec![], &[1]));
    let mut p = plan();
    p.constants.push(plan::Constant::Value {
        ty: TypeId(0),
        value: plan::Literal::Int { value: 42 },
    });
    for (ty, default) in [(TypeId(0), Some(plan::ConstantId(0))), (TypeId(1), None)] {
        let fields = &mut p.relations.get_mut(&R.relation).unwrap().fields;
        let mut added = fields[&FieldId(2)].clone();
        added.ty.ty = ty;
        added.ty.optional = false;
        added.default = default;
        fields.insert(FieldId(4), added);
        s.install_plan(&p).unwrap();
    }
    recover(&mut s, 2, input(3)).unwrap();
    let restored = undo(&mut s, 2, input(4));
    assert!(
        matches!(&restored, Err(Error::LayoutChanged(at)) if *at == location(1, None)),
        "{restored:?}"
    );
}

fn sender(mut overlay: EventOverlay, limits: SenderLimits) -> EventOverlay {
    overlay.sender_limits = Some(limits);
    overlay
}

#[test]
fn personal_storage_counts_only_the_final_version_of_a_row() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = setup(&dir.path().join("test"));
    assert!(submit(&mut store, 1, writes(vec![row(1, 1)], &[])).applied());
    let charge = |writes: &[_], deletes: &[_]| {
        store
            .read(|snapshot| {
                snapshot.personal_bytes(
                    [(R, false)].into_iter(),
                    ([0; 32], OWNER, 0),
                    &OWNER.0,
                    writes,
                    deletes,
                )
            })
            .unwrap()
    };
    let mut large = row(1, 2);
    large.fields.insert(2, Value::Int(23));
    let edits = [(R, large), (R, row(1, 3))];
    assert!(charge(&edits[..1], &[]) > charge(&[], &[]));
    assert_eq!(charge(&edits, &[]), charge(&[], &[]));
    assert_eq!(charge(&edits, &[(R, [1; 32])]), 0);
}

#[test]
fn t_share_10_added_columns_charge_the_same_bytes_as_explicit_values() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = setup(&dir.path().join("test"));
    assert!(
        submit(
            &mut s,
            1,
            sender(writes(vec![row(1, 1)], &[]), SenderLimits::default())
        )
        .applied()
    );
    let mut p = plan();
    let fields = &mut p.relations.get_mut(&R.relation).unwrap().fields;
    let mut added = fields[&FieldId(2)].clone();
    added.ty.optional = false;
    added.default = Some(plan::ConstantId(0));
    fields.insert(FieldId(4), added);
    p.constants.push(plan::Constant::Value {
        ty: TypeId(0),
        value: plan::Literal::Int { value: 42 },
    });
    s.install_plan(&p).unwrap();

    // Each row has a 96-byte header, one visibility class, two integer
    // slots with field IDs and one explicit field label.
    let send = |bytes_per_principal| {
        let mut second = row(2, 1);
        second.fields.insert(4, Value::Int(42));
        second.field_labels.insert(4, 0);
        sender(
            writes(vec![second], &[]),
            SenderLimits {
                bytes_per_principal,
                ..Default::default()
            },
        )
    };
    assert_eq!(
        submit(&mut s, 2, send(255)),
        EventOutcome::Refused(RefusalReason::from(ReasonClass::Budget))
    );
    assert!(submit(&mut s, 3, send(256)).applied());
}

#[test]
fn t_share_10_recovery_and_undo_restore_the_original_sender_charge() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test");
    let mut s = setup(&path);
    let limits = SenderLimits {
        rows_per_principal: 1,
        ..Default::default()
    };
    let send = |id| sender(writes(vec![row(id, 1)], &[]), limits);
    let budget = EventOutcome::Refused(RefusalReason::from(ReasonClass::Budget));
    assert!(submit(&mut s, 1, send(1)).applied());
    assert!(submit(&mut s, 2, writes(vec![], &[1])).applied());
    undo(&mut s, 2, input(3)).unwrap();
    assert_eq!(submit(&mut s, 4, send(2)), budget);
    assert!(submit(&mut s, 5, writes(vec![], &[1])).applied());
    assert!(submit(&mut s, 6, send(2)).applied());
    s.park().unwrap();
    let mut s = Store::open(&path).unwrap();
    recover(&mut s, 1, input(7)).unwrap();
    assert!(get(&s, 1).is_some());
    assert!(get(&s, 2).is_none());
    assert_eq!(submit(&mut s, 8, send(3)), budget);
    // Reusing a deleted key for a member row starts a new lifetime.
    assert!(submit(&mut s, 9, writes(vec![], &[1])).applied());
    assert!(submit(&mut s, 10, writes(vec![row(1, 7)], &[])).applied());
    assert!(submit(&mut s, 11, send(3)).applied());
    recover(&mut s, 1, input(12)).unwrap();
    assert_eq!(submit(&mut s, 13, send(4)), budget);
}

#[test]
fn t_share_10_updates_charge_the_live_size_and_refusal_discards_the_entire_overlay() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = setup(&dir.path().join("test"));
    let limits = SenderLimits {
        bytes_per_principal: 1500,
        ..Default::default()
    };
    let sized = |id, len| {
        let mut r = row(id, 1);
        r.fields.insert(3, Value::Bytes(vec![0; len]));
        r
    };
    let send = |rows| sender(writes(rows, &[]), limits);
    let budget = EventOutcome::Refused(RefusalReason::from(ReasonClass::Budget));
    assert!(submit(&mut s, 1, send(vec![sized(1, 600)])).applied());
    assert!(submit(&mut s, 2, send(vec![sized(1, 1200)])).applied());
    assert_eq!(submit(&mut s, 3, send(vec![sized(1, 1500)])), budget);
    assert_eq!(
        submit(&mut s, 4, send(vec![sized(1, 800), sized(2, 800)])),
        budget
    );
    assert_eq!(get(&s, 1).unwrap().fields, sized(1, 1200).fields);
    assert!(get(&s, 2).is_none());
    assert!(submit(&mut s, 5, writes(vec![sized(1, 600)], &[])).applied());
    assert!(submit(&mut s, 6, send(vec![sized(2, 600)])).applied());
    assert_eq!(submit(&mut s, 7, send(vec![row(3, 1)])), budget);
    assert!(submit(&mut s, 8, writes(vec![sized(1, 2000)], &[])).applied());
    // Another principal still has its own byte allowance.
    let mut other = event(9);
    other.principal = [9; 32];
    assert!(submit_input(&mut s, other, send(vec![row(3, 1)])).applied());
    assert!(submit(&mut s, 10, writes(vec![], &[1, 2, 3])).applied());
    let zero = SenderLimits {
        bytes: 0,
        ..Default::default()
    };
    assert_eq!(
        submit(&mut s, 11, sender(writes(vec![row(3, 1)], &[]), zero)),
        budget
    );
    assert!(submit(&mut s, 12, writes(vec![row(3, 1)], &[])).applied());
    // Editing a member-created row leaves it outside the sender budget.
    assert!(submit(&mut s, 13, sender(writes(vec![sized(3, 2000)], &[]), zero)).applied());
}

#[test]
fn t_share_10_accepted_prefix_counts_once_and_replay_keeps_sender_origins() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = setup(&dir.path().join("source"));
    let limits = SenderLimits {
        rows: 1,
        ..Default::default()
    };
    let put = |n| sender(writes(vec![row(n, 1)], &[]), limits);
    let batch = Sequencer::open(&mut store, BatchLimits::default())
        .unwrap()
        .submit(
            (1..=4).map(event).collect(),
            &mut |event: &QueuedEvent, _: &mut OverlayView<'_>| {
                Ok(match event.ingress {
                    3 => writes(vec![], &[1]),
                    n => put(n as u8),
                })
            },
            BatchOptions::default(),
        )
        .unwrap();
    let budget = EventOutcome::Refused(RefusalReason::from(ReasonClass::Budget));
    assert_eq!(batch.outcomes[1].1, budget);
    assert_eq!(batch.accepted, 3);
    assert_eq!(batch.changed, [(R, [4; 32])]);
    assert_eq!(batch.reshaped, [R].into());
    let mut replay = setup(&dir.path().join("replay"));
    store
        .read(|source| {
            Sequencer::open(&mut replay, BatchLimits::default())?.replay_batch(
                source,
                0,
                1,
                &mut |_, event, _| {
                    Ok(match event.ingress {
                        3 => writes(vec![], &[1]),
                        n => sender(
                            writes(vec![row(n as u8, 1)], &[]),
                            SenderLimits { rows: 0, ..limits },
                        ),
                    })
                },
                BatchOptions::default(),
            )
        })
        .unwrap();
    assert_eq!(submit(&mut replay, 5, put(5)), budget);
}

#[test]
fn recovery_validates_the_declaration_even_when_it_keeps_the_original_evidence() {
    for expression in [
        IntegrityExpr::Any {
            terms: vec![IntegrityExpr::None],
        },
        IntegrityExpr::Atom {
            atom: PolicyAtom {
                kind: atom_kind::AUTHORED_BY,
                parameters: vec![],
                guards: Default::default(),
                evidence: Default::default(),
            },
        },
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("history")).unwrap();
        let mut chat = plan();
        chat.policies.get_mut(&P.1).unwrap().integrity = expression;
        store.install_plan(&chat).unwrap();
        store
            .set_member(Subject::Principal(OWNER), Some(Role::Owner))
            .unwrap();
        submit(&mut store, 1, writes(vec![row(1, 1)], &[]));
        submit(&mut store, 2, writes(vec![row(1, 2)], &[]));
        assert!(matches!(
            recover(&mut store, 1, input(3)),
            Err(Error::PolicyUnavailable(P))
        ));
        assert_eq!(get(&store, 1).unwrap().fields, row(1, 2).fields);
    }
}

#[test]
fn an_undo_cannot_make_an_authorship_or_representation_claim_for_a_field() {
    for kind in [atom_kind::AUTHORED_BY, atom_kind::REPRESENTS_PRINCIPAL] {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("history")).unwrap();
        let mut chat = plan();
        let policy = chat.policies.get_mut(&P.1).unwrap();
        let atom = PolicyAtom {
            kind,
            parameters: vec![AtomParameter::Context {
                value: plan::ContextValue::Principal,
            }],
            guards: Default::default(),
            evidence: Default::default(),
        };
        if kind == atom_kind::AUTHORED_BY {
            policy.authorship = Some(atom);
        } else {
            policy.represented_principal = Some(atom);
        }
        store.install_plan(&chat).unwrap();
        store
            .set_member(Subject::Principal(OWNER), Some(Role::Owner))
            .unwrap();
        submit(&mut store, 1, writes(vec![row(1, 1)], &[]));
        submit(&mut store, 2, writes(vec![row(1, 2)], &[]));
        let report = undo(&mut store, 2, input(3)).unwrap();
        assert_eq!(report.skipped, [(location(1, Some(1)), SkipReason::Policy)]);
        assert_eq!(get(&store, 1).unwrap().fields, row(1, 2).fields);
    }
}

#[test]
fn a_caveat_raised_after_a_write_applies_to_branches_and_undo() {
    use commonfabric_core_kernel::{Clearance, PROMPT_RISK, make_principal};

    let dir = tempfile::tempdir().unwrap();
    let mut store = setup(&dir.path().join("history"));
    submit(&mut store, 1, writes(vec![row(1, 1)], &[]));
    submit(&mut store, 2, writes(vec![row(1, 2)], &[]));
    let mut policy = declaration(&["Ada"], None);
    policy.confidentiality.clauses.insert(plan::PolicyClause {
        alternatives: [PolicyAtom {
            kind: atom_kind::CAVEAT,
            parameters: vec![
                AtomParameter::Text {
                    value: PROMPT_RISK.into(),
                },
                AtomParameter::Digest { bytes: [42; 32] },
            ],
            guards: Default::default(),
            evidence: Default::default(),
        }]
        .into(),
    });
    declare(&mut store, policy);
    let mut labels = LabelStore::open(&store).unwrap();
    let weaker = declaration(&["Ada"], None);
    assert!(
        labels
            .write(&mut store, |tx| tx.record_policy(P, weaker))
            .is_err()
    );
    let branch = Branch::fork(&mut store, OWNER, 9, 2).unwrap();
    let read = |person: &str, display: bool| {
        let user = Atom::User(person.into());
        let mut clearance =
            Clearance::new(&make_principal(10, &[user]), &[], Default::default(), None);
        if display {
            clearance = clearance.for_labeled_delivery();
        }
        branch
            .member_source(&store, OWNER, &clearance, R, &[1; 32])
            .unwrap()
            .unwrap()
    };
    for withheld in [read("Ada", false), read("Ben", true)] {
        assert!(!withheld.fields.contains_key(&1));
        assert!(!withheld.field_labels.contains_key(&1));
    }
    assert_eq!(read("Ada", true).fields[&1], Value::Int(2));

    undo(&mut store, 2, input(3)).unwrap();
    let restored = get(&store, 1).unwrap();
    assert_eq!(restored.fields[&1], Value::Int(1));
    let labels = LabelStore::open(&store).unwrap();
    let shape = labels.class_shape(restored.field_labels[&1]).unwrap();
    assert!(
        shape
            .confidentiality()
            .contains(&vec![Atom::caveat(PROMPT_RISK, [42; 32]).unwrap()])
    );
    assert!(
        shape
            .confidentiality()
            .contains(&vec![Atom::User("Ada".into())])
    );
}

#[test]
fn a_skipped_undo_leaves_no_new_label_classes() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = setup(&dir.path().join("history"));
    submit(&mut store, 1, writes(vec![row(1, 1), row(2, 1)], &[]));
    submit(&mut store, 2, writes(vec![row(1, 2), row(2, 2)], &[]));
    // Both unsigned values would need the same new confidentiality class.
    declare(&mut store, declaration(&["Ada"], Some("Ben")));
    let next = |s: &Store| LabelStore::open(s).unwrap().next_class(0).unwrap();
    let first = next(&store);
    let report = undo(&mut store, 2, input(3)).unwrap();
    assert_eq!(report.skipped.len(), 2);
    assert_eq!(next(&store), first);
}

#[test]
fn recovery_preserves_authorship_without_acting_as_the_named_handler() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Store::open(dir.path().join("chat")).unwrap();
    let mut chat = plan();
    let writer = PolicyId(2);
    let mut writers = declaration(&[], None);
    writers.authorized_writers = Some(plan::Confidentiality {
        clauses: [plan::PolicyClause {
            alternatives: [PolicyAtom {
                kind: atom_kind::HANDLER,
                parameters: vec![AtomParameter::Int { value: 1 }],
                guards: Default::default(),
                evidence: Default::default(),
            }]
            .into(),
        }]
        .into(),
    });
    chat.policies.insert(writer, writers);
    let relation = chat.relations.get_mut(&R.relation).unwrap();
    relation.policies.authorized_writers = Some(writer);
    relation.fields.get_mut(&FieldId(1)).unwrap().write_ceiling = Some(writer);
    chat.policies.get_mut(&P.1).unwrap().authorship = Some(PolicyAtom {
        kind: atom_kind::AUTHORED_BY,
        parameters: vec![AtomParameter::Context {
            value: plan::ContextValue::Principal,
        }],
        guards: Default::default(),
        evidence: Default::default(),
    });
    s.install_plan(&chat).unwrap();
    s.set_member(Subject::Principal(OWNER), Some(Role::Owner))
        .unwrap();
    let claim = IntegrityAtom::AuthoredBy {
        sender: "Ben".into(),
        message_id: Some("original".into()),
    };
    let class = LabelStore::open(&s)
        .unwrap()
        .write(&mut s, |tx| {
            tx.intern_class(Label {
                integrity: vec![claim],
                ..Default::default()
            })
        })
        .unwrap();
    let mut message = row(1, 1);
    message.field_labels.insert(1, class);
    message.labels.integrity = class;
    submit(&mut s, 1, writes(vec![message.clone()], &[]));
    submit(&mut s, 2, writes(vec![row(1, 2)], &[]));
    let report = undo(&mut s, 2, input(3)).unwrap();
    assert_eq!(report.skipped, [(location(1, Some(1)), SkipReason::Policy)]);
    assert_eq!(get(&s, 1).unwrap().fields, row(1, 2).fields);
    recover(&mut s, 1, input(4)).unwrap();
    let restored = get(&s, 1).unwrap();
    assert_eq!(restored.fields, message.fields);
    assert_eq!(restored.field_labels, message.field_labels);
    assert_eq!(restored.labels.integrity, class);
}

#[test]
fn partial_undo_does_not_give_an_unsigned_field_the_live_rows_author() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = setup(&dir.path().join("history"));
    let mut current = row(1, 2);
    let class = LabelStore::open(&s)
        .unwrap()
        .write(&mut s, |tx| {
            tx.intern_class(Label {
                integrity: vec![IntegrityAtom::AuthoredBy {
                    sender: "Ben".into(),
                    message_id: None,
                }],
                ..Default::default()
            })
        })
        .unwrap();
    current.labels.derived = class;
    submit(&mut s, 1, writes(vec![row(1, 1)], &[]));
    submit(&mut s, 2, writes(vec![current], &[]));
    let report = undo(&mut s, 2, input(3)).unwrap();
    assert_eq!(report.restored, [location(1, Some(1))]);
    let restored = get(&s, 1).unwrap();
    assert_eq!(restored.labels.derived, class);
    assert_eq!(restored.field_labels.get(&1), Some(&0));
    assert_eq!(restored.fields[&1], Value::Int(1));
}

#[test]
fn partial_undo_keeps_a_references_original_link() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Store::open(dir.path().join("history")).unwrap();
    let mut reference = plan();
    reference.types[1] = TypeDef::Reference {
        kind: plan::RefKind::RowRef {
            row_type: TypeId(2),
        },
    };
    s.install_plan(&reference).unwrap();
    s.set_member(Subject::Principal(OWNER), Some(Role::Owner))
        .unwrap();
    let link = LabelStore::open(&s)
        .unwrap()
        .write(&mut s, |tx| {
            tx.intern_class(Label {
                confidentiality: vec![vec![Atom::User("Ben".into())]],
                ..Default::default()
            })
        })
        .unwrap();
    let mut original = row(1, 1);
    original.fields.insert(3, Value::Ref([2; 32]));
    original.labels.link = link;
    original.visibility.insert(Index::Inverse(3), link);
    let mut live = row(1, 1);
    live.fields.insert(3, Value::Ref([3; 32]));
    live.visibility.insert(Index::Inverse(3), 0);
    submit(&mut s, 1, writes(vec![original], &[]));
    submit(&mut s, 2, writes(vec![live], &[]));
    let report = undo(&mut s, 2, input(3)).unwrap();
    assert_eq!(report.restored, [location(1, Some(3))]);
    let restored = get(&s, 1).unwrap();
    assert_eq!(restored.fields[&3], Value::Ref([2; 32]));
    assert_eq!(restored.labels.link, 0);
    assert_eq!(restored.reference_labels[&3].link, link);
}

#[test]
fn undo_matches_the_current_person_against_the_original_author() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = setup(&dir.path().join("history"));
    let mut policy = declaration(&[], Some("author"));
    let IntegrityExpr::Atom { atom } = &mut policy.integrity else {
        unreachable!()
    };
    atom.parameters = vec![AtomParameter::Context {
        value: plan::ContextValue::Principal,
    }];
    declare(&mut s, policy);
    let mut messages = vec![];
    for (id, person) in [(1, OWNER), (2, WRITER)] {
        let sender = commonfabric_core_identity::MlDsa65Did::from_digest(person.0).to_string();
        let class = LabelStore::open(&s)
            .unwrap()
            .write(&mut s, |tx| {
                tx.intern_class(Label {
                    integrity: vec![IntegrityAtom::AuthoredBy {
                        sender,
                        message_id: None,
                    }],
                    ..Default::default()
                })
            })
            .unwrap();
        let mut message = row(id, 1);
        message.field_labels.insert(1, class);
        messages.push(message);
    }
    submit(&mut s, 1, writes(messages, &[]));
    submit(&mut s, 2, writes(vec![row(1, 2), row(2, 2)], &[]));
    let report = undo(&mut s, 2, input(3)).unwrap();
    assert_eq!(report.restored, [location(1, Some(1))]);
    assert_eq!(report.skipped, [(location(2, Some(1)), SkipReason::Policy)]);
    assert_eq!(get(&s, 1).unwrap().fields[&1], Value::Int(1));
    assert_eq!(get(&s, 2).unwrap().fields[&1], Value::Int(2));
}

#[test]
fn fresh_labels_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test");
    let mut s = setup(&path);
    let mut original = row(1, 1);
    let old = LabelStore::open(&s)
        .unwrap()
        .write(&mut s, |tx| {
            tx.intern_class(Label {
                confidentiality: vec![vec![Atom::User("old".into())]],
                integrity: vec![IntegrityAtom::AuthoredBy {
                    sender: "old".into(),
                    message_id: Some("old-message".into()),
                }],
            })
        })
        .unwrap();
    original.labels.integrity = old;
    original.field_labels.insert(1, old);
    submit(&mut s, 1, writes(vec![original], &[]));
    submit(&mut s, 2, writes(vec![row(1, 2)], &[]));
    declare(&mut s, declaration(&["new"], None));
    undo(&mut s, 2, input(3)).unwrap();
    drop(s);
    let mut s = Store::open(&path).unwrap();
    for ingress in [None, Some(4)] {
        if let Some(id) = ingress {
            recover(&mut s, 1, input(id)).unwrap();
        }
        let row = get(&s, 1).unwrap();
        let labels = LabelStore::open(&s).unwrap();
        let value = labels.class_shape(row.field_labels[&1]).unwrap();
        assert_eq!(
            value.confidentiality(),
            &[
                vec![Atom::User("new".into())],
                vec![Atom::User("old".into())]
            ]
        );
        let recorded = labels.class_shape(old).unwrap().integrity();
        assert_eq!(value.integrity(), recorded);
        if ingress.is_some() {
            assert_eq!(
                labels
                    .class_shape(row.labels.integrity)
                    .unwrap()
                    .integrity(),
                recorded
            );
        } else {
            assert_eq!(row.labels.integrity, 0);
        }
    }
}

fn grant(id: u8) -> Grant {
    Grant {
        id: [id; 32],
        kind: "send".into(),
        resource: [8; 32],
        grantee: Atom::User("member".into()),
        deadline: Some(commonfabric_core_store::TimestampSecs(200)),
    }
}

fn effect() -> OutboxEntry {
    OutboxEntry {
        idempotency_key: [5; 32],
        sink: vec![8; 32],
        payload: vec![1],
        label: 0,
        principal: WRITER.0,
        expires_at_ms: 200,
    }
}

#[test]
fn a_branch_names_a_failed_floor_only_to_a_reader() {
    use commonfabric_core_kernel::{Clearance, make_principal};
    let dir = tempfile::tempdir().unwrap();
    let mut s = setup(&dir.path().join("test"));
    submit(&mut s, 1, writes(vec![row(1, 10)], &[]));
    let mut b = Branch::fork(&mut s, WRITER, 7, 1).unwrap();
    let proposed = declaration(&["member"], Some("author"));
    b.tighten(&mut s, OWNER, P, proposed).unwrap();
    let read = |people: &[Atom]| {
        let clearance = Clearance::new(&make_principal(10, people), &[], Default::default(), None);
        b.get(&s, WRITER, &clearance, R, &[1; 32]).map(|_| ())
    };
    assert!(matches!(read(&[]), Err(Error::Unauthorized(WRITER))));
    let member = [Atom::User("member".into())];
    assert!(matches!(read(&member), Err(Error::Floors(_))));
}

#[test]
fn branch_snapshot_and_live_authority() {
    use commonfabric_core_kernel::{Clearance, make_principal};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test");
    let mut s = setup(&path);
    LabelStore::open(&s)
        .unwrap()
        .write(&mut s, |tx| tx.record_grant(grant(1)))
        .unwrap();
    submit(&mut s, 1, writes(vec![row(1, 10), row(2, 20)], &[]));
    let mut b = Branch::fork(&mut s, WRITER, 7, 1).unwrap();
    let stale = Branch::open(&s, WRITER, 7).unwrap();
    submit(&mut s, 2, writes(vec![row(1, 100)], &[]));
    let public = Clearance::new(&make_principal(10, &[]), &[], Default::default(), None);
    assert_eq!(
        b.get(&s, WRITER, &public, R, &[1; 32])
            .unwrap()
            .unwrap()
            .fields,
        row(1, 10).fields
    );
    let mut local = row(3, 30);
    local.fields.insert(3, Value::Bytes(vec![9; 1024]));
    let mut overlay = writes(vec![local.clone()], &[2]);
    overlay.outbox.push(effect());
    b.record(&mut s, event(3), overlay).unwrap();
    assert!(matches!(
        stale.get(&s, WRITER, &public, R, &[1; 32]),
        Err(Error::StaleBranch)
    ));
    b.tighten(&mut s, OWNER, P, declaration(&["member"], None))
        .unwrap();
    assert!(matches!(
        b.get(&s, WRITER, &public, R, &[1; 32]),
        Err(Error::Unauthorized(_))
    ));
    assert_eq!(
        LabelStore::open(&s).unwrap().policies()[&P],
        declaration(&[], None)
    );
    let grantee = |id| Atom::User(if id == WRITER { "member" } else { "owner" }.into());
    assert!(!b.allows(&s, OWNER, grantee, &grant(1), 10, None).unwrap());
    assert!(
        b.allows(&s, WRITER, grantee, &grant(1), 10, Some(&CLAIM))
            .unwrap()
    );
    assert!(
        b.allows(&s, WRITER, grantee, &grant(1), 199_999, None)
            .unwrap()
    );
    assert!(
        !b.allows(&s, WRITER, grantee, &grant(1), 200_000, None)
            .unwrap()
    );
    LabelStore::open(&s)
        .unwrap()
        .write(&mut s, |tx| tx.record_consumed_claim(CLAIM))
        .unwrap();
    assert!(
        !b.allows(&s, WRITER, grantee, &grant(1), 10, Some(&CLAIM))
            .unwrap()
    );
    assert!(b.allows(&s, WRITER, grantee, &grant(1), 10, None).unwrap());
    LabelStore::open(&s)
        .unwrap()
        .write(&mut s, |tx| tx.record_revocation(grant(1).id))
        .unwrap();
    assert!(!b.allows(&s, WRITER, grantee, &grant(1), 10, None).unwrap());
    drop(s);
    let mut s = Store::open(&path).unwrap();
    let b = Branch::open(&s, WRITER, 7).unwrap();
    let private = Clearance::new(
        &make_principal(10, &[Atom::User("member".into())]),
        &[],
        Default::default(),
        None,
    );
    assert_eq!(b.base_batch(), 1);
    assert_eq!(
        b.get(&s, WRITER, &private, R, &[3; 32]).unwrap().unwrap(),
        &local
    );
    assert!(b.get(&s, WRITER, &private, R, &[2; 32]).unwrap().is_none());
    assert_eq!(b.events()[0].arguments, event(3).arguments);
    assert_eq!(b.events()[0].written, [(R, [2; 32]), (R, [3; 32])]);
    let receipts = s
        .read(|snapshot| Branch::receipt_events(snapshot, OWNER, 7))
        .unwrap()
        .unwrap();
    assert_eq!(receipts[0].written, b.events()[0].written);
    assert_eq!(b.effects()[0].payload, effect().payload);
    assert!(get(&s, 3).is_none());
    assert!(get(&s, 2).is_some());
    assert_eq!(get(&s, 1).unwrap().fields, row(1, 100).fields);
    s.set_member(Subject::Principal(WRITER), None).unwrap();
    assert!(matches!(
        b.get(&s, WRITER, &private, R, &[1; 32]),
        Err(Error::Unauthorized(_))
    ));
    let db = rusqlite::Connection::open(&path).unwrap();
    assert_eq!(
        db.query_row("SELECT count(*) FROM outbox", [], |r| r.get::<_, usize>(0))
            .unwrap(),
        0
    );
}

#[test]
fn merge_replays_past_refusal() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test");
    let mut s = setup(&path);
    submit(&mut s, 1, writes(vec![row(1, 1)], &[]));
    let mut b = Branch::fork(&mut s, OWNER, 3, 1).unwrap();
    LabelStore::open(&s)
        .unwrap()
        .write(&mut s, |tx| {
            for i in 2..=4 {
                tx.record_grant(grant(i))?;
            }
            Ok(())
        })
        .unwrap();
    for i in 2..=4 {
        b.record(&mut s, event(i), writes(vec![row(1, 999)], &[]))
            .unwrap();
    }
    b.tighten(&mut s, OWNER, P, declaration(&["member"], None))
        .unwrap();
    LabelStore::open(&s)
        .unwrap()
        .write(&mut s, |tx| tx.record_revocation(grant(3).id))
        .unwrap();
    let denial = EventOutcome::Refused(private_write());
    let result = merge_branch(&mut s, &b, input(5), |store, e| {
        assert_eq!(
            LabelStore::open(store).unwrap().policies()[&P],
            declaration(&["member"], None)
        );
        let mut current = get(store, 1).unwrap();
        let Value::Int(n) = current.fields[&1] else {
            panic!()
        };
        current
            .fields
            .insert(1, Value::Int(n + i64::from(e.arguments[0].value[0])));
        let mut overlay = writes(vec![current], &[]);
        if LabelStore::open(store)
            .unwrap()
            .grant(&grant(e.arguments[0].value[0]).id)
            .is_none()
        {
            overlay.commit_decision = denial.clone();
        }
        let mut replay = event(e.ingress + 4);
        replay.arguments.clone_from(&e.arguments);
        replay.principal = e.principal;
        replay.target.clone_from(&e.target);
        Ok(submit_input(store, replay, overlay))
    })
    .unwrap();
    assert_eq!(result.policy_batch, Some(2));
    assert_eq!(
        result
            .outcomes
            .iter()
            .map(|(id, _)| *id)
            .collect::<Vec<_>>(),
        [2, 3, 4]
    );
    assert_eq!(result.outcomes[1].1, denial);
    drop(s);
    let s = Store::open(&path).unwrap();
    assert_eq!(batch(&s, 4).unwrap().events[0].outcome, denial);
    assert_eq!(batch(&s, 5).unwrap().events[0].ingress, 8);
    assert_eq!(
        batch(&s, 5).unwrap().events[0].arguments,
        b.events()[2].arguments
    );
    assert_eq!(get(&s, 1).unwrap().fields, row(1, 7).fields);
}

/// Makes a changed row write more than a commit may (STORE-83).
fn limit_commits(path: &Path) {
    let size = i64::from(binding::COMMIT_PAGES) * 4096;
    rusqlite::Connection::open(path)
        .unwrap()
        .execute_batch(&format!(
            "CREATE TABLE padding(data BLOB);
             CREATE TRIGGER large AFTER INSERT ON change_index BEGIN
                 INSERT INTO padding VALUES(zeroblob({size}));
             END;"
        ))
        .unwrap();
}

#[test]
fn a_merge_whose_policy_changes_too_many_rows_replays_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test");
    let mut s = setup(&path);
    submit(&mut s, 1, writes(vec![row(1, 1)], &[]));
    let before = LabelStore::open(&s).unwrap().policies()[&P].clone();
    let mut b = Branch::fork(&mut s, OWNER, 3, 1).unwrap();
    b.record(&mut s, event(2), writes(vec![row(1, 999)], &[]))
        .unwrap();
    b.tighten(&mut s, OWNER, P, declaration(&["member"], None))
        .unwrap();
    limit_commits(&path);
    assert!(matches!(
        merge_branch(&mut s, &b, input(3), |_, _| panic!()),
        Err(Error::Store(binding::Error::WalBudgetExceeded))
    ));
    assert_eq!(LabelStore::open(&s).unwrap().policies()[&P], before);
    assert_eq!(get(&s, 1).unwrap().fields, row(1, 1).fields);
}

#[test]
fn merge_rechecks_both_floors() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = setup(&dir.path().join("test"));
    submit(&mut s, 1, writes(vec![row(1, 1)], &[]));
    let mut b = Branch::fork(&mut s, OWNER, 3, 1).unwrap();
    b.tighten(&mut s, OWNER, P, declaration(&["a"], Some("owner")))
        .unwrap();
    for weaker in [declaration(&[], Some("owner")), declaration(&["a"], None)] {
        assert!(matches!(
            b.tighten(&mut s, OWNER, P, weaker),
            Err(Error::PolicyLoosening(P))
        ));
    }
    assert!(matches!(
        merge_branch(&mut s, &b, input(2), |_, _| panic!()),
        Err(Error::Floors(_))
    ));
    let stronger = declaration(&["a", "b"], Some("owner"));
    declare(&mut s, stronger.clone());
    assert!(matches!(
        merge_branch(&mut s, &b, input(2), |_, _| panic!()),
        Err(Error::PolicyLoosening(P))
    ));
    assert_eq!(LabelStore::open(&s).unwrap().policies()[&P], stronger);
    assert!(batch(&s, 2).is_none());
}

#[test]
fn a_branch_can_raise_writing_for_a_principal_to_direct_authorship() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = setup(&dir.path().join("test"));
    submit(&mut s, 1, writes(vec![row(1, 1)], &[]));
    let mut b = Branch::fork(&mut s, OWNER, 3, 1).unwrap();
    let written_for = |name| claim(&["a"], atom_kind::AUTHORED_FOR, Some(name));
    b.tighten(&mut s, OWNER, P, written_for("owner")).unwrap();
    assert!(matches!(
        b.tighten(&mut s, OWNER, P, declaration(&["a"], Some("member"))),
        Err(Error::PolicyLoosening(P))
    ));
    b.tighten(&mut s, OWNER, P, declaration(&["a"], Some("owner")))
        .unwrap();
    assert!(matches!(
        b.tighten(&mut s, OWNER, P, written_for("owner")),
        Err(Error::PolicyLoosening(P))
    ));
}

#[test]
fn undo_checks_the_live_floor_and_recovery_keeps_the_recorded_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = setup(&dir.path().join("test"));
    let mut expired = row(3, 3);
    expired.expiry = Some(commonfabric_core_store::TimestampSecs(0));
    let mut passing = row(4, 4);
    passing.fields.clear();
    let old = LabelStore::open(&s)
        .unwrap()
        .write(&mut s, |tx| {
            tx.intern_class(Label {
                confidentiality: vec![],
                integrity: vec![IntegrityAtom::AuthoredBy {
                    sender: "owner".into(),
                    message_id: None,
                }],
            })
        })
        .unwrap();
    let mut trusted = row(1, 1);
    trusted.field_labels.insert(1, old);
    submit(
        &mut s,
        1,
        writes(vec![trusted, row(2, 2), expired, passing], &[]),
    );
    submit(&mut s, 2, writes(vec![row(1, 99), row(5, 5)], &[2, 3, 4]));
    declare(&mut s, declaration(&[], Some("owner")));
    let report = undo(&mut s, 2, input(3)).unwrap();
    assert!(
        report
            .skipped
            .contains(&(location(2, None), SkipReason::Policy))
    );
    assert_eq!(get(&s, 1).unwrap().fields[&1], Value::Int(1));
    assert!(get(&s, 2).is_none());
    submit(&mut s, 4, writes(vec![row(5, 5)], &[]));
    let report = recover(&mut s, 1, input(5)).unwrap();
    assert_eq!(get(&s, 1).unwrap().field_labels[&1], old);
    assert!(get(&s, 2).unwrap().field_labels.is_empty());
    assert_eq!(report.restored, 3);
    assert_eq!(report.expired, [location(3, None)]);
    assert_eq!(report.removed, 1);
    assert!(get(&s, 5).is_none());
}

#[test]
fn owner_and_retention_bounds() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = setup(&dir.path().join("test"));
    for i in 1..=3 {
        submit(&mut s, i, writes(vec![row(1, i as i64)], &[]));
    }
    let mut nonowner = input(4);
    nonowner.actor = WRITER;
    for role in [
        Some(Role::Writer),
        Some(Role::Reader),
        Some(Role::Sender),
        None,
    ] {
        s.set_member(Subject::Principal(WRITER), role).unwrap();
        assert!(matches!(
            recover(&mut s, 1, nonowner),
            Err(Error::Unauthorized(WRITER))
        ));
        if role != Some(Role::Writer) {
            assert!(matches!(
                undo(&mut s, 1, nonowner),
                Err(Error::Unauthorized(WRITER))
            ));
        }
    }
    for floor in 1..=2 {
        assert_eq!(log::trim_batch_log(&mut s, 2).unwrap(), floor);
    }
    for target in [0, 1, 4, u64::MAX] {
        assert!(matches!(
            recover(&mut s, target, input(4)),
            Err(Error::OutsideHistory {
                floor: 2,
                head: 3,
                ..
            })
        ));
        assert!(matches!(
            undo(&mut s, target, input(4)),
            Err(Error::OutsideHistory {
                floor: 2,
                head: 3,
                ..
            })
        ));
    }
    assert!(batch(&s, 4).is_none());
    assert_eq!(get(&s, 1).unwrap().fields, row(1, 3).fields);
    recover(&mut s, 2, input(4)).unwrap();
    assert_eq!(get(&s, 1).unwrap().fields, row(1, 2).fields);
    assert_eq!(undo(&mut s, 2, input(5)).unwrap().skipped.len(), 1);
}

/// Numbers new events after those that a test numbers by hand.
fn outbox(s: Store) -> Outbox {
    Outbox::open(EventAdmission::open(s, AdmissionConfig::default(), 100, |_| Ok(())).unwrap())
        .unwrap()
}

/// Lets a dispatcher send the effect that the second batch enqueued.
fn bind_effect(s: &mut Store) {
    let key = effect().idempotency_key;
    s.write(|writer| {
        outbox::bind(
            writer,
            2,
            key,
            10,
            false,
            &outbox::Binding {
                idempotent: true,
                response_role: None,
                plan: None,
                response_label: Default::default(),
                instance: [1; 32],
                handler: 1,
                owning_row: None,
            },
        )
    })
    .unwrap();
}

/// The restore journal copies each attempt and compares how many there are. It
/// leaves out a request that has ended and whose time is over.
#[test]
fn a_space_names_and_counts_its_attempts_and_those_with_an_end() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = setup(&dir.path().join("test"));
    submit(&mut s, 1, writes(vec![row(1, 1)], &[]));
    let mut effects = writes(vec![row(1, 10)], &[]);
    effects.outbox.push(effect());
    submit(&mut s, 2, effects);
    // No dispatcher has installed its tables yet.
    assert!(outbox::attempts(&s, 0).unwrap().is_empty());
    assert_eq!(outbox::count_attempts(&s, 0).unwrap(), [0, 0]);

    let key = effect().idempotency_key;
    bind_effect(&mut s);
    let mut queue = outbox(s);
    let count = |queue: &Outbox, over| outbox::count_attempts(queue.store(), over).unwrap();
    assert_eq!(count(&queue, 0), [0, 0]);
    let sent = |response, retry| Egress {
        response,
        recorded_at_ms: 12,
        retry,
    };
    let unknown = sent(OutboxResponse::Unknown, true);
    let answered = sent(OutboxResponse::Ok(vec![22]), false);
    for (number, end) in [(1, unknown), (2, answered)] {
        let ended = u64::from(number - 1);
        queue
            .reserve(&queue.request(key).unwrap().unwrap(), 11)
            .unwrap();
        let started = queue.attempt(key, number).unwrap().unwrap();
        assert_eq!((started.number, started.egress), (number, None));
        let counts = count(&queue, 0);
        assert_eq!(counts, [u64::from(number), ended]);

        queue
            .record(&queue.request(key).unwrap().unwrap(), end.clone())
            .unwrap();
        let attempt = queue.attempt(key, number).unwrap().unwrap();
        assert_eq!(attempt.egress, Some(end));
        let counts = count(&queue, 0);
        assert_eq!(counts, [u64::from(number), ended + 1]);
    }
    let named = |queue: &Outbox, over| outbox::attempts(queue.store(), over).unwrap();
    assert_eq!(named(&queue, 0), [(key, 1), (key, 2)]);
    assert_eq!(queue.attempt(key, 3).unwrap(), None);

    // The space has not yet passed the answer on, so the request goes on.
    let expires = effect().expires_at_ms;
    assert_eq!(outbox::ended(queue.store(), key).unwrap(), None);
    assert_eq!(count(&queue, expires), [2, 2]);
    let request = queue.request(key).unwrap().unwrap();
    queue
        .settle(&request, OutboxResponse::Ok(vec![22]))
        .unwrap();
    let ended = outbox::ended(queue.store(), key).unwrap();
    assert_eq!(ended, Some([10, expires]));
    assert_eq!(count(&queue, expires - 1), [2, 2]);
    assert_eq!(count(&queue, expires), [0, 0]);
    assert!(named(&queue, expires).is_empty());
}

/// A dispatcher chooses among the ready requests by their sinks.
#[test]
fn a_request_is_ready_from_its_binding_until_its_answer_is_settled() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = setup(&dir.path().join("test"));
    submit(&mut s, 1, writes(vec![row(1, 1)], &[]));
    let mut effects = writes(vec![row(1, 10)], &[]);
    effects.outbox.push(effect());
    submit(&mut s, 2, effects);
    let queue = outbox(s);
    assert!(queue.ready_sinks().unwrap().is_empty());

    let mut s = queue.into_store();
    bind_effect(&mut s);
    let mut queue = outbox(s);
    let OutboxEntry {
        idempotency_key: key,
        sink,
        ..
    } = effect();
    let ready = [(key, sink.try_into().unwrap())];
    let pinned = binding::ParkedRead::open(queue.store().path()).unwrap();
    assert!(queue.fenced().unwrap().is_empty());
    assert_eq!(queue.ready_sinks().unwrap(), ready);
    let answer = Egress {
        response: OutboxResponse::Ok(vec![22]),
        recorded_at_ms: 12,
        retry: false,
    };
    queue
        .reserve(&queue.request(key).unwrap().unwrap(), 11)
        .unwrap();
    queue
        .record(&queue.request(key).unwrap().unwrap(), answer.clone())
        .unwrap();
    // The answer waits until the space stores it.
    assert_eq!(queue.ready_sinks().unwrap(), ready);
    assert_eq!(queue.ready().unwrap(), [key]);
    let request = queue.request(key).unwrap().unwrap();
    queue.settle(&request, answer.response).unwrap();
    assert!(queue.ready().unwrap().is_empty());

    let original = Outbox::at(&pinned.snapshot(), key).unwrap().unwrap();
    assert_eq!((original.request_id, original.sink_id), ready[0]);
    assert_eq!(original.attempt, 0);
    assert_eq!(request.attempt, 1);
    let ingress = queue.response(key).unwrap().unwrap().ingress;
    let stored = queue.response_for_ingress(ingress).unwrap().unwrap();
    assert_eq!(stored.request_id, key);
    assert_eq!(stored.response, OutboxResponse::Ok(vec![22]));
    assert!(queue.response_for_ingress(ingress + 1).unwrap().is_none());
}

#[test]
fn authority_and_egress_survive_both_restores() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test");
    let mut s = setup(&path);
    let mut expired = row(2, 2);
    expired.expiry = Some(commonfabric_core_store::TimestampSecs(0));
    submit(&mut s, 1, writes(vec![row(1, 1), expired], &[]));
    let mut overlay = writes(vec![row(1, 10), row(3, 3)], &[]);
    overlay.outbox.push(effect());
    submit(&mut s, 2, overlay);
    LabelStore::open(&s)
        .unwrap()
        .write(&mut s, |tx| {
            tx.record_grant(grant(1))?;
            tx.record_revocation(grant(1).id)?;
            tx.record_grant(grant(2))?;
            tx.record_consumed_claim(CLAIM)
        })
        .unwrap();
    s.set_member(Subject::Principal(WRITER), Some(Role::Reader))
        .unwrap();
    let key = effect().idempotency_key;
    bind_effect(&mut s);
    let mut queue = outbox(s);
    let pending = queue.request(key).unwrap().unwrap();
    queue.reserve(&pending, 11).unwrap();
    assert!(matches!(
        queue.reserve(&pending, 11),
        Err(commonfabric_core_store::binding::Error::Format(_))
    ));
    let sent = Egress {
        response: OutboxResponse::Ok(vec![22]),
        recorded_at_ms: 12,
        retry: false,
    };
    queue
        .record(&queue.request(key).unwrap().unwrap(), sent.clone())
        .unwrap();
    undo(queue.store_mut(), 2, input(3)).unwrap();
    for pass in 0..2 {
        drop(queue);
        queue = outbox(Store::open(&path).unwrap());
        let labels = LabelStore::open(queue.store()).unwrap();
        assert_eq!(labels.grant(&grant(1).id), None);
        assert_eq!(labels.grant(&grant(2).id), Some(&grant(2)));
        assert!(labels.is_consumed(&CLAIM));
        assert_eq!(
            queue
                .store()
                .members()
                .get(Subject::Principal(WRITER))
                .unwrap()
                .role,
            Role::Reader
        );
        assert_eq!(queue.request(key).unwrap().unwrap().attempt, 1);
        assert_eq!(queue.egress(key, 1).unwrap(), Some(sent.clone()));
        assert_eq!(get(queue.store(), 1).unwrap().fields, row(1, 1).fields);
        assert!(get(queue.store(), 3).is_none());
        if pass == 0 {
            submit(
                queue.store_mut(),
                4,
                writes(vec![row(1, 20), row(3, 30)], &[]),
            );
            let result = recover(queue.store_mut(), 1, input(5)).unwrap();
            assert_eq!((result.batch, result.restored, result.removed), (5, 1, 2));
            assert_eq!(result.expired, [location(2, None)]);
        }
    }
    assert!(get(queue.store(), 2).is_none());
}

#[test]
fn undo_skips_unsequenced_drift() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = setup(&dir.path().join("test"));
    submit(&mut s, 1, writes(vec![row(1, 1), row(2, 2)], &[]));
    submit(&mut s, 2, writes(vec![row(1, 10), row(2, 20)], &[]));
    s.write(|writer| {
        writer.upsert(R, &row(1, 90))?;
        writer.delete(R, &[2; 32])?;
        Ok(())
    })
    .unwrap();
    let report = undo(&mut s, 2, input(3)).unwrap();
    assert!(report.restored.is_empty());
    assert_eq!(
        report.skipped,
        [
            (location(1, Some(1)), SkipReason::LiveMismatch),
            (location(2, None), SkipReason::LiveMismatch)
        ]
    );
    assert_eq!(get(&s, 1).unwrap().fields, row(1, 90).fields);
    assert!(get(&s, 2).is_none());
}

#[test]
fn a_branch_rejects_a_version_guard_without_changing_its_log() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = setup(&dir.path().join("test"));
    let mut branch = Branch::fork(&mut s, OWNER, 9, 0).unwrap();
    let mut overlay = writes(vec![row(1, 9)], &[]);
    overlay.version_guards.push((R, [1; 32], None));
    assert!(matches!(
        branch.record(&mut s, event(1), overlay),
        Err(Error::UnsupportedOverlay)
    ));
    assert!(Branch::open(&s, OWNER, 9).unwrap().events().is_empty());
}

#[test]
fn branch_denial_discards_writes_and_effects() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = setup(&dir.path().join("test"));
    let mut branch = Branch::fork(&mut s, OWNER, 9, 0).unwrap();
    branch
        .tighten(&mut s, OWNER, P, declaration(&[], Some("member")))
        .unwrap();
    let mut overlay = writes(vec![row(1, 9)], &[]);
    overlay.outbox.push(effect());
    branch.record(&mut s, event(1), overlay).unwrap();
    let mut branch = Branch::open(&s, WRITER, 9).unwrap();
    assert!(!branch.events()[0].outcome.applied());
    assert!(branch.effects().is_empty());
    s.set_member(Subject::Principal(WRITER), Some(Role::Reader))
        .unwrap();
    assert!(matches!(
        branch.record(&mut s, event(2), writes(vec![], &[])),
        Err(Error::Unauthorized(WRITER))
    ));
    let result = merge_branch(&mut s, &branch, input(3), |_, _| panic!()).unwrap();
    assert!(!result.outcomes[0].1.applied());
    assert!(get(&s, 1).is_none());
}

#[test]
fn a_branch_refuses_a_file_of_another_space() {
    const SPACE: [u8; 32] = [7; 32];
    let dir = tempfile::tempdir().unwrap();
    let mut s = Store::open(dir.path().join("test")).unwrap();
    s.initialize_space(Genesis {
        space_id: SPACE,
        first_owner: OWNER,
        root_lineage: None,
        created_at_ms: 0,
    })
    .unwrap();
    s.set_member(Subject::Principal(WRITER), Some(Role::Writer))
        .unwrap();
    let mut plan = plan();
    plan.types.push(TypeDef::Blob);
    let ty = TypeId(plan.types.len() as u32 - 1);
    let fields = &mut plan.relations.get_mut(&R.relation).unwrap().fields;
    let mut field = fields[&FieldId(3)].clone();
    field.ty.ty = ty;
    fields.insert(FieldId(4), field.clone());
    let TypeDef::Row { fields } = &mut plan.types[2] else {
        unreachable!()
    };
    fields.insert(FieldId(4), field.ty);
    s.install_plan(&plan).unwrap();
    declare(&mut s, declaration(&[], None));
    let mut branch = Branch::fork(&mut s, OWNER, 9, 0).unwrap();
    for (n, space) in [(1, SPACE), (2, [8; 32])] {
        let mut held = row(n, 9);
        held.fields.insert(
            4,
            Value::Blob(Box::new(BlobRef {
                space,
                hash: [6; 32],
                size: 3,
                media_type: "image/png".into(),
                upload: None,
            })),
        );
        branch
            .record(&mut s, event(n.into()), writes(vec![held], &[]))
            .unwrap();
    }
    let branch = Branch::open(&s, OWNER, 9).unwrap();
    assert!(branch.events()[0].outcome.applied());
    assert_eq!(
        branch.events()[1].outcome,
        EventOutcome::Refused(RefusalReason::from(ReasonClass::Unsupported(
            Unsupported::File
        )))
    );
}

#[test]
fn failed_commit_rolls_back_policy_and_rows() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = setup(&dir.path().join("test"));
    submit(&mut s, 1, writes(vec![row(1, 1)], &[]));
    let before = get(&s, 1);
    let mut branch = Branch::fork(&mut s, OWNER, 42, 1).unwrap();
    branch
        .tighten(&mut s, OWNER, P, declaration(&["secret"], None))
        .unwrap();
    // An occupied ingress fails after the sequencer has staged the rows.
    assert!(matches!(
        merge_branch(&mut s, &branch, input(1), |_, _| panic!()),
        Err(Error::Store(_))
    ));
    assert_eq!(get(&s, 1), before);
    assert!(batch(&s, 2).is_none());
    let labels = LabelStore::open(&s).unwrap();
    assert_eq!(labels.policies()[&P], declaration(&[], None));
    assert!(labels.class_shape(1).is_none());
}

#[test]
fn recovery_observes_the_exact_expiry_millisecond() {
    for (now_ms, expired) in [(199_999, false), (200_000, true)] {
        let dir = tempfile::tempdir().unwrap();
        let mut s = setup(&dir.path().join("history"));
        let mut timed = row(1, 1);
        timed.expiry = Some(commonfabric_core_store::TimestampSecs(200));
        submit(&mut s, 1, writes(vec![timed], &[]));
        submit(&mut s, 2, writes(vec![], &[1]));
        let report = recover(&mut s, 1, Input { now_ms, ..input(3) }).unwrap();
        assert_eq!(report.expired.len(), usize::from(expired));
        assert_eq!(report.restored, if expired { 0 } else { 1 });
    }
}

#[test]
fn branch_step_replay_restores_the_signer_and_shared_argument() {
    use commonfabric_core_store::{
        signers::{self, SignedBy},
        space::Provenance,
    };

    let dir = tempfile::tempdir().unwrap();
    let mut source = setup(&dir.path().join("source"));
    let mut dest = setup(&dir.path().join("dest"));
    submit(&mut source, 1, writes(vec![], &[]));
    let mut branch = Branch::fork(&mut source, WRITER, 7, 1).unwrap();
    let mut input = event(2);
    input.arguments[0].value = vec![9; 8192];
    let mut local = row(3, 30);
    local
        .fields
        .insert(3, Value::Bytes(input.arguments[0].value.clone()));
    let proof = SignedBy {
        key: [5; commonfabric_core_identity::PUBLIC_KEY_LEN],
        signature: commonfabric_core_store::log::LoggedSignature::new(
            &[6; commonfabric_core_identity::SIGNATURE_LEN],
        )
        .unwrap(),
    };
    let provenance = Provenance {
        delegate: PrincipalId([8; 32]),
        delegation_ids: vec![[1; 16], [2; 16]],
    };
    branch
        .record_with_signer(
            &mut source,
            input,
            writes(vec![local], &[]),
            Some(proof.clone()),
            Some(provenance.clone()),
        )
        .unwrap();
    let drain = |store: &mut Store, keep_from| {
        let policy = commonfabric_core_store::binding::Retention {
            keep_from,
            now_ms: 10_000,
            retry_window_ms: 0,
            vacuum_pages: 64,
        };
        while store.retain_and_reclaim(policy).unwrap().cleanup_pending {}
    };
    // The snapshot only has the step left to supply its large value.
    source.write(|w| w.discard_branch(7)).unwrap();
    drain(&mut source, 1);
    for _ in 0..2 {
        source
            .read(|snapshot| {
                Sequencer::open(&mut dest, BatchLimits::default())?.replay_batch(
                    snapshot,
                    0,
                    1,
                    &mut |_, _, _| Ok(writes(vec![], &[])),
                    BatchOptions::default(),
                )
            })
            .unwrap();
    }
    let restored = Branch::open(&dest, WRITER, 7).unwrap();
    assert_eq!(restored.events(), branch.events());
    let event = &restored.events()[0];
    assert_eq!(event.provenance, Some(provenance));
    assert_eq!(event.signature.as_ref(), Some(&proof.signature));
    assert_eq!(
        dest.read(|s| signers::by_id(s, event.signer_id.unwrap()))
            .unwrap(),
        Some(proof.key)
    );

    dest.write(|w| w.discard_branch(7)).unwrap();
    for (store, name) in [(&mut dest, "dest"), (&mut source, "source")] {
        drain(store, 1);
        let db = rusqlite::Connection::open(dir.path().join(name)).unwrap();
        let refs = || {
            db.query_row(
                "SELECT coalesce(sum(refs % (1 << 60)),0) FROM blobs",
                [],
                |r| r.get::<_, u64>(0),
            )
            .unwrap()
        };
        assert_eq!(refs(), 1);
        submit(store, 3, writes(vec![], &[]));
        submit(store, 4, writes(vec![], &[]));
        drain(store, 3);
        assert_eq!(refs(), 0);
    }
}

#[test]
fn embedded_branch_steps_recover_without_a_source_blob() {
    use commonfabric_core_kernel::{Clearance, make_principal};
    use commonfabric_core_store::history::RecordedBranchEffect;
    use serde_bytes::ByteBuf;

    #[derive(serde::Serialize)]
    enum LegacyEntry<'a> {
        Event {
            event: &'a log::LoggedEvent,
            changes: Vec<log::PriorRowChange>,
            effects: Vec<RecordedBranchEffect>,
        },
    }

    #[derive(serde::Serialize)]
    enum LegacyStep {
        Branch(u64, u64, ByteBuf, Vec<ByteBuf>),
        ReservedBranch(u64, u64, ByteBuf, Vec<ByteBuf>, u64),
    }

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("source");
    let mut source = setup(&path);
    submit(&mut source, 1, writes(vec![], &[]));
    let mut branch = Branch::fork(&mut source, WRITER, 7, 1).unwrap();
    let mut input = event(2);
    input.arguments[0].value = vec![9; 8192];
    branch
        .record(&mut source, input, writes(vec![], &[]))
        .unwrap();
    drop(source);

    // A deletion captures a complete row image, including the blob address.
    // Only the embedded step can supply its bytes during recovery.
    let body = vec![7; 8192];
    let mut local = row(3, 30);
    local.fields.insert(3, Value::Bytes(body.clone()));
    let mut rows = setup(&dir.path().join("rows"));
    submit(&mut rows, 1, writes(vec![local.clone()], &[]));
    submit(&mut rows, 2, writes(vec![], &[3]));
    let entry = rmp_serde::to_vec(&LegacyEntry::Event {
        event: &branch.events()[0],
        changes: batch(&rows, 2).unwrap().prior_rows,
        effects: vec![],
    })
    .unwrap();

    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute("DELETE FROM meta WHERE k LIKE 'branch/%'", [])
        .unwrap();
    db.execute("DELETE FROM blobs", []).unwrap();
    for (name, step) in [
        (
            "original",
            LegacyStep::Branch(7, 1, entry.clone().into(), vec![body.clone().into()]),
        ),
        (
            "reserved",
            LegacyStep::ReservedBranch(7, 1, entry.into(), vec![body.into()], 2),
        ),
    ] {
        db.execute(
            "UPDATE meta SET v=? WHERE k=(SELECT max(k) FROM meta WHERE k LIKE 'step/%')",
            [rmp_serde::to_vec(&step).unwrap()],
        )
        .unwrap();
        let mut dest = setup(&dir.path().join(name));
        Store::open(&path)
            .unwrap()
            .read(|snapshot| {
                Sequencer::open(&mut dest, BatchLimits::default())?.replay_batch(
                    snapshot,
                    0,
                    1,
                    &mut |_, _, _| Ok(writes(vec![], &[])),
                    BatchOptions::default(),
                )
            })
            .unwrap();
        let restored = Branch::open(&dest, WRITER, 7).unwrap();
        // The embedded entry pairs the original input with the captured row.
        let mut expected = branch.events()[0].clone();
        expected.written = vec![(R, local.id)];
        assert_eq!(restored.events(), &[expected]);
        let public = Clearance::new(&make_principal(10, &[]), &[], Default::default(), None);
        let recovered = restored
            .get(&dest, WRITER, &public, R, &local.id)
            .unwrap()
            .unwrap();
        assert_eq!(recovered.fields, local.fields);
    }
}

#[test]
fn branch_member_absence_respects_a_separate_membership_ceiling() {
    use commonfabric_core_kernel::{Clearance, make_principal};
    let mut store = Store::open_in_memory().unwrap();
    let mut plan = plan();
    let ceiling = (R.lineage, PolicyId(2));
    plan.policies.insert(ceiling.1, declaration(&[], None));
    plan.relations
        .get_mut(&R.relation)
        .unwrap()
        .policies
        .write_ceiling = Some(ceiling.1);
    store.install_plan(&plan).unwrap();
    store
        .set_member(Subject::Principal(OWNER), Some(Role::Owner))
        .unwrap();
    let mut branch = Branch::fork(&mut store, OWNER, 9, 0).unwrap();
    let public = Clearance::new(&make_principal(10, &[]), &[], Default::default(), None);
    assert!(
        branch
            .member_source(&store, OWNER, &public, R, &[7; 32])
            .unwrap()
            .is_none()
    );
    branch
        .tighten(&mut store, OWNER, ceiling, declaration(&["secret"], None))
        .unwrap();
    assert!(matches!(
        branch.member_source(&store, OWNER, &public, R, &[7; 32]),
        Err(Error::Unauthorized(OWNER))
    ));
}

/// Commits one event's writes as a batch stamped `at_ms`.
fn submit_at(s: &mut Store, ingress: u64, at_ms: i64, overlay: EventOverlay) {
    let mut overlay = Some(overlay);
    Sequencer::open(s, BatchLimits::default())
        .unwrap()
        .submit(
            vec![event(ingress)],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(overlay.take().unwrap()),
            BatchOptions {
                coarse_time_ms: at_ms,
                ..Default::default()
            },
        )
        .unwrap();
}

const ROOT_TEXT: u32 = 0;
const DIRECTORY_TEXT: u32 = 1 << 31;
const OTHER_TEXT: u32 = 1;
const FOREIGN_TEXT: u32 = 2;
const FOREIGN: LineageId = LineageId([4; 32]);

/// Adds rows 1 and 2 to `R` at 1000 and 2000 ms and publishes four text
/// indexes: two over `R`, one over an empty collection of the same plan,
/// and one in another lineage.
fn searched(path: &Path) -> Store {
    let mut s = setup(path);
    let mut plan = plan();
    let other = RelationId(2);
    let empty = plan.relations[&R.relation].clone();
    plan.relations.insert(other, empty);
    plan.queries = [R.relation, other]
        .into_iter()
        .enumerate()
        .map(|(id, relation)| (QueryId(id as u32), scan(relation)))
        .collect();
    s.install_plan(&plan).unwrap();
    IngressReservations::open(&mut s, NonZeroU64::MIN, 100, |_| Ok(())).unwrap();
    for id in 1..=2 {
        let rows = vec![row(id, id.into())];
        submit_at(&mut s, id.into(), i64::from(id) * 1000, writes(rows, &[]));
    }
    let hash = executable_hash(&plan).unwrap();
    for (id, lineage, query) in [
        (ROOT_TEXT, R.lineage, 0),
        (DIRECTORY_TEXT, R.lineage, 0),
        (OTHER_TEXT, R.lineage, 1),
        (FOREIGN_TEXT, FOREIGN, 0),
    ] {
        publish_text(&mut s, id, lineage, hash, QueryId(query));
    }
    s
}

fn scan(relation: RelationId) -> QueryDef {
    QueryDef {
        parameters: vec![],
        nodes: vec![QueryNode {
            row_type: TypeId(2),
            operator: Operator::Scan { relation },
        }],
        output: QueryEdge {
            node: NodeId(0),
            row_type: TypeId(2),
        },
        viewer_dependent: false,
        inputs: [ViewInput::Relation { relation }].into(),
        identity: ElementIdentity::Input { from: NodeId(0) },
        row_set_mode: RowSetMode::Strict,
        evaluation: Evaluation::Incremental,
        guards: vec![],
    }
}

fn publish_text(s: &mut Store, id: u32, lineage: LineageId, plan: PlanHash, query: QueryId) {
    let site = search::Index { id, fields: 1 };
    let mut definition = lineage.0.to_vec();
    definition.extend(plan.0);
    definition.extend(query.0.to_le_bytes());
    definition.extend(id.to_le_bytes());
    s.write(|w| {
        w.prepare_text_site(site, &definition)?;
        w.publish_text_site(site, &definition)
    })
    .unwrap();
}

fn published_text(s: &Store, lineage: LineageId) -> Vec<u32> {
    let published = s.read(|s| s.published_text_sites(&lineage.0)).unwrap();
    let mut ids: Vec<_> = published.into_values().collect();
    ids.sort();
    ids
}

/// SEARCH-17. These operations write no text index entries.
#[test]
fn undo_recovery_and_rewind_unpublish_the_text_indexes_of_changed_collections() {
    let operations: [fn(&mut Store); 3] = [
        |s| assert_eq!(undo(s, 2, input(3)).unwrap().restored.len(), 1),
        |s| assert_eq!(recover(s, 1, input(3)).unwrap().removed, 1),
        |s| assert_eq!(rewind_to_timestamp_ms(s, 1000, 9000).unwrap().removed, 1),
    ];
    for operation in operations {
        let dir = tempfile::tempdir().unwrap();
        let mut s = searched(&dir.path().join("history"));
        assert_eq!(
            published_text(&s, R.lineage),
            [ROOT_TEXT, OTHER_TEXT, DIRECTORY_TEXT]
        );
        operation(&mut s);
        assert_eq!(ids(&s), [1]);
        assert_eq!(published_text(&s, R.lineage), [OTHER_TEXT]);
        assert_eq!(published_text(&s, FOREIGN), [FOREIGN_TEXT]);
    }
}

/// SEARCH-17. The creation of an instance writes its starting rows this way.
#[test]
fn an_administrative_row_write_unpublishes_the_text_indexes_of_its_collection() {
    let changes: [fn(&Writer) -> binding::Result<()>; 2] = [
        |w| w.upsert(R, &row(3, 3)),
        |w| w.delete(R, &[1; 32]).map(|_| ()),
    ];
    for change in changes {
        let dir = tempfile::tempdir().unwrap();
        let mut s = searched(&dir.path().join("history"));
        let options = BatchOptions {
            write_plane: Some(Box::new(move |w, _| change(w))),
            ..Default::default()
        };
        let mut overlay = Some(writes(vec![], &[]));
        Sequencer::open(&mut s, BatchLimits::default())
            .unwrap()
            .submit(
                vec![event(3)],
                &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(overlay.take().unwrap()),
                options,
            )
            .unwrap();
        assert_eq!(published_text(&s, R.lineage), [OTHER_TEXT]);
        assert_eq!(published_text(&s, FOREIGN), [FOREIGN_TEXT]);
    }
}

#[test]
fn an_index_of_an_unknown_plan_stays_published_until_a_row_changes() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = searched(&dir.path().join("history"));
    submit(&mut s, 3, writes(vec![], &[2]));
    publish_text(&mut s, 3, R.lineage, PlanHash([6; 32]), QueryId(0));
    assert!(undo(&mut s, 2, input(4)).unwrap().restored.is_empty());
    assert_eq!(published_text(&s, R.lineage), [OTHER_TEXT, 3]);
    assert_eq!(undo(&mut s, 3, input(5)).unwrap().restored.len(), 1);
    assert_eq!(published_text(&s, R.lineage), [OTHER_TEXT]);
}

/// Four batches, at 1000, 2000, 3000 and 4000 ms. Batch `i` adds row `i`
/// and sets row 9, which the writer issued under a labelled field, to `i`.
fn timeline(path: &Path) -> Store {
    let mut s = setup(path);
    // Admission reserves every identifier it hands out. These events use 1 to 4.
    IngressReservations::open(&mut s, NonZeroU64::MIN, 100, |_| Ok(())).unwrap();
    let class = LabelStore::open(&s)
        .unwrap()
        .write(&mut s, |tx| {
            tx.intern_class(Label {
                confidentiality: vec![],
                integrity: vec![IntegrityAtom::AuthoredBy {
                    sender: "writer".into(),
                    message_id: None,
                }],
            })
        })
        .unwrap();
    for i in 1..=4 {
        let mut issued = row(9, i.into());
        issued.issuer = Some(WRITER.0);
        issued.field_labels.insert(1, class);
        let rows = vec![row(i, i.into()), issued];
        submit_at(&mut s, i.into(), i64::from(i) * 1000, writes(rows, &[]));
    }
    s
}

fn ids(s: &Store) -> Vec<u8> {
    let rows = s.reader().unwrap().read(|s| s.scan_relation(R)).unwrap();
    let mut ids: Vec<_> = rows.iter().map(|row| row.id[0]).collect();
    ids.sort_unstable();
    ids
}

#[test]
fn rewind_writes_nothing_at_or_after_the_head() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = timeline(&dir.path().join("history"));
    for target_ms in [4000, i64::MAX] {
        assert_eq!(
            rewind_to_timestamp_ms(&mut s, target_ms, 9000).unwrap(),
            RewindReport {
                target_ms,
                head_batch_before: 4,
                target_batch: 4,
                ..Default::default()
            }
        );
    }
    assert!(batch(&s, 5).is_none());
    assert_eq!(ids(&s), [1, 2, 3, 4, 9]);
}

#[test]
fn rewind_keeps_each_batch_at_or_before_the_target_exactly_as_recorded() {
    for (target_ms, kept) in [(1999, 1), (2000, 2), (2999, 2), (3000, 3)] {
        let dir = tempfile::tempdir().unwrap();
        let mut s = timeline(&dir.path().join("history"));
        let recorded = s
            .reader()
            .unwrap()
            .read(|s| log::rebuild_at_batch(s, 0, kept, &[R]))
            .unwrap()
            .remove(&R)
            .unwrap();
        // Only the issuer may reinstate a statement (DATA-57). A host
        // rewind reproduces the offline store at the chosen moment.
        assert!(matches!(
            recover(&mut s, kept, input(5)),
            Err(Error::WriteDenied(_))
        ));
        let report = rewind_to_timestamp_ms(&mut s, target_ms, 9000).unwrap();
        let kept_rows = usize::try_from(kept).unwrap();
        assert_eq!(
            report,
            RewindReport {
                target_ms,
                head_batch_before: 4,
                target_batch: kept,
                rewound_batches: 4 - kept,
                floor_hit: false,
                batch: Some(5),
                restored: kept_rows + 1,
                removed: 4 - kept_rows,
                expired: vec![],
            }
        );
        let rows = s.reader().unwrap().read(|s| s.scan_relation(R)).unwrap();
        assert_eq!(rows.len(), recorded.len());
        for row in rows {
            // The batch that writes a row back gives it a new version.
            let mut expected = recorded[&row.id].clone();
            expected.version = row.version;
            assert_eq!(row, expected);
        }
        let record = batch(&s, 5).unwrap();
        assert_eq!(record.header.coarse_time_ms, 9000);
        let [event] = record.events.as_slice() else {
            panic!("One rewind input")
        };
        assert_eq!(
            (event.principal, event.target.as_slice()),
            (HOST.0, b"history/rewind".as_slice())
        );
        assert_eq!(
            event.outcome,
            EventOutcome::Accepted(rmp_serde::to_vec(&report).unwrap())
        );
    }
}

#[test]
fn rewind_before_retained_history_stops_at_the_floor() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = timeline(&dir.path().join("trimmed"));
    for floor in 1..=2 {
        assert_eq!(log::trim_batch_log(&mut s, 2).unwrap(), floor);
    }
    let report = rewind_to_timestamp_ms(&mut s, 500, 9000).unwrap();
    assert_eq!(
        (
            report.target_batch,
            report.rewound_batches,
            report.floor_hit
        ),
        (2, 2, true)
    );
    assert_eq!(ids(&s), [1, 2, 9]);
    assert_eq!(get(&s, 9).unwrap().fields, row(9, 2).fields);

    // With nothing trimmed, the floor is the state before the first batch.
    let mut s = timeline(&dir.path().join("whole"));
    let report = rewind_to_timestamp_ms(&mut s, 500, 9000).unwrap();
    assert_eq!(
        (report.target_batch, report.floor_hit, report.removed),
        (0, false, 5)
    );
    assert!(ids(&s).is_empty());
}

#[test]
fn a_rewind_that_needs_too_many_pages_reports_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    let mut s = timeline(&path);
    limit_commits(&path);
    assert!(matches!(
        rewind_to_timestamp_ms(&mut s, 2500, 9000),
        Err(Error::Store(binding::Error::WalBudgetExceeded))
    ));
    assert_eq!(ids(&s), [1, 2, 3, 4, 9]);
    assert_eq!(get(&s, 9).unwrap().fields, row(9, 4).fields);
}

#[test]
fn a_write_after_a_rewind_commits_and_survives_reopening() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    let mut s = timeline(&path);
    rewind_to_timestamp_ms(&mut s, 2500, 9000).unwrap();
    submit_at(&mut s, 6, 9500, writes(vec![row(5, 5)], &[]));
    assert_eq!(ids(&s), [1, 2, 5, 9]);
    s.park().unwrap();
    let s = Store::open(&path).unwrap();
    assert_eq!(ids(&s), [1, 2, 5, 9]);
    assert_eq!(get(&s, 9).unwrap().fields, row(9, 2).fields);
    assert_eq!(batch(&s, 6).unwrap().header.coarse_time_ms, 9500);
}

#[test]
fn rewound_store_passes_format_upgrade_replay_plan_check() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    let mut s = timeline(&path);
    rewind_to_timestamp_ms(&mut s, 2500, 9000).unwrap();
    s.park().unwrap();
    // Simulate opening a rewound store across a format upgrade (format 5 -> current),
    // which runs `log::check_replay_plans` over every retained batch including `history/rewind`.
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute("UPDATE meta SET v = X'35' WHERE k = 'format'", [])
            .unwrap();
    }
    let s = Store::open(&path).unwrap();
    assert_eq!(ids(&s), [1, 2, 9]);
}

/// A server logs these texts. They say where an error is by the number of a
/// relation, field, policy or batch, and name no row, person or required claim.
#[test]
fn the_text_of_an_error_names_places_by_number_only() {
    const PERSON: PrincipalId = PrincipalId([0xab; 32]);
    const DID: &str = "did:key:zSomebody";
    let row = Location {
        relation: RelationKey {
            lineage: LineageId([0xcd; 32]),
            relation: RelationId(41),
        },
        id: [0xef; 32],
        field: None,
    };
    let field = Location {
        field: Some(42),
        ..row
    };
    let policy = (row.relation.lineage, PolicyId(43));
    let failures = |location| {
        vec![FloorFailure {
            location,
            policy,
            required: IntegrityPattern::AuthoredBy {
                sender: Some(DID.into()),
                message_id: None,
            },
        }]
    };
    let recovery = |failures| {
        Error::RecoveryRefused(RecoveryRefusalReport {
            target: 47,
            failures,
        })
    };
    let outside = Error::OutsideHistory {
        target: 44,
        floor: 45,
        head: 46,
    };
    let errors: [(Error, &[u32]); 20] = [
        (binding::Error::WalBudgetExceeded.into(), &[]),
        (KernelFault::LabelIdsExhausted.into(), &[]),
        (Error::Unauthorized(PERSON), &[]),
        (outside, &[44, 45, 46]),
        (Error::NoEventAtGenesis, &[]),
        (Error::PolicyUnavailable(policy), &[43]),
        (Error::PolicyLoosening(policy), &[43]),
        (Error::AmbiguousPlan(row.relation), &[41]),
        (Error::Undecoded(row.relation.lineage), &[]),
        (Error::WriteDenied(row), &[41]),
        (Error::WriteDenied(field), &[41, 42]),
        (Error::LayoutChanged(row), &[41]),
        (Error::Undeclared(field), &[41, 42]),
        (Error::Floors(failures(row)), &[41]),
        (Error::Floors(vec![]), &[]),
        (recovery(failures(field)), &[41, 42]),
        (recovery(vec![]), &[]),
        (Error::StaleBranch, &[]),
        (Error::InvalidBranch, &[]),
        (Error::UnsupportedOverlay, &[]),
    ];
    for (error, numbers) in errors {
        let text = error.to_string();
        let named: Vec<u32> = text
            .split(|c: char| !c.is_ascii_digit())
            .filter_map(|digits| digits.parse().ok())
            .collect();
        assert_eq!(named, numbers, "{text}");
        for hidden in [DID, "abab", "cdcd", "efef", "171", "205", "239"] {
            assert!(!text.contains(hidden), "{text}");
        }
        assert!(text.contains(' '), "{text}");
    }
}

fn private_write() -> commonfabric_core_store::log::RefusalReason {
    let private = commonfabric_core_kernel::Label {
        confidentiality: vec![vec![]],
        ..Default::default()
    };
    let reason = commonfabric_core_store::schema::outcome::Reason::check_bound(
        Some(&private),
        &Default::default(),
    )
    .unwrap()
    .unwrap();
    commonfabric_core_store::log::RefusalReason::Denied(reason)
}
