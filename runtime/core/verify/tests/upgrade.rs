//! Exercises the static decisions of T-LIFE-2 with independently verified plans.

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use UpgradeRejection::*;
use commonfabric_core_ir::plan::*;
use commonfabric_core_verify::{
    BOOTSTRAP_EXECUTION_PROFILE, InstalledPlan, PlanRejection, upgrade::*, verify_plan,
};

const LINEAGE: LineageId = LineageId([1; 32]);
const R: RelationId = RelationId(1);
const F: FieldId = FieldId(2);
const G: FieldId = FieldId(3);
const P: PolicyId = PolicyId(4);
const INT: TypeId = TypeId(0);
const BOOL: TypeId = TypeId(1);
const ROW: TypeId = TypeId(2);
const FIELD: Target = Target::Field(R, F);
const VERB: VerbId = VerbId(5);
const VIEW: ViewId = ViewId(6);
const HANDLER: HandlerId = HandlerId(7);
const QUERY: QueryId = QueryId(8);
const CONSUMER: LineageId = LineageId([2; 32]);

fn field(ty: TypeId) -> FieldType {
    FieldType {
        ty,
        optional: false,
        requires_integrity: None,
    }
}

fn stored(plan: &mut ExecutablePlan, fields: &[(FieldId, FieldType)]) {
    declare(plan, R, ROW, fields);
}

fn declare(
    plan: &mut ExecutablePlan,
    id: RelationId,
    row_type: TypeId,
    fields: &[(FieldId, FieldType)],
) {
    let types: PlanTable<_, _> = fields.iter().cloned().collect();
    plan.types[row_type.0 as usize] = TypeDef::Row {
        fields: types.clone(),
    };
    plan.relations.insert(
        id,
        RelationDef {
            row_type,
            kind: RowKind::Record,
            scope: Scope::PerSpace,
            fields: types
                .into_iter()
                .map(|(id, ty)| {
                    (
                        id,
                        FieldDef {
                            ty,
                            nested_path: None,
                            storage: StorageClass::Column,
                            default: None,
                            floor: None,
                            write_ceiling: None,
                        },
                    )
                })
                .collect(),
            owner_column: None,
            policies: Default::default(),
            allow_skip: false,
            indexes: Default::default(),
            source: RelationSource::Stored,
        },
    );
}

fn plan() -> ExecutablePlan {
    let mut plan = ExecutablePlan {
        header: Header {
            format_version: 1,
            language_version: 1,
            execution_profile: BOOTSTRAP_EXECUTION_PROFILE,
            lineage: LINEAGE,
        },
        types: vec![TypeDef::Int, TypeDef::Bool, TypeDef::Unit],
        relations: Default::default(),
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
        policies: Default::default(),
        labels: Default::default(),
        interface: Default::default(),
    };
    stored(&mut plan, &[(F, field(INT))]);
    plan
}

type Entry = (u32, LockScope, Option<&'static str>);
const BASE: [Entry; 2] = [
    (1, LockScope::Relation, Some("r")),
    (2, LockScope::Fields(R), Some("f")),
];

fn lock(extra: &[Entry]) -> LockSnapshot<'static> {
    LockSnapshot::new(
        LINEAGE,
        BASE.into_iter().chain(extra.iter().copied()),
        BTreeMap::new(),
    )
    .unwrap()
}

fn compare(
    a: &ExecutablePlan,
    b: &ExecutablePlan,
    x: &LockSnapshot<'_>,
    y: &LockSnapshot<'_>,
) -> Result<UpgradePlan, UpgradeRejection> {
    let current = verify_plan(a).unwrap();
    let candidate = verify_plan(b).unwrap();
    verify_upgrade(&UpgradeCheckInput::new(
        &current,
        &candidate,
        LockUpgradeInput {
            current: x,
            candidate: y,
        },
    ))
}

fn atom(user: &str) -> PolicyAtom {
    PolicyAtom {
        kind: atom_kind::USER,
        parameters: vec![AtomParameter::Principal { value: user.into() }],
        guards: Default::default(),
        evidence: Default::default(),
    }
}

fn policy(readers: &[&str], integrity: IntegrityExpr) -> PolicyDef {
    let mut clauses = PlanKeys::new();
    if !readers.is_empty() {
        clauses.insert(PolicyClause {
            alternatives: readers.iter().map(|s| atom(s)).collect(),
        });
    }
    PolicyDef {
        confidentiality: Confidentiality { clauses },
        integrity,
        authorship: None,
        represented_principal: None,
        authorized_writers: None,
    }
}

fn evidence(user: &str) -> IntegrityExpr {
    IntegrityExpr::Atom { atom: atom(user) }
}

fn labeled(target: Target, policy: PolicyDef) -> ExecutablePlan {
    let mut plan = plan();
    plan.policies.insert(P, policy);
    let rel = plan.relations.get_mut(&R).unwrap();
    match target {
        Target::Relation(_) => rel.policies.declared_floor = Some(P),
        Target::Existence(_) => rel.policies.existence = Some(P),
        Target::Field(_, _) => rel.fields.get_mut(&F).unwrap().floor = Some(P),
        _ => unreachable!(),
    }
    plan
}

#[test]
fn lineage_precedes_missing_lock_and_format_checks() {
    let base = plan();
    let current = verify_plan(&base).unwrap();
    let mut other = plan();
    other.header.lineage = CONSUMER;
    let candidate = verify_plan(&other).unwrap();
    let lock = lock(&[]);
    let mut input = UpgradeCheckInput::new(
        &current,
        &candidate,
        LockUpgradeInput {
            current: &lock,
            candidate: &lock,
        },
    );
    input.locks = None;
    input.max_supported_fn_version = 0;
    assert_eq!(verify_upgrade(&input), Err(LineageMismatch));
    input.candidate = &current;
    assert_eq!(verify_upgrade(&input), Err(InvalidLock));
    input.locks = Some(LockUpgradeInput {
        current: &lock,
        candidate: &lock,
    });
    assert_eq!(verify_upgrade(&input), Err(UnsupportedFunctionVersion(1)));
}

#[test]
fn both_locks_must_cover_their_plans_and_preserve_retirements() {
    let a = plan();
    let base = lock(&[]);
    let foreign = LockSnapshot::new(CONSUMER, BASE, BTreeMap::new()).unwrap();
    let empty = LockSnapshot::new(LINEAGE, [], BTreeMap::new()).unwrap();
    let retired = lock(&[(3, LockScope::Fields(R), None)]);
    let revived = lock(&[(3, LockScope::Fields(R), Some("new"))]);
    for (old, new) in [
        (&base, &foreign),
        (&base, &empty),
        (&empty, &empty),
        (&retired, &base),
        (&retired, &revived),
    ] {
        assert_eq!(compare(&a, &a, old, new), Err(InvalidLock));
    }
    let mut b = a.clone();
    stored(&mut b, &[]);
    assert_eq!(compare(&a, &b, &base, &base), Err(InvalidLock));
}

#[test]
fn a_lock_that_contradicts_itself_is_refused() {
    let [relation, field] = BASE;
    for entries in [
        // One number twice, and one name for two numbers.
        vec![relation, relation],
        vec![relation, (3, LockScope::Relation, Some("r"))],
        // A field of a relation that the lock lacks or that is retired.
        vec![field],
        vec![(1, LockScope::Relation, None), field],
        // A site without its identity.
        vec![(5, LockScope::Site, Some("site"))],
    ] {
        let lock = LockSnapshot::new(LINEAGE, entries, BTreeMap::new());
        assert_eq!(lock.unwrap_err(), InvalidLock);
    }
    let sites = BTreeMap::from([(5, SiteId([5; 32]))]);
    let lock = LockSnapshot::new(LINEAGE, BASE, sites);
    assert_eq!(lock.unwrap_err(), InvalidLock);
}

/// Another pattern creates the instances (LIFE-15). They need a value for each
/// input that is new, and a list that they got from the other pattern stays.
#[test]
fn created_instances_need_every_new_input_and_keep_the_lists_they_got() {
    let old = plan();
    let base = lock(&[]);
    let check = |old: &ExecutablePlan, new: &ExecutablePlan, created: bool| {
        let current = verify_plan(old).unwrap();
        let candidate = verify_plan(new).unwrap();
        let locks = LockUpgradeInput {
            current: &base,
            candidate: &base,
        };
        let mut input = UpgradeCheckInput::new(&current, &candidate, locks);
        input.created = created;
        verify_upgrade(&input).map(|report| report.changes)
    };

    let id = InputId(9);
    let with = |ty: TypeDef, default: bool| {
        let mut new = old.clone();
        let mut input = InputDef {
            ty: INT,
            kind: InputKind::Value,
            default: None,
            requires_integrity: None,
            wish: None,
            scope: None,
        };
        if ty != TypeDef::Int {
            input.ty = TypeId(new.types.len() as u32);
            new.types.push(ty);
        }
        if default {
            input.default = Some(ConstantId(new.constants.len() as u32));
            let value = Literal::Int { value: 0 };
            new.constants.push(Constant::Value { ty: INT, value });
        }
        new.inputs.insert(id, input);
        new
    };
    let needed = with(TypeDef::Int, false);
    assert_eq!(check(&old, &needed, true), Err(MissingInput(id)));
    assert_eq!(check(&old, &needed, false), Ok(vec![]));
    let optional = TypeDef::Optional { value: INT };
    for new in [with(TypeDef::Int, true), with(optional, false)] {
        assert_eq!(check(&old, &new, true), Ok(vec![]));
        assert_eq!(check(&new, &needed, true), Err(MissingInput(id)));
        assert_eq!(check(&needed, &new, true), Ok(vec![]));
    }

    // The source still declares the list, for the pattern that creates them.
    let mut new = old.clone();
    new.relations.clear();
    assert_eq!(check(&old, &new, true), Ok(vec![]));
    assert_eq!(check(&old, &new, false), Err(InvalidLock));
}

/// The path of a pattern begins the names of its tables, views and exports.
#[test]
fn a_lock_names_the_declarations_of_a_pattern() {
    let lock = lock(&[
        (5, LockScope::Export, Some("entry#Page.make")),
        (6, LockScope::View, Some("entry#Page.titles")),
        (7, LockScope::Handler, Some("entry#make")),
        (8, LockScope::View, None),
    ]);
    let names = [1, 2, 5, 6, 7, 8, 9].map(|id| lock.declaration(id));
    let [make, titles] = ["entry#Page.make", "entry#Page.titles"].map(Some);
    assert_eq!(names, [Some("r"), None, make, titles, None, None, None]);
}

#[test]
fn relation_and_field_renames_new_relations_and_background_indexes_leave_rows_alone() {
    let a = plan();
    let mut b = a.clone();
    let index = SearchIndexId(8);
    b.relations.get_mut(&R).unwrap().indexes.insert(
        index,
        IndexDef::Ordered {
            keys: vec![
                OrderKey {
                    column: OrderColumn::Field { field: F },
                    direction: Direction::Ascending,
                },
                OrderKey {
                    column: OrderColumn::RowIdentity,
                    direction: Direction::Ascending,
                },
            ],
        },
    );
    let mut rel = a.relations[&R].clone();
    rel.fields.clear();
    rel.row_type = TypeId(3);
    b.types.push(TypeDef::Row {
        fields: Default::default(),
    });
    b.relations.insert(RelationId(9), rel);
    let next = LockSnapshot::new(
        LINEAGE,
        [
            (1, LockScope::Relation, Some("records")),
            (2, LockScope::Fields(R), Some("value")),
            (9, LockScope::Relation, Some("other")),
        ],
        BTreeMap::new(),
    )
    .unwrap();
    let report = compare(&a, &b, &lock(&[]), &next).unwrap();
    assert_eq!(
        report.changes,
        [
            SchemaChange {
                target: Target::Relation(R),
                change: Change::Renamed
            },
            SchemaChange {
                target: FIELD,
                change: Change::Renamed
            },
            SchemaChange {
                target: Target::Index(R, index),
                change: Change::BuildIndexInBackground
            },
            SchemaChange {
                target: Target::Relation(RelationId(9)),
                change: Change::AddedRelation
            },
        ]
    );
    assert!(
        report
            .changes
            .iter()
            .all(|c| c.row_work() == RowWork::NoRowRewrite)
    );
    let retired = lock(&[(9, LockScope::Relation, None)]);
    let report = compare(&b, &a, &next, &retired).unwrap();
    assert!(report.changes.contains(&SchemaChange {
        target: Target::Relation(RelationId(9)),
        change: Change::RetiredForMaintenance
    }));
    assert!(
        report
            .changes
            .iter()
            .all(|c| c.row_work() == RowWork::NoRowRewrite)
    );
}

const LINKS: RelationId = RelationId(9);
const LINK: FieldId = FieldId(10);
/// References to a row of `R`, and to a row of `LINKS`.
const TO_ROW: TypeId = TypeId(3);
const TO_LINKS: TypeId = TypeId(4);
const LINKS_ROW: TypeId = TypeId(5);
/// The first type that `linked` adds for its caller.
const ADDED: TypeId = TypeId(6);

/// A plan whose relation `LINKS` has one field, of type `link`, beside `R`
/// with the fields of `rows`.
fn linked(rows: &[(FieldId, FieldType)], added: &[TypeDef], link: TypeId) -> ExecutablePlan {
    let mut p = plan();
    stored(&mut p, rows);
    p.types.extend([
        TypeDef::Reference {
            kind: RefKind::RowRef { row_type: ROW },
        },
        TypeDef::Reference {
            kind: RefKind::RowRef {
                row_type: LINKS_ROW,
            },
        },
        TypeDef::Unit,
    ]);
    p.types.extend(added.iter().cloned());
    declare(&mut p, LINKS, LINKS_ROW, &[(LINK, field(link))]);
    p
}

fn optional(ty: TypeId) -> FieldType {
    FieldType {
        optional: true,
        ..field(ty)
    }
}

fn links(extra: &[Entry]) -> LockSnapshot<'static> {
    let own = [
        (9, LockScope::Relation, Some("links")),
        (10, LockScope::Fields(LINKS), Some("link")),
    ];
    lock(
        &own.into_iter()
            .chain(extra.iter().copied())
            .collect::<Vec<_>>(),
    )
}

#[test]
fn a_new_field_needs_nothing_where_a_stored_reference_names_its_row() {
    let next = links(&[(3, LockScope::Fields(R), Some("g"))]);
    let held = [
        (vec![], TO_ROW),
        (vec![TypeDef::Array { element: TO_ROW }], ADDED),
        (vec![TypeDef::Optional { value: TO_ROW }], ADDED),
        (
            vec![TypeDef::Record {
                fields: [(0, field(TO_ROW)), (1, field(INT))].into(),
            }],
            ADDED,
        ),
        (
            vec![TypeDef::Union {
                cases: [(0, TO_ROW), (1, INT)].into(),
            }],
            ADDED,
        ),
    ];
    for (added, link) in held {
        let a = linked(&[(F, field(INT))], &added, link);
        let b = linked(&[(F, field(INT)), (G, optional(BOOL))], &added, link);
        assert_eq!(
            compare(&a, &b, &links(&[]), &next).unwrap().changes,
            [SchemaChange {
                target: Target::Field(R, G),
                change: Change::AddedField {
                    default: None,
                    floor: None
                }
            }],
            "{added:?}"
        );
        // The way back drops the field, which needs nothing either.
        let retired = links(&[(3, LockScope::Fields(R), None)]);
        assert_eq!(
            compare(&b, &a, &next, &retired).unwrap().changes,
            [SchemaChange {
                target: Target::Field(R, G),
                change: Change::RetiredForMaintenance
            }],
            "{added:?}"
        );
    }
}

#[test]
fn a_row_that_refers_to_its_own_relation_takes_a_new_field() {
    let to_itself = |rows: &[(FieldId, FieldType)]| linked(rows, &[], TO_ROW);
    let before = [(F, field(INT)), (G, optional(TO_ROW))];
    let after = [
        (F, field(INT)),
        (G, optional(TO_ROW)),
        (FieldId(11), optional(BOOL)),
    ];
    let current = links(&[(3, LockScope::Fields(R), Some("reply"))]);
    let next = links(&[
        (3, LockScope::Fields(R), Some("reply")),
        (11, LockScope::Fields(R), Some("h")),
    ]);
    let report = compare(&to_itself(&before), &to_itself(&after), &current, &next).unwrap();
    assert_eq!(report.changes.len(), 1);
    assert_eq!(report.changes[0].target, Target::Field(R, FieldId(11)));
}

#[test]
fn a_field_becomes_optional_where_a_stored_reference_names_its_row() {
    let lock = links(&[(3, LockScope::Fields(R), Some("g"))]);
    let [required, optional] =
        [field(BOOL), optional(BOOL)].map(|ty| linked(&[(F, field(INT)), (G, ty)], &[], TO_ROW));
    let report = compare(&required, &optional, &lock, &lock).unwrap();
    assert!(report.changes.is_empty(), "{report:?}");
}

/// Another pattern can supply the instance or the list that such a field holds. Each use
/// of an instance checks its contract (XSPACE-37). Nothing checks the rows of a list again.
#[test]
fn the_rows_of_a_stored_list_have_to_be_as_before() {
    let shown = InterfaceId(0);
    let next = links(&[(3, LockScope::Fields(R), Some("g"))]);
    let instance = [TypeDef::Reference {
        kind: RefKind::Instance { interface: shown },
    }];
    let list = [
        TypeDef::Row {
            fields: [(F, field(TO_ROW))].into(),
        },
        TypeDef::Reference {
            kind: RefKind::Collection { row_type: ADDED },
        },
    ];
    let changed = Err(IncompatibleTypeWithoutMigration(Target::Field(LINKS, LINK)));
    for (added, link, refused) in [
        (&instance[..], ADDED, None),
        (&list[..], TypeId(7), Some(changed)),
    ] {
        let holder = |rows: &[(FieldId, FieldType)]| {
            let mut p = linked(rows, added, link);
            p.interface.requires.insert(
                shown,
                MinimumInterface {
                    inputs: Default::default(),
                    outputs: [(
                        ExportFieldId(0),
                        ContractField {
                            name: name("shown"),
                            ty: field(TO_ROW),
                        },
                    )]
                    .into(),
                    queries: Default::default(),
                    verbs: Default::default(),
                    allow_skip: false,
                },
            );
            p
        };
        let a = holder(&[(F, field(INT))]);
        let b = holder(&[(F, field(INT)), (G, optional(BOOL))]);
        assert!(compare(&a, &a, &links(&[]), &links(&[])).is_ok());
        let result = compare(&a, &b, &links(&[]), &next);
        match refused {
            Some(refused) => assert_eq!(result, refused, "{added:?}"),
            None => assert!(result.is_ok(), "{added:?}: {result:?}"),
        }
    }
}

#[test]
fn a_change_that_the_rows_refuse_is_refused_beside_a_reference_to_them() {
    let lock = links(&[(3, LockScope::Fields(R), Some("g"))]);
    let a = linked(&[(F, field(INT)), (G, optional(BOOL))], &[], TO_ROW);
    for (field, rows) in [
        (F, [(F, field(BOOL)), (G, optional(BOOL))]),
        (G, [(F, field(INT)), (G, field(BOOL))]),
    ] {
        assert_eq!(
            compare(&a, &linked(&rows, &[], TO_ROW), &lock, &lock),
            Err(IncompatibleTypeWithoutMigration(Target::Field(R, field)))
        );
    }
    let bare = linked(&[(F, field(INT))], &[], TO_ROW);
    let missing = links(&[]);
    let required = linked(&[(F, field(INT)), (G, field(BOOL))], &[], TO_ROW);
    assert_eq!(
        compare(&bare, &required, &missing, &lock),
        Err(MissingDefault(Target::Field(R, G)))
    );
}

#[test]
fn a_stored_reference_does_not_turn_to_the_rows_of_another_relation() {
    let lock = links(&[]);
    let refused = Err(IncompatibleTypeWithoutMigration(Target::Field(LINKS, LINK)));
    let to = |link| linked(&[(F, field(INT))], &[], link);
    assert_eq!(compare(&to(TO_ROW), &to(TO_LINKS), &lock, &lock), refused);
    assert_eq!(compare(&to(TO_LINKS), &to(TO_ROW), &lock, &lock), refused);

    // Rows without fields are alike, but each belongs to its own relation.
    let twins = |first: &[(FieldId, FieldType)], second: TypeId| {
        let mut p = linked(
            &[(F, field(INT))],
            &[TypeDef::Unit, TypeDef::Unit],
            TypeId(8),
        );
        p.types.push(TypeDef::Reference {
            kind: RefKind::RowRef { row_type: ADDED },
        });
        declare(&mut p, RelationId(12), ADDED, first);
        declare(
            &mut p,
            RelationId(13),
            second,
            if second == ADDED { first } else { &[] },
        );
        p
    };
    let own = [
        (12, LockScope::Relation, Some("first")),
        (13, LockScope::Relation, Some("second")),
    ];
    let before = links(&own);
    let after = links(&[
        own[0],
        own[1],
        (14, LockScope::Fields(RelationId(12)), Some("h")),
    ]);
    let apart = twins(&[], TypeId(7));
    let mut turned = apart.clone();
    turned.types[8] = TypeDef::Reference {
        kind: RefKind::RowRef {
            row_type: TypeId(7),
        },
    };
    assert!(compare(&apart, &apart, &before, &before).is_ok());
    assert_eq!(compare(&apart, &turned, &before, &before), refused);

    // A row type that both relations have does not say whose row a reference
    // names. A reference to it fits only while both have it.
    let same = twins(&[], ADDED);
    assert!(compare(&same, &same, &before, &before).is_ok());
    let split = twins(&[(FieldId(14), optional(BOOL))], TypeId(7));
    assert_eq!(compare(&same, &split, &before, &after), refused);
    let joined = links(&[
        own[0],
        own[1],
        (14, LockScope::Fields(RelationId(12)), None),
    ]);
    assert_eq!(compare(&split, &same, &after, &joined), refused);
}

#[test]
fn another_pattern_still_compares_the_rows_that_an_export_refers_to() {
    // The verb takes a reference to a row of `R`.
    let to_row = |rows: &[(FieldId, FieldType)]| {
        let mut p = provider(&[(F, field(INT))], INT);
        stored(&mut p, rows);
        let to_row = TypeId(p.types.len() as u32);
        p.types.push(TypeDef::Reference {
            kind: RefKind::RowRef { row_type: ROW },
        });
        let argument = p.handlers[&HANDLER].argument_row_type;
        p.types[argument.0 as usize] = TypeDef::Row {
            fields: [(F, field(to_row))].into(),
        };
        p
    };
    let rows = [(F, field(INT)), (G, field(BOOL))];
    let a = to_row(&rows);
    let b = to_row(&[rows[0].clone(), rows[1].clone(), (LINK, optional(INT))]);
    let (current, candidate) = (verify_plan(&a).unwrap(), verify_plan(&b).unwrap());
    let contract = ConsumerContract {
        consumer: CONSUMER,
        bound: &current,
        verbs: [VERB].into(),
        views: Default::default(),
        read: Default::default(),
        queries: Default::default(),
    };
    assert!(contract.accepts(&current));
    assert!(!contract.accepts(&candidate));
}

#[test]
fn old_rows_require_a_default_or_absence_and_never_gain_writer_evidence() {
    let a = plan();
    let mut b = a.clone();
    let base = lock(&[]);
    let next = lock(&[
        (3, LockScope::Fields(R), Some("g")),
        (4, LockScope::Policy, Some("floor")),
    ]);
    stored(&mut b, &[(F, field(INT)), (G, field(BOOL))]);
    let target = Target::Field(R, G);
    assert_eq!(compare(&a, &b, &base, &next), Err(MissingDefault(target)));
    stored(
        &mut b,
        &[
            (F, field(INT)),
            (
                G,
                FieldType {
                    optional: true,
                    ..field(BOOL)
                },
            ),
        ],
    );
    let absent = compare(&a, &b, &base, &next).unwrap();
    assert_eq!(
        absent.changes,
        [SchemaChange {
            target,
            change: Change::AddedField {
                default: None,
                floor: None
            }
        }]
    );
    // The same if only certain writers may give it a value: no old row has one.
    b.policies.insert(P, policy(&["a"], evidence("a")));
    let slot = b.relations.get_mut(&R).unwrap().fields.get_mut(&G).unwrap();
    slot.floor = Some(P);
    slot.ty.requires_integrity = Some(P);
    let TypeDef::Row { fields } = &mut b.types[ROW.0 as usize] else {
        unreachable!()
    };
    fields.get_mut(&G).unwrap().requires_integrity = Some(P);
    let absent = compare(&a, &b, &base, &next).unwrap();
    assert_eq!(
        absent.changes,
        [SchemaChange {
            target,
            change: Change::AddedField {
                default: None,
                floor: Some(P)
            }
        }]
    );
    stored(&mut b, &[(F, field(INT)), (G, field(BOOL))]);
    b.constants.push(Constant::Value {
        ty: BOOL,
        value: Literal::Bool { value: false },
    });
    let slot = b.relations.get_mut(&R).unwrap().fields.get_mut(&G).unwrap();
    slot.default = Some(ConstantId(0));
    slot.floor = Some(P);
    b.policies.insert(P, policy(&["a"], evidence("a")));
    let report = compare(&a, &b, &base, &next).unwrap();
    assert_eq!(
        report.changes[0].change,
        Change::AddedField {
            default: Some(ConstantId(0)),
            floor: Some(P)
        }
    );
    assert_eq!(report.changes[0].row_work(), RowWork::NoRowRewrite);
    assert_eq!(
        report.changes[1].row_work(),
        RowWork::RequiresIntegrityVerification
    );
}

/// A migration gives the old rows a value, and each value has to meet the floor.
#[test]
fn a_floor_on_a_new_field_that_a_migration_fills_needs_verification() {
    let a = plan();
    let mut b = plan();
    stored(&mut b, &[(F, field(INT)), (G, field(BOOL))]);
    b.policies.insert(P, policy(&[], evidence("writer")));
    b.relations
        .get_mut(&R)
        .unwrap()
        .fields
        .get_mut(&G)
        .unwrap()
        .floor = Some(P);
    let current = verify_plan(&a).unwrap();
    let candidate = verify_plan(&b).unwrap();
    let base = lock(&[]);
    let next = lock(&[
        (3, LockScope::Fields(R), Some("g")),
        (4, LockScope::Policy, Some("floor")),
    ]);
    let mut module = plan();
    constant(&mut module, vec![INT], BOOL, FunctionKind::Pure, param(0));
    let source = FieldUse {
        relation: R,
        field: F,
    };
    let mut input = UpgradeCheckInput::new(
        &current,
        &candidate,
        LockUpgradeInput {
            current: &base,
            candidate: &next,
        },
    );
    let target = FieldUse {
        relation: R,
        field: G,
    };
    input.migrations.insert(
        target,
        MigrationFunction {
            module: &module,
            function: FunctionId(0),
            inputs: vec![source],
        },
    );
    let target = Target::Field(R, G);
    let changes = [Change::RaisedIntegrityFloor, Change::Transform];
    assert_eq!(
        verify_upgrade(&input).unwrap().changes,
        changes.map(|change| SchemaChange { target, change })
    );
}

#[test]
fn requiring_direct_authorship_tightens_a_floor_that_a_delegate_could_meet() {
    let lock = lock(&[(4, LockScope::Policy, Some("floor"))]);
    let floor = |kind, who| {
        let mut integrity = evidence(who);
        let IntegrityExpr::Atom { atom } = &mut integrity else {
            unreachable!()
        };
        atom.kind = kind;
        labeled(FIELD, policy(&["a"], integrity))
    };
    let direct = floor(atom_kind::AUTHORED_BY, "a");
    let either = floor(atom_kind::AUTHORED_FOR, "a");
    // Stored rows still need the check. A delegate may have written them.
    assert_eq!(
        compare(&either, &direct, &lock, &lock).unwrap().changes,
        [SchemaChange {
            target: FIELD,
            change: Change::RaisedIntegrityFloor
        }]
    );
    for (from, to) in [
        (&direct, &either),
        (&either, &floor(atom_kind::AUTHORED_BY, "b")),
        (&either, &floor(atom_kind::REPRESENTS_PRINCIPAL, "a")),
    ] {
        assert_eq!(
            compare(from, to, &lock, &lock),
            Err(LoosenedIntegrity(FIELD))
        );
    }
}

#[test]
fn label_53_checks_both_axes_even_under_unchanged_policy_ids() {
    let lock = lock(&[(4, LockScope::Policy, Some("floor"))]);
    for target in [FIELD, Target::Relation(R), Target::Existence(R)] {
        let a = labeled(target, policy(&["a", "b"], evidence("a")));
        let b = labeled(target, policy(&["a"], evidence("a")));
        let c = labeled(
            target,
            policy(
                &["a"],
                IntegrityExpr::All {
                    terms: vec![evidence("a"), evidence("b")],
                },
            ),
        );
        let report = compare(&a, &b, &lock, &lock).unwrap();
        assert_eq!(
            report.changes,
            [SchemaChange {
                target,
                change: Change::TightenedConfidentiality
            }]
        );
        assert_eq!(report.changes[0].row_work(), RowWork::NoRowRewrite);
        let report = compare(&b, &c, &lock, &lock).unwrap();
        assert_eq!(
            report.changes,
            [SchemaChange {
                target,
                change: Change::RaisedIntegrityFloor
            }]
        );
        assert_eq!(
            report.changes[0].row_work(),
            RowWork::RequiresIntegrityVerification
        );
        assert_eq!(
            compare(&b, &a, &lock, &lock),
            Err(LoosenedConfidentiality(target))
        );
        assert_eq!(
            compare(&c, &b, &lock, &lock),
            Err(LoosenedIntegrity(target))
        );
        assert_eq!(compare(&a, &c, &lock, &lock).unwrap().changes.len(), 2);
        let weaker = labeled(
            target,
            policy(
                &["a"],
                IntegrityExpr::Any {
                    terms: vec![evidence("a"), evidence("b")],
                },
            ),
        );
        assert_eq!(
            compare(&a, &weaker, &lock, &lock),
            Err(LoosenedIntegrity(target))
        );
        assert_eq!(
            compare(&a, &plan(), &lock, &lock),
            Err(LoosenedConfidentiality(target))
        );
    }
}

#[test]
fn permanent_sites_partition_into_kept_new_and_unread_retained_state() {
    let mut a = plan();
    let mut b = plan();
    let (keep, remove, add) = (SiteId([1; 32]), SiteId([2; 32]), SiteId([3; 32]));
    for site in [keep, remove] {
        a.interface
            .collection_read_sites
            .insert(site, CollectionRead::Point);
    }
    for site in [keep, add] {
        b.interface
            .collection_read_sites
            .insert(site, CollectionRead::Point);
    }
    let entries = [BASE[0], BASE[1], (4, LockScope::Site, Some("keep"))];
    let old = LockSnapshot::new(
        LINEAGE,
        entries
            .into_iter()
            .chain([(5, LockScope::Site, Some("remove"))]),
        [(4, keep), (5, remove)].into(),
    )
    .unwrap();
    let new = LockSnapshot::new(
        LINEAGE,
        entries.into_iter().chain([
            (5, LockScope::Site, None),
            (6, LockScope::Site, Some("add")),
        ]),
        [(4, keep), (6, add)].into(),
    )
    .unwrap();
    let report = compare(&a, &b, &old, &new).unwrap();
    assert_eq!(report.kept_sites, [keep].into());
    assert_eq!(report.added_sites, [add].into());
    assert_eq!(report.retired_sites, [remove].into());
    assert_eq!(compare(&a, &b, &old, &old), Err(InvalidLock));
}

fn constant(
    plan: &mut ExecutablePlan,
    parameters: Vec<TypeId>,
    result: TypeId,
    kind: FunctionKind,
    result_label: LabelExpr,
) {
    let output = ValueId(parameters.len() as u32);
    let signature = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Signature {
        parameters: parameters.clone(),
        result,
    });
    let value = if result == BOOL {
        Literal::Bool { value: true }
    } else {
        Literal::Int { value: 0 }
    };
    plan.constants.push(Constant::Value { ty: result, value });
    plan.functions.push(Function {
        signature,
        kind,
        locals: vec![],
        effects: Default::default(),
        calls: Default::default(),
        result_label,
        body: Block {
            parameters,
            result: None,
            instructions: vec![Instruction {
                result: Some(result),
                operation: Operation::Constant {
                    constant: ConstantId(0),
                },
            }],
            exit: Exit::Return {
                value: Some(output),
            },
        },
    });
}

fn param(id: u32) -> LabelExpr {
    LabelExpr::Param {
        parameter: ParameterId(id),
    }
}

#[test]
fn type_identity_uses_the_verified_shape_across_separate_type_tables() {
    let a = plan();
    let mut b = plan();
    b.types.swap(0, 1);
    stored(&mut b, &[(F, field(BOOL))]);
    let lock = lock(&[]);
    assert_eq!(
        compare(&a, &b, &lock, &lock).unwrap(),
        UpgradePlan::default()
    );
    stored(&mut b, &[(F, field(INT))]);
    assert_eq!(
        compare(&a, &b, &lock, &lock),
        Err(IncompatibleTypeWithoutMigration(FIELD))
    );
}

/// LANG-96. A field is optional by its flag or by its own type. Both forms store the
/// same values, so a version can change from one to the other.
#[test]
fn a_field_can_state_in_either_way_that_it_is_optional() {
    let lock = lock(&[]);
    let with = |fields: &[(FieldId, FieldType)], value| {
        let mut plan = plan();
        plan.types.push(TypeDef::Optional { value });
        stored(&mut plan, fields);
        plan
    };
    let wrapped = field(TypeId(plan().types.len() as u32));
    let flagged = with(&[(F, optional(INT))], INT);
    let typed = with(&[(F, wrapped.clone())], INT);
    let both = with(&[(F, optional(wrapped.ty))], INT);
    for (a, b) in [
        (&flagged, &typed),
        (&typed, &flagged),
        (&both, &flagged),
        (&flagged, &both),
    ] {
        assert!(compare(a, b, &lock, &lock).is_ok());
    }
    let required = with(&[(F, field(INT))], INT);
    assert!(compare(&required, &typed, &lock, &lock).is_ok());
    let other = with(&[(F, wrapped.clone())], BOOL);
    for (a, b) in [(&typed, &required), (&typed, &other), (&flagged, &other)] {
        assert_eq!(
            compare(a, b, &lock, &lock),
            Err(IncompatibleTypeWithoutMigration(FIELD))
        );
    }
}

/// XSPACE-37. A stored reference says which instance or pattern it names. Each use of it
/// checks the contract, so the next version can declare another one.
#[test]
fn a_stored_reference_can_have_another_contract_in_the_next_version() {
    let interface = InterfaceId(8);
    let instance = RefKind::Instance { interface };
    let pattern = RefKind::PatternRef { interface };
    let with = |kind: &RefKind, output: Option<&str>| {
        let mut plan = plan();
        let outputs = output.map(|output| {
            let field = ContractField {
                name: name(output),
                ty: field(INT),
            };
            (ExportFieldId(9), field)
        });
        let contract = MinimumInterface {
            inputs: Default::default(),
            outputs: outputs.into_iter().collect(),
            queries: Default::default(),
            verbs: Default::default(),
            allow_skip: false,
        };
        plan.interface.requires.insert(interface, contract);
        plan.types.push(TypeDef::Reference { kind: kind.clone() });
        stored(&mut plan, &[(F, field(TypeId(3)))]);
        plan
    };
    let lock = lock(&[]);
    for kind in [&instance, &pattern] {
        for (before, after) in [(None, Some("title")), (Some("title"), Some("text"))] {
            let (before, after) = (with(kind, before), with(kind, after));
            assert_eq!(
                compare(&before, &after, &lock, &lock).unwrap(),
                UpgradePlan::default()
            );
        }
    }
    let (instance, pattern) = (with(&instance, None), with(&pattern, None));
    assert_eq!(
        compare(&instance, &pattern, &lock, &lock),
        Err(IncompatibleTypeWithoutMigration(FIELD))
    );
}

#[test]
fn life_7_rejects_invalid_impure_mistyped_and_under_labeled_functions() {
    let a = plan();
    let mut b = plan();
    stored(&mut b, &[(F, field(BOOL))]);
    let current = verify_plan(&a).unwrap();
    let candidate = verify_plan(&b).unwrap();
    let lock = lock(&[]);
    let check = |module: &ExecutablePlan| {
        let mut input = UpgradeCheckInput::new(
            &current,
            &candidate,
            LockUpgradeInput {
                current: &lock,
                candidate: &lock,
            },
        );
        let dest = FieldUse {
            relation: R,
            field: F,
        };
        input.migrations.insert(
            dest.clone(),
            MigrationFunction {
                module,
                function: FunctionId(0),
                inputs: vec![dest],
            },
        );
        verify_upgrade(&input)
    };
    let mut valid = plan();
    constant(&mut valid, vec![INT], BOOL, FunctionKind::Pure, param(0));
    let report = check(&valid).unwrap();
    assert_eq!(
        report.changes,
        [SchemaChange {
            target: FIELD,
            change: Change::Transform
        }]
    );
    assert_eq!(
        report.changes[0].row_work(),
        RowWork::RequiresTransformingMigration
    );
    let invalid = Err(InvalidMigrationFunction(FIELD));
    let mut bad = valid.clone();
    bad.functions[0].body.exit = Exit::Return {
        value: Some(ValueId(9)),
    };
    assert_eq!(check(&bad), invalid);
    let mut bad = valid.clone();
    bad.functions[0].kind = FunctionKind::Handler;
    assert_eq!(check(&bad), invalid);
    let mut bad = plan();
    constant(&mut bad, vec![BOOL], BOOL, FunctionKind::Pure, param(0));
    assert_eq!(check(&bad), invalid);
    let mut bad = plan();
    constant(&mut bad, vec![INT], INT, FunctionKind::Pure, param(0));
    assert_eq!(check(&bad), invalid);
    let mut bad = valid.clone();
    bad.functions[0].result_label = LabelExpr::Join { terms: vec![] };
    verify_plan(&bad).unwrap();
    assert_eq!(check(&bad), invalid);
    let mut bad = valid.clone();
    bad.policies.insert(P, policy(&[], evidence("invented")));
    bad.functions[0].result_label = LabelExpr::Join {
        terms: vec![param(0), LabelExpr::Declared { policy: P }],
    };
    assert_eq!(check(&bad), invalid);
    let mut bad = valid;
    bad.labels.insert(
        LabelTarget::FunctionResult {
            function: FunctionId(0),
        },
        LabelExpr::Dynamic,
    );
    assert_eq!(check(&bad), invalid);
}

#[test]
fn split_and_merge_mappings_require_every_input_in_each_result_join() {
    let mut a = plan();
    stored(&mut a, &[(F, field(INT)), (G, field(INT))]);
    let mut b = plan();
    stored(&mut b, &[(F, field(BOOL)), (G, field(BOOL))]);
    let lock = lock(&[(3, LockScope::Fields(R), Some("g"))]);
    let current = verify_plan(&a).unwrap();
    let candidate = verify_plan(&b).unwrap();
    let check = |module: &ExecutablePlan| {
        let mut input = UpgradeCheckInput::new(
            &current,
            &candidate,
            LockUpgradeInput {
                current: &lock,
                candidate: &lock,
            },
        );
        let sources = [F, G].map(|field| FieldUse { relation: R, field });
        for dest in &sources {
            input.migrations.insert(
                dest.clone(),
                MigrationFunction {
                    module,
                    function: FunctionId(0),
                    inputs: sources.to_vec(),
                },
            );
        }
        verify_upgrade(&input)
    };
    let mut module = plan();
    constant(
        &mut module,
        vec![INT, INT],
        BOOL,
        FunctionKind::Pure,
        param(0),
    );
    verify_plan(&module).unwrap();
    assert_eq!(check(&module), Err(InvalidMigrationFunction(FIELD)));
    module.functions[0].result_label = LabelExpr::Join {
        terms: vec![param(0), param(1)],
    };
    let report = check(&module).unwrap();
    assert_eq!(report.changes.len(), 2);
    assert!(report.changes.iter().all(|c| c.change == Change::Transform));
}

fn name(s: &str) -> ExportName {
    ExportName {
        current: s.into(),
        former: Default::default(),
    }
}

fn work() -> WorkCounts {
    WorkCounts {
        rows_returned: false,
        changes_since_read: false,
        relations_scanned: Default::default(),
        reference_hops: 0,
        other_spaces: 0,
        first_result_round_trips: 0,
    }
}

fn provider(args: &[(FieldId, FieldType)], result: TypeId) -> ExecutablePlan {
    let mut p = plan();
    stored(&mut p, &[(F, field(INT)), (G, field(BOOL))]);
    let row = TypeId(3);
    p.types.push(TypeDef::Row {
        fields: args.iter().cloned().collect(),
    });
    constant(
        &mut p,
        vec![row],
        result,
        FunctionKind::Handler,
        LabelExpr::Dynamic,
    );
    p.handlers.insert(
        HANDLER,
        HandlerDef {
            function: FunctionId(0),
            argument_row_type: row,
            result,
            state: Default::default(),
            exported_verb: Some(VERB),
            bound: false,
            effects: Default::default(),
        },
    );
    p.interface.verbs.insert(
        VERB,
        ExportVerb {
            name: name("set"),
            handler: HANDLER,
            argument_row_type: row,
            result,
            effects: Default::default(),
            caller_requirements: None,
            work: work(),
        },
    );
    let node = NodeId(0);
    p.queries.insert(
        QUERY,
        QueryDef {
            parameters: vec![],
            nodes: vec![QueryNode {
                row_type: ROW,
                operator: Operator::Scan { relation: R },
            }],
            output: QueryEdge {
                node,
                row_type: ROW,
            },
            viewer_dependent: false,
            inputs: [ViewInput::Relation { relation: R }].into(),
            identity: ElementIdentity::Input { from: node },
            row_set_mode: RowSetMode::Strict,
            evaluation: Evaluation::Incremental,
            guards: vec![],
        },
    );
    p.views.insert(
        VIEW,
        ViewDef {
            query: QUERY,
            row_type: ROW,
            demand: Demand::Cold,
            inputs: p.queries[&QUERY].inputs.clone(),
            kept: None,
            template: None,
            label: LabelExpr::Dynamic,
        },
    );
    p.interface.outputs.insert(
        VIEW,
        ExportOutput {
            name: name("rows"),
            row_type: ROW,
            fields: [(
                ExportFieldId(10),
                ExportField {
                    name: name("column"),
                    field: F,
                    ty: field(INT),
                },
            )]
            .into(),
            label: LabelExpr::Dynamic,
        },
    );
    p.interface.queries.insert(
        ExportQueryId(8),
        ExportQuery {
            name: name("list"),
            query: QUERY,
            parameters: vec![],
            row_type: ROW,
            work: work(),
        },
    );
    p
}

fn texts(names: &[&str]) -> Vec<Text> {
    names.iter().map(|&name| name.into()).collect()
}

/// A plan whose verb has these arguments. Only `amount` is optional.
fn naming(names: &[&str]) -> ExecutablePlan {
    let row = (0..).zip(names).map(|(id, &name)| {
        let ty = FieldType {
            optional: name == "amount",
            ..field(INT)
        };
        (FieldId(id), ty)
    });
    let mut plan = provider(&row.collect::<Vec<_>>(), INT);
    plan.interface.verb_arguments = [(VERB, texts(names))].into_iter().collect();
    plan
}

/// The same rules hold for a verb that the plan exports and for one that it
/// calls.
#[test]
fn a_plan_states_one_name_for_each_argument_of_a_verb() {
    let interface = InterfaceId(14);
    let calling = || {
        let mut plan = naming(&["from", "to"]);
        let verb = ContractVerb {
            name: name("set"),
            argument_row_type: TypeId(3),
            result: INT,
            caller_requirements: None,
        };
        let contract = MinimumInterface {
            inputs: Default::default(),
            outputs: Default::default(),
            queries: Default::default(),
            verbs: [(VERB, verb)].into(),
            allow_skip: false,
        };
        plan.interface.requires = [(interface, contract)].into();
        plan
    };
    let checked = |plan: ExecutablePlan| verify_plan(&plan).map(drop);
    let exported = |verb: VerbId, names: &[&str]| {
        let mut plan = naming(&["from", "to"]);
        plan.interface.verb_arguments = [(verb, texts(names))].into_iter().collect();
        checked(plan)
    };
    let called = |verb: VerbId, names: &[&str]| {
        let mut plan = calling();
        let verbs = [(verb, texts(names))].into_iter().collect();
        plan.interface.member_arguments = [(interface, verbs)].into_iter().collect();
        checked(plan)
    };
    type Check<'a> = &'a dyn Fn(VerbId, &[&str]) -> Result<(), PlanRejection>;
    let checks: [Check<'_>; 2] = [&exported, &called];
    for check in checks {
        assert_eq!(check(VERB, &["from", "to"]), Ok(()));
        let wrong: [&[&str]; 4] = [&[], &["from"], &["from", "from"], &["from", "to", "by"]];
        for names in wrong {
            let refused = Err(PlanRejection::InvalidBinding);
            assert_eq!(check(VERB, names), refused, "{names:?}");
        }
        let unknown = VerbId(99);
        assert_eq!(
            check(unknown, &["from", "to"]),
            Err(PlanRejection::UnknownVerb(unknown))
        );
    }
    let mut empty = calling();
    empty.interface.member_arguments = [(interface, Default::default())].into_iter().collect();
    assert_eq!(checked(empty), Err(PlanRejection::InvalidBinding));
    // The names stand for the numbers from zero.
    let mut other = provider(&[(F, field(INT))], INT);
    other.interface.verb_arguments = [(VERB, texts(&["from"]))].into_iter().collect();
    assert_eq!(checked(other), Err(PlanRejection::InvalidBinding));
}

/// XSPACE-37, XSPACE-38. A connection that fits only by the numbers and types
/// stays, and its calls do not go through.
#[test]
fn a_call_finds_the_arguments_of_its_verb_by_name() {
    let caller = naming(&["from", "to"]);
    let old = verify_plan(&caller).unwrap();
    let sent = Arguments::exported(&caller, VERB).unwrap();
    for (names, slots) in [
        (vec!["from", "to"], [Some(0), Some(1)]),
        (vec!["amount", "from", "to"], [Some(1), Some(2)]),
        (vec!["receiver", "sender"], [None, None]),
        (vec!["from", "receiver"], [Some(0), None]),
    ] {
        let fits = !slots.contains(&None);
        let called = naming(&names);
        let next = verify_plan(&called).unwrap();
        let received = Arguments::received(&called, HANDLER).unwrap();
        let found = [0, 1].map(|id| Some(sent.slot(FieldId(id), &received)?.0));
        assert_eq!(found, slots, "{names:?}");
        assert_eq!(
            accepts_arguments(&old, sent, &next, received),
            fits,
            "{names:?}"
        );
        assert!(keeps_arguments(&old, sent, &next, received), "{names:?}");
    }

    // A plan of an earlier compiler states no names, so the numbers decide.
    let mut unnamed = naming(&["receiver", "sender"]);
    unnamed.interface.verb_arguments = Default::default();
    let next = verify_plan(&unnamed).unwrap();
    let received = Arguments::received(&unnamed, HANDLER).unwrap();
    assert_eq!(sent.slot(FieldId(1), &received), Some(FieldId(1)));
    assert!(accepts_arguments(&old, sent, &next, received));
    assert!(Arguments::received(&unnamed, HandlerId(99)).is_none());
    let number = Arguments::unnamed(INT);
    assert!(!accepts_arguments(&old, sent, &next, number));
}

#[test]
fn installed_verbs_preserve_sender_admission_and_reject_unknown_handlers() {
    let mut plan = provider(&[(F, field(INT))], INT);
    let writer_hash = executable_hash(&plan).unwrap();
    plan.interface.sender_handlers.insert(HANDLER);
    let bytes = encode_executable(&plan).unwrap();
    let installed = InstalledPlan::install(&bytes, executable_hash(&plan).unwrap()).unwrap();
    let verified = installed.verified();
    let interface = &verified.interface;
    assert!(
        interface
            .sender_handlers
            .contains(&interface.verbs[&VERB].handler)
    );
    assert!(InstalledPlan::install(&bytes, writer_hash).is_err());
    plan.interface.sender_handlers.insert(HandlerId(99));
    assert_eq!(
        verify_plan(&plan).unwrap_err(),
        commonfabric_core_verify::PlanRejection::UnknownHandler(HandlerId(99))
    );
}

#[test]
fn bindings_follow_export_ids_and_allow_optional_inputs_and_additive_columns() {
    let a = provider(&[(F, field(INT))], INT);
    let current = verify_plan(&a).unwrap();
    let lock = lock(&[
        (3, LockScope::Fields(R), Some("g")),
        (5, LockScope::Export, Some("set")),
        (6, LockScope::View, Some("rows")),
        (7, LockScope::Handler, Some("handler")),
        (8, LockScope::Export, Some("list")),
    ]);
    let contracts = [ConsumerContract {
        consumer: CONSUMER,
        bound: &current,
        verbs: [VERB].into(),
        views: [(VIEW, [ExportFieldId(10)].into())].into(),
        read: Default::default(),
        queries: [(ExportQueryId(8), [F].into())].into(),
    }];
    let check = |p: &ExecutablePlan, together: bool| {
        let candidate = verify_plan(p).unwrap();
        let mut input = UpgradeCheckInput::new(
            &current,
            &candidate,
            LockUpgradeInput {
                current: &lock,
                candidate: &lock,
            },
        );
        input.consumers = &contracts;
        if together {
            input.upgraded_consumers.insert(CONSUMER);
        }
        verify_upgrade(&input)
    };
    let mut additive = provider(
        &[
            (F, field(INT)),
            (
                G,
                FieldType {
                    optional: true,
                    ..field(BOOL)
                },
            ),
        ],
        INT,
    );
    let output = additive.interface.outputs.get_mut(&VIEW).unwrap();
    output.name = name("renamed");
    output.fields.insert(
        ExportFieldId(11),
        ExportField {
            name: name("extra"),
            field: G,
            ty: field(BOOL),
        },
    );
    assert_eq!(check(&additive, false), Ok(UpgradePlan::default()));
    let broken = Err(ConsumerContractBroken(CONSUMER));
    let mut sender = a.clone();
    sender.interface.sender_handlers.insert(HANDLER);
    assert_eq!(check(&sender, false), broken);
    assert!(check(&sender, true).is_ok());
    let open = verify_plan(&sender).unwrap();
    let bound = ConsumerContract {
        consumer: CONSUMER,
        bound: &open,
        verbs: [VERB].into(),
        views: Default::default(),
        read: Default::default(),
        queries: Default::default(),
    };
    assert!(bound.accepts(&open));
    assert!(!bound.accepts(&current));
    for b in [
        provider(&[], INT),
        provider(&[(F, field(BOOL))], INT),
        provider(&[(F, field(INT)), (G, field(BOOL))], INT),
        provider(&[(F, field(INT))], BOOL),
    ] {
        assert_eq!(check(&b, false), broken);
        assert!(check(&b, true).is_ok());
    }
    // The consumer reads the column as one that always has a value. A field
    // that becomes optional is an upgrade for the provider alone.
    let mut b = a.clone();
    let optional = FieldType {
        optional: true,
        ..field(INT)
    };
    stored(&mut b, &[(F, optional.clone()), (G, field(BOOL))]);
    let output = b.interface.outputs.get_mut(&VIEW).unwrap();
    output.fields.get_mut(&ExportFieldId(10)).unwrap().ty = optional;
    assert_eq!(check(&b, false), broken);
    assert!(check(&b, true).is_ok());
    let mut b = a.clone();
    b.interface.outputs.clear();
    assert_eq!(check(&b, false), broken);
    let mut b = a.clone();
    b.interface.queries.clear();
    assert_eq!(check(&b, false), broken);
    let mut b = a.clone();
    b.interface.verbs.clear();
    b.handlers.get_mut(&HANDLER).unwrap().exported_verb = None;
    assert_eq!(check(&b, false), broken);
    let mut b = a.clone();
    b.interface.outputs.get_mut(&VIEW).unwrap().fields.clear();
    assert_eq!(check(&b, false), broken);
    let mut b = a.clone();
    b.interface.outputs.get_mut(&VIEW).unwrap().fields.insert(
        ExportFieldId(10),
        ExportField {
            name: name("column"),
            field: G,
            ty: field(BOOL),
        },
    );
    assert_eq!(check(&b, false), broken);
    let mut b = a.clone();
    b.queries
        .get_mut(&QUERY)
        .unwrap()
        .parameters
        .push(Parameter {
            id: ParameterId(0),
            ty: INT,
            source: ParameterSource::Caller,
        });
    b.interface
        .queries
        .get_mut(&ExportQueryId(8))
        .unwrap()
        .parameters = b.queries[&QUERY].parameters.clone();
    assert_eq!(check(&b, false), broken);
}

#[test]
fn a_distinct_list_keeps_the_site_and_type_of_its_key_when_the_function_moves() {
    let distinct = |result, key: FunctionId, site| {
        let mut p = plan();
        constant(
            &mut p,
            vec![ROW],
            result,
            FunctionKind::Pure,
            LabelExpr::Dynamic,
        );
        if key == FunctionId(1) {
            p.functions.push(p.functions[0].clone());
        }
        let edge = |n| QueryEdge {
            node: NodeId(n),
            row_type: ROW,
        };
        p.queries.insert(
            QUERY,
            QueryDef {
                parameters: vec![],
                nodes: vec![
                    QueryNode {
                        row_type: ROW,
                        operator: Operator::Scan { relation: R },
                    },
                    QueryNode {
                        row_type: ROW,
                        operator: Operator::Distinct {
                            from: edge(0),
                            key,
                            site,
                        },
                    },
                ],
                output: edge(1),
                viewer_dependent: false,
                inputs: [ViewInput::Relation { relation: R }].into(),
                identity: ElementIdentity::Distinct { key, site },
                row_set_mode: RowSetMode::Strict,
                evaluation: Evaluation::Recompute,
                guards: vec![],
            },
        );
        p
    };
    let site = SiteId([1; 32]);
    let old = distinct(INT, FunctionId(0), site);
    let old = verify_plan(&old).unwrap();
    let fits = |p: ExecutablePlan| {
        let new = verify_plan(&p).unwrap();
        query_fits(&old, QUERY, &new, QUERY, &[F].into())
    };
    assert!(fits(distinct(INT, FunctionId(1), site)));
    assert!(!fits(distinct(BOOL, FunctionId(0), site)));
    assert!(!fits(distinct(INT, FunctionId(0), SiteId([2; 32]))));
}

#[test]
fn a_point_read_keeps_the_identity_of_its_row_when_the_node_moves() {
    let reference = QueryArgument::Parameter { id: ParameterId(0) };
    for operator in [
        Operator::PointRead {
            relation: R,
            reference: reference.clone(),
        },
        Operator::CollectionPointRead {
            collection: CollectionSource::Relation { relation: R },
            reference,
        },
    ] {
        let mut p = plan();
        p.types.push(TypeDef::Reference {
            kind: RefKind::RowRef { row_type: ROW },
        });
        let later = QueryId(9);
        let mut nodes = vec![];
        for id in [QUERY, later] {
            let node = NodeId(nodes.len() as u32);
            nodes.push(QueryNode {
                row_type: ROW,
                operator: operator.clone(),
            });
            p.queries.insert(
                id,
                QueryDef {
                    parameters: vec![Parameter {
                        id: ParameterId(0),
                        ty: TypeId(3),
                        source: ParameterSource::Caller,
                    }],
                    nodes: nodes.clone(),
                    output: QueryEdge {
                        node,
                        row_type: ROW,
                    },
                    viewer_dependent: false,
                    inputs: [ViewInput::Relation { relation: R }].into(),
                    identity: ElementIdentity::Input { from: node },
                    row_set_mode: RowSetMode::Strict,
                    evaluation: Evaluation::Recompute,
                    guards: vec![],
                },
            );
        }
        let verified = verify_plan(&p).unwrap();
        assert!(query_fits(&verified, QUERY, &verified, later, &[F].into()));
    }
}

#[test]
fn a_split_populates_a_new_relation_only_through_checked_destination_mappings() {
    let a = plan();
    let mut b = plan();
    let other = RelationId(9);
    let mut second = plan();
    stored(&mut second, &[(G, field(BOOL))]);
    let mut relation = second.relations.remove(&R).unwrap();
    relation.row_type = TypeId(3);
    b.types.push(second.types[2].clone());
    b.relations.insert(other, relation);
    let before = lock(&[]);
    let after = lock(&[
        (9, LockScope::Relation, Some("other")),
        (3, LockScope::Fields(other), Some("flag")),
    ]);
    let current = verify_plan(&a).unwrap();
    let candidate = verify_plan(&b).unwrap();
    let mut input = UpgradeCheckInput::new(
        &current,
        &candidate,
        LockUpgradeInput {
            current: &before,
            candidate: &after,
        },
    );
    let mut module = plan();
    constant(&mut module, vec![INT], BOOL, FunctionKind::Pure, param(0));
    let destination = FieldUse {
        relation: other,
        field: G,
    };
    input.migrations.insert(
        destination.clone(),
        MigrationFunction {
            module: &module,
            function: FunctionId(0),
            inputs: vec![FieldUse {
                relation: R,
                field: F,
            }],
        },
    );
    assert_eq!(
        verify_upgrade(&input).unwrap().changes,
        [
            SchemaChange {
                target: Target::Relation(other),
                change: Change::AddedRelation
            },
            SchemaChange {
                target: Target::Field(other, G),
                change: Change::Transform
            },
        ]
    );
    input.migrations.get_mut(&destination).unwrap().inputs[0].field = G;
    assert_eq!(
        verify_upgrade(&input),
        Err(InvalidMigrationFunction(Target::Field(other, G)))
    );
}

#[test]
fn a_field_type_integrity_requirement_needs_verification_without_a_type_conversion() {
    let a = plan();
    let mut b = plan();
    b.policies.insert(P, policy(&[], evidence("writer")));
    stored(
        &mut b,
        &[(
            F,
            FieldType {
                requires_integrity: Some(P),
                ..field(INT)
            },
        )],
    );
    let lock = lock(&[(4, LockScope::Policy, Some("writer"))]);
    let report = compare(&a, &b, &lock, &lock).unwrap();
    assert_eq!(
        report.changes,
        [SchemaChange {
            target: FIELD,
            change: Change::RaisedIntegrityFloor
        }]
    );
    assert_eq!(compare(&b, &a, &lock, &lock), Err(LoosenedIntegrity(FIELD)));
}

/// Judges a save where `recompiled` is what this compiler makes of the source
/// of `installed`.
fn judge(
    installed: &ExecutablePlan,
    recompiled: &ExecutablePlan,
    candidate: &ExecutablePlan,
) -> Result<UpgradePlan, UpgradeRejection> {
    let lock = lock(&[
        (4, LockScope::Policy, Some("floor")),
        (5, LockScope::Policy, Some("ceiling")),
    ]);
    let current = verify_plan(installed).unwrap();
    let recompiled = verify_plan(recompiled).unwrap();
    let candidate = verify_plan(candidate).unwrap();
    let mut input = UpgradeCheckInput::new(
        &current,
        &candidate,
        LockUpgradeInput {
            current: &lock,
            candidate: &lock,
        },
    );
    input.labels = LabelBasis::Recompiled(&recompiled);
    verify_upgrade(&input)
}

const TARGETS: [Target; 3] = [FIELD, Target::Relation(R), Target::Existence(R)];

fn both(users: &[&str]) -> IntegrityExpr {
    IntegrityExpr::All {
        terms: users.iter().map(|user| evidence(user)).collect(),
    }
}

#[test]
fn a_label_that_only_the_compiler_loosens_is_accepted_and_named_in_the_report() {
    for target in TARGETS {
        let strict = labeled(target, policy(&["a"], both(&["a", "b"])));
        for (loose, change) in [
            (
                labeled(target, policy(&["a", "b"], both(&["a", "b"]))),
                Change::LoosenedConfidentiality,
            ),
            (
                labeled(target, policy(&["a"], evidence("a"))),
                Change::LoosenedIntegrity,
            ),
        ] {
            assert!(judge(&strict, &strict, &loose).is_err());
            let report = judge(&strict, &loose, &loose).unwrap();
            let expected = [SchemaChange { target, change }];
            assert_eq!(report.changes, expected);
            assert_eq!(report.by_runtime, expected);
            assert_eq!(expected[0].row_work(), RowWork::NoRowRewrite);
            assert_eq!(label_difference(&strict, &loose), LabelDifference::Looser);
            assert_eq!(label_difference(&loose, &strict), LabelDifference::Stricter);
        }
        assert_eq!(label_difference(&strict, &strict), LabelDifference::None);
    }
}

#[test]
fn a_label_that_the_source_loosens_is_refused_whatever_the_compiler_did() {
    for target in TARGETS {
        let readers = |users: &[&str]| labeled(target, policy(users, evidence("a")));
        let refused = Err(LoosenedConfidentiality(target));
        // The compiler left the label alone, loosened it, and tightened it.
        for (installed, recompiled) in [
            (&["a"][..], &["a"][..]),
            (&["a"], &["a", "b"]),
            (&["a", "b"], &["a"]),
        ] {
            assert_eq!(
                judge(
                    &readers(installed),
                    &readers(recompiled),
                    &readers(&["a", "b", "c"])
                ),
                refused
            );
        }
    }
}

#[test]
fn undoing_what_the_compiler_tightened_is_no_loosening() {
    for target in TARGETS {
        let wide = labeled(target, policy(&["a", "b"], evidence("a")));
        let narrow = labeled(target, policy(&["a"], evidence("a")));
        assert!(judge(&wide, &narrow, &wide).unwrap().changes.is_empty());

        // The tighter label holds for existing rows, although none is rewritten.
        let report = judge(&wide, &narrow, &narrow).unwrap();
        assert_eq!(report.by_runtime, report.changes);
        assert_eq!(report.changes[0].row_work(), RowWork::NoRowRewrite);
    }
}

/// Such a rule admits each person who reads a row that a space shares. Rows of
/// one person have no other reader.
#[test]
fn a_new_rule_that_names_the_person_who_reads_is_reported_for_shared_rows() {
    let whoever_reads = PolicyAtom {
        parameters: vec![AtomParameter::Context {
            value: ContextValue::Principal,
        }],
        ..atom("a")
    };
    let open_to_reader = |old: &ExecutablePlan, new: &ExecutablePlan| {
        let report = judge(old, new, new).unwrap();
        assert_eq!(report.changes.len(), usize::from(old != new));
        report.open_to_reader
    };
    for target in TARGETS {
        let none = labeled(target, policy(&[], evidence("a")));
        let named = labeled(target, policy(&["a"], evidence("a")));
        let with_readers = |alternatives: Vec<PolicyAtom>| {
            let mut plan = named.clone();
            let rule = plan.policies.get_mut(&P).unwrap();
            rule.confidentiality.clauses = [PolicyClause {
                alternatives: alternatives.into_iter().collect(),
            }]
            .into_iter()
            .collect();
            plan
        };
        let open = with_readers(vec![whoever_reads.clone()]);
        let wider = with_readers(vec![whoever_reads.clone(), atom("a")]);
        assert_eq!(open_to_reader(&none, &wider), [target]);
        assert_eq!(open_to_reader(&wider, &open), []);
        assert_eq!(open_to_reader(&none, &open), [target]);
        assert_eq!(open_to_reader(&none, &named), []);
        assert_eq!(open_to_reader(&open, &open), []);
        let personal = |plan: &ExecutablePlan| {
            let mut plan = plan.clone();
            plan.relations.get_mut(&R).unwrap().scope = Scope::PerUser;
            plan
        };
        assert_eq!(open_to_reader(&personal(&none), &personal(&open)), []);
    }
}

#[test]
fn the_report_keeps_the_changes_of_the_source_apart_from_those_of_the_compiler() {
    let installed = labeled(FIELD, policy(&["a"], evidence("a")));
    let recompiled = labeled(FIELD, policy(&["a", "b"], evidence("a")));
    let candidate = labeled(FIELD, policy(&["a", "b"], both(&["a", "b"])));
    let report = judge(&installed, &recompiled, &candidate).unwrap();
    let change = |change| SchemaChange {
        target: FIELD,
        change,
    };
    assert_eq!(
        report.changes,
        [
            change(Change::LoosenedConfidentiality),
            change(Change::RaisedIntegrityFloor)
        ]
    );
    assert_eq!(report.by_runtime, [change(Change::LoosenedConfidentiality)]);
}

#[test]
fn a_relation_and_its_fields_are_judged_against_one_plan() {
    let relation = Target::Relation(R);
    let author = policy(&["a"], IntegrityExpr::None);
    let on_field = labeled(FIELD, author.clone());
    let on_relation = labeled(relation, author);

    // The compiler moved the label from the field to its relation.
    judge(&on_field, &on_relation, &on_relation).unwrap();
    // The source then removed it. The field alone passes against the
    // recompiled plan, and the relation alone against the installed one.
    assert_eq!(
        judge(&on_field, &on_relation, &plan()),
        Err(LoosenedConfidentiality(relation))
    );
}

#[test]
fn readers_and_writers_are_judged_against_one_plan() {
    let slot = |private: bool, limited: bool| {
        let mut plan = plan();
        if private {
            plan.policies.insert(P, policy(&["a"], IntegrityExpr::None));
        }
        let ceiling = PolicyId(5);
        if limited {
            plan.policies.insert(ceiling, policy(&[], evidence("a")));
        }
        let relation = plan.relations.get_mut(&R).unwrap();
        let slot = relation.fields.get_mut(&F).unwrap();
        slot.floor = private.then_some(P);
        slot.write_ceiling = limited.then_some(ceiling);
        plan
    };
    // The compiler replaced one restriction by the other, and the source then
    // removed the new one. Each plan alone lacks one of them.
    let (private, limited, open) = (slot(true, false), slot(false, true), slot(false, false));
    for (installed, recompiled, refusal) in [
        (&private, &limited, LoosenedIntegrity(FIELD)),
        (&limited, &private, LoosenedConfidentiality(FIELD)),
    ] {
        judge(installed, recompiled, recompiled).unwrap();
        assert_eq!(judge(installed, recompiled, &open), Err(refusal));
    }
}

#[test]
fn a_field_that_the_recompiled_plan_lacks_is_judged_against_the_installed_plan() {
    let strict = labeled(FIELD, policy(&["a"], evidence("a")));
    let loose = labeled(FIELD, policy(&["a", "b"], evidence("a")));
    let mut without = plan();
    stored(&mut without, &[]);
    assert_eq!(
        judge(&strict, &without, &loose),
        Err(LoosenedConfidentiality(FIELD))
    );
}
