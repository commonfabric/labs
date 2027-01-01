//! File-backed LIFE-63 through LIFE-72 administration contract tests.

#![cfg(all(feature = "server", not(target_arch = "wasm32")))]
#![forbid(unsafe_code)]

use commonfabric_core_exec::space_instance::*;
use commonfabric_core_ir::{bundle::content_hash, plan::*};
use commonfabric_core_kernel::{
    Clearance, make_principal,
    trusted::{Evidence as TemplateEvidence, SessionCrypto, Values},
};
use commonfabric_core_store::{
    binding::{Row, SourceFiles, SourcePlan, Store, thread_io},
    history,
    instances::{Binding, Instance, Labeled, Link, Source},
    log::{EventOutcome, LoggedArgument, RefusalReason},
    schema::{
        Index, RelationKey, Value,
        outcome::{Disposition, ReasonClass},
    },
    sequencer::{
        BatchLimits, BatchOptions, EventOverlay, OutboxEntry, OverlayView, QueuedEvent, Sequencer,
    },
    space::writer_audit::WriterChanges,
};
use commonfabric_core_verify::{
    BOOTSTRAP_EXECUTION_PROFILE,
    upgrade::{Change, LockScope, LockSnapshot, UpgradeRejection},
    verify_plan,
};
use std::{collections::BTreeMap, fs, path::PathBuf};

const OWNER: PrincipalId = PrincipalId([1; 32]);
const WRITER: PrincipalId = PrincipalId([2; 32]);
const OTHER: PrincipalId = PrincipalId([3; 32]);
const READER: PrincipalId = PrincipalId([4; 32]);
const LINEAGE: LineageId = LineageId([5; 32]);
const R: RelationId = RelationId(1);
const F: FieldId = FieldId(2);
const INPUT: InputId = InputId(4);
const INT: TypeId = TypeId(0);
const BOOL: TypeId = TypeId(1);
const ROW: TypeId = TypeId(2);
const REL: RelationKey = RelationKey {
    lineage: LINEAGE,
    relation: R,
};

struct Fixture(PathBuf);

impl Fixture {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "space-admin-{}-{}-{name}",
            std::process::id(),
            std::thread::current().name().unwrap()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn store(&self) -> Store {
        Store::open(self.0.join("space")).unwrap()
    }
    fn open(&self) -> SpaceInstance {
        SpaceInstance::open(self.store(), false).unwrap()
    }
    fn create(&self) -> SpaceInstance {
        SpaceInstance::create(
            self.store(),
            Genesis {
                space_id: [9; 32],
                first_owner: OWNER,
                root_lineage: Some(LINEAGE),
                created_at_ms: 1,
            },
            false,
        )
        .unwrap()
    }
    fn bytes(&self) -> BTreeMap<PathBuf, [u8; 32]> {
        fs::read_dir(&self.0)
            .unwrap()
            .map(|file| file.unwrap().path())
            // SQLite updates reader marks in shared memory during a read.
            .filter(|path| path.file_name().unwrap() != "space-shm")
            .map(|path| {
                let bytes = fs::read(&path).unwrap();
                (path, content_hash(&bytes))
            })
            .collect()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

// The test verifier distinguishes every key and payload byte. Production
// signature verification belongs to the authenticated host.
struct Crypto;

fn signature(key: &[u8; 32], bytes: &[u8]) -> Vec<u8> {
    content_hash(&[key.as_slice(), bytes].concat()).to_vec()
}

impl SessionCrypto for Crypto {
    fn verify_principal(&self, key: &[u8; 32], _: &[u8], bytes: &[u8], sig: &[u8]) -> bool {
        signature(key, bytes) == sig
    }

    fn decode(&self, _: &str) -> Option<TemplateEvidence> {
        panic!("Unexpected template")
    }

    fn disclosure_digest(&self, _: &Values) -> String {
        panic!("Unexpected template")
    }
}

fn session(principal: PrincipalId) -> Session {
    Session {
        principal,
        session_signing_key: [principal.0[0] + 10; 32],
        acts_for: false,
    }
}

fn signed(review: Review, actor: PrincipalId) -> SignedReview {
    SignedReview {
        review,
        key: vec![],
        signature: signature(
            &session(actor).session_signing_key,
            &commonfabric_core_identity::cose::to_be_signed(&space_review_signing_bytes(&review)),
        ),
    }
}

fn review(
    space: &mut SpaceInstance,
    actor: PrincipalId,
    verb: SpaceVerbId,
    args_digest: [u8; 32],
) -> Review {
    let space_id = space.space_id();
    let issued = space
        .reviews()
        .issue_nonce(space_id, verb, actor, false, 100, 20)
        .unwrap();
    assert_eq!(issued.expires_at_ms, 120);
    Review {
        space_id,
        verb_id: verb,
        args_digest,
        nonce: issued.nonce,
        gesture_time_ms: 101,
        surface: ReviewSurface::Terminal,
    }
}

fn field(ty: TypeId) -> FieldType {
    FieldType {
        ty,
        optional: false,
        requires_integrity: None,
    }
}

fn stored(plan: &mut ExecutablePlan, fields: &[(FieldId, FieldType)]) {
    let types: PlanTable<_, _> = fields.iter().cloned().collect();
    plan.types[2] = TypeDef::Row {
        fields: types.clone(),
    };
    plan.relations.insert(
        R,
        RelationDef {
            row_type: ROW,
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

fn grant(space: &mut SpaceInstance, principal: PrincipalId, role: Role) {
    let verb = SpaceVerb::Grant(Subject::Principal(principal), role);
    let evidence = signed(review(space, OWNER, verb.id(), verb.args_digest()), OWNER);
    let outcome = space
        .invoke(
            &Crypto,
            session(OWNER),
            &principal.0,
            verb,
            Some(&evidence),
            110,
        )
        .unwrap();
    assert!(matches!(outcome.disposition, Disposition::Committed { .. }));
}

fn handler(n: i64) -> ExecutablePlan {
    let mut p = plan();
    constant(
        &mut p,
        vec![ROW],
        INT,
        FunctionKind::Handler,
        LabelExpr::Dynamic,
    );
    p.constants[0] = Constant::Value {
        ty: INT,
        value: Literal::Int { value: n },
    };
    p.handlers.insert(
        HandlerId(7),
        HandlerDef {
            function: FunctionId(0),
            argument_row_type: ROW,
            result: INT,
            state: Default::default(),
            exported_verb: None,
            bound: false,
            effects: Default::default(),
        },
    );
    p
}

fn extended(optional: bool) -> ExecutablePlan {
    let mut p = plan();
    stored(
        &mut p,
        &[
            (F, field(INT)),
            (
                FieldId(3),
                FieldType {
                    optional,
                    ..field(BOOL)
                },
            ),
        ],
    );
    p
}

fn lock(lineage: LineageId) -> LockSnapshot<'static> {
    lock_with_fields(lineage, Some("amount"), Some("ready"))
}

fn lock_with_fields(
    lineage: LineageId,
    amount: Option<&'static str>,
    ready: Option<&'static str>,
) -> LockSnapshot<'static> {
    LockSnapshot::new(
        lineage,
        [
            (1, LockScope::Relation, Some("rows")),
            (2, LockScope::Fields(R), amount),
            (3, LockScope::Fields(R), ready),
            (6, LockScope::Fields(R), Some("extra")),
            (7, LockScope::Handler, Some("edit")),
            (8, LockScope::Handler, Some("other")),
            (9, LockScope::Policy, Some("writers")),
        ],
        BTreeMap::new(),
    )
    .unwrap()
}

fn request(event: &[u8], condition: SaveCondition) -> SaveRequest<'_> {
    SaveRequest {
        client_event_id: event,
        condition,
        expected_plan_hash: None,
        check: false,
        branch: None,
        now_ms: 100,
    }
}

fn save(
    space: &mut SpaceInstance,
    actor: Session,
    request: SaveRequest<'_>,
    p: &ExecutablePlan,
    text: &str,
) -> Result<SaveResult, AdminError> {
    save_if_current(space, actor, request, p, text, || true)
}

fn save_if_current(
    space: &mut SpaceInstance,
    actor: Session,
    request: SaveRequest<'_>,
    p: &ExecutablePlan,
    text: &str,
    current: impl FnOnce() -> bool,
) -> Result<SaveResult, AdminError> {
    let lineage = p.header.lineage;
    let amount = p
        .relations
        .get(&R)
        .and_then(|r| r.fields.get(&F))
        .map(|_| "amount");
    let lock = lock_with_fields(lineage, amount, Some("ready"));
    save_with_lock(space, actor, request, p, text, &lock, current)
}

fn save_with_lock(
    space: &mut SpaceInstance,
    actor: Session,
    request: SaveRequest<'_>,
    p: &ExecutablePlan,
    text: &str,
    names: &LockSnapshot<'_>,
    current: impl FnOnce() -> bool,
) -> Result<SaveResult, AdminError> {
    save_with_imports(space, actor, request, p, &[], text, names, current)
}

#[allow(clippy::too_many_arguments)]
fn save_with_imports(
    space: &mut SpaceInstance,
    actor: Session,
    request: SaveRequest<'_>,
    p: &ExecutablePlan,
    imports: &[ExecutablePlan],
    text: &str,
    names: &LockSnapshot<'_>,
    current: impl FnOnce() -> bool,
) -> Result<SaveResult, AdminError> {
    let lineage = p.header.lineage;
    let files = SourceFiles {
        entry: "main.ts".into(),
        modules: [("main.ts".into(), text.as_bytes().to_vec())].into(),
        lock: b"fixed".to_vec(),
    };
    let plans = imports
        .iter()
        .chain([p])
        .map(|plan| SourcePlan {
            plan,
            entry: &files.entry,
            export: "default",
            debug: None,
        })
        .collect::<Vec<_>>();
    let previous = lock(lineage);
    let previous_lock = space
        .lineages(OWNER)
        .unwrap()
        .into_iter()
        .find(|s| s.lineage == lineage)
        .map(|s| (s.bundle_id, &previous));
    space.save_authenticated(actor, request, None, None, current, || {
        Ok(CompiledSave {
            created: Default::default(),
            plans: &plans,
            files: &files,
            compiler_version: if request.client_event_id[0] == 99 {
                "v2"
            } else {
                "v1"
            },
            lock: names,
            previous_lock,
            recompiled: None,
            consumers: &[],
            diagnostics: vec!["compiled".into()],
        })
    })
}

fn install(space: &mut SpaceInstance, id: u8, p: &ExecutablePlan, text: &str) -> Saved {
    let SaveResult::Saved { saved: result, .. } = save(
        space,
        session(OWNER),
        request(&[id; 16], SaveCondition::None),
        p,
        text,
    )
    .unwrap() else {
        panic!()
    };
    result
}

fn refused<T: std::fmt::Debug>(expected: ReasonClass, result: Result<T, AdminError>) {
    assert!(
        matches!(result, Err(AdminError::Refused(class)) if class == expected),
        "{result:?}"
    );
}

fn needs<T: std::fmt::Debug>(role: Role, result: Result<T, AdminError>) {
    refused(ReasonClass::Role(role), result);
}

/// A plan whose one view draws an element with one constant attribute.
fn drawn(attribute: &str) -> ExecutablePlan {
    let mut p = plan();
    stored(&mut p, &[(F, field(BOOL))]);
    let string = TypeId(p.types.len() as u32);
    p.types.push(TypeDef::String);
    let value = ConstantId(p.constants.len() as u32);
    p.constants.push(Constant::Value {
        ty: string,
        value: Literal::String { value: "x".into() },
    });
    let (query, view, template) = (QueryId(1), ViewId(1), TemplateId(1));
    let inputs: PlanKeys<_> = [ViewInput::Relation { relation: R }].into();
    p.queries.insert(
        query,
        QueryDef {
            parameters: vec![],
            nodes: vec![QueryNode {
                row_type: ROW,
                operator: Operator::Scan { relation: R },
            }],
            output: QueryEdge {
                node: NodeId(0),
                row_type: ROW,
            },
            viewer_dependent: false,
            inputs: inputs.clone(),
            identity: ElementIdentity::Input { from: NodeId(0) },
            row_set_mode: RowSetMode::Strict,
            evaluation: Evaluation::Incremental,
            guards: vec![],
        },
    );
    p.views.insert(
        view,
        ViewDef {
            query,
            row_type: ROW,
            demand: Demand::Maintained,
            inputs,
            kept: None,
            template: Some(template),
            label: LabelExpr::Dynamic,
        },
    );
    p.templates.insert(
        template,
        TemplateDef {
            view,
            holes: Default::default(),
            root: TemplateNode::Element {
                tag: "div".into(),
                attributes: [(attribute.into(), Attribute::Constant { value })].into(),
                children: vec![],
                events: Default::default(),
            },
        },
    );
    p
}

#[test]
fn t_client_39_a_save_refuses_an_unlisted_attribute_that_a_stored_plan_may_hold() {
    let fixture = Fixture::new("unlisted-attribute");
    let mut space = fixture.create();
    let refused = drawn("popover");
    commonfabric_core_verify::verify_plan(&refused).unwrap();
    let result = save(
        &mut space,
        session(OWNER),
        request(&[1; 16], SaveCondition::None),
        &refused,
        "popover",
    );
    assert!(
        matches!(result, Err(AdminError::Refused(ReasonClass::Invalid))),
        "{result:?}"
    );
    let listed = drawn("title");
    let names = lock_with_fields(LINEAGE, Some("amount"), Some("ready"));
    let mut import = |id, plan| {
        save_with_imports(
            &mut space,
            session(OWNER),
            request(&[id; 16], SaveCondition::None),
            &listed,
            &[plan],
            "import",
            &names,
            || true,
        )
    };
    let result = import(2, refused);
    assert!(
        matches!(result, Err(AdminError::Refused(ReasonClass::Invalid))),
        "{result:?}"
    );
    import(3, listed.clone()).unwrap();
}

#[test]
fn starting_rows_inherit_the_instance_floor_and_retry_identity() {
    use commonfabric_core_kernel::{Atom, Label};
    let fixture = Fixture::new("starting-rows");
    let mut space = fixture.create();
    let mut p = plan();
    stored(&mut p, &[(F, field(BOOL))]);
    p.types.push(TypeDef::Reference {
        kind: RefKind::RowRef { row_type: ROW },
    });
    p.types.push(TypeDef::Array { element: TypeId(3) });
    p.constants.push(Constant::Value {
        ty: TypeId(4),
        value: Literal::Array { elements: vec![] },
    });
    p.inputs.insert(
        INPUT,
        InputDef {
            wish: None,
            scope: None,
            ty: TypeId(4),
            kind: InputKind::Value,
            default: Some(ConstantId(0)),
            requires_integrity: None,
        },
    );
    p.interface.collection_defaults.insert(
        R,
        CollectionDefault {
            input: INPUT,
            rows: vec![Literal::Record {
                fields: vec![LiteralField {
                    field: F.0,
                    value: Literal::Bool { value: true },
                }],
            }],
        },
    );
    install(&mut space, 1, &p, "defaulted");
    let floor = space
        .admin_class(Label {
            confidentiality: vec![vec![Atom::User("alice".into())]],
            ..Default::default()
        })
        .unwrap();
    assert_ne!(floor, 0);
    let create = |space: &mut SpaceInstance| {
        space
            .instantiate_resolved(
                Creation {
                    session: session(OWNER),
                    lineage: LINEAGE,
                    bindings: &BTreeMap::new(),
                    is_root: false,
                    now_ms: 101,
                    operation: Some((&[2; 16], 2)),
                },
                &Default::default(),
                Some(floor),
                |_, _| Ok(None),
            )
            .unwrap()
            .instance_id
    };
    let instance = create(&mut space);
    assert_eq!(create(&mut space), instance);
    let rows = space.store().read(|s| s.scan_relation(REL)).unwrap();
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.owner, *instance.as_bytes());
    assert_eq!(row.labels.existence, floor);
    assert_eq!(row.field_labels[&F.0], floor);
    assert_eq!(row.visibility[&Index::Owner], floor);
}

#[test]
fn conditional_saves_detect_handler_and_comment_edits_in_either_order() {
    for changed in [true, false] {
        for first in [2, 3] {
            let f = Fixture::new(&format!("{changed}-{first}"));
            let mut s = f.create();
            let old = install(&mut s, 1, &handler(0), "base");
            let next = handler(i64::from(changed));
            let expected = executable_hash(&next).unwrap();
            assert_eq!(expected != old.plan_hash, changed);
            let condition = SaveCondition::Revision(old.revision);
            let apply = |s: &mut SpaceInstance, id: u8| {
                save(
                    s,
                    session(OWNER),
                    SaveRequest {
                        expected_plan_hash: Some(expected),
                        ..request(&[id; 16], condition)
                    },
                    &next,
                    if id == 2 { "// A" } else { "// B" },
                )
            };
            let SaveResult::Saved { saved: winner, .. } = apply(&mut s, first).unwrap() else {
                panic!()
            };
            assert_eq!(winner.revision, 2);
            let Err(AdminError::Save(reason)) = apply(&mut s, 5 - first) else {
                panic!()
            };
            assert_eq!(reason.class(), ReasonClass::Guard);
            assert_eq!(
                reason,
                SaveRefusal::Condition {
                    present_revision: Some(2)
                }
            );
            assert_eq!(s.source(OWNER, LINEAGE).unwrap().0, winner);
            assert!(matches!(
                save(
                    &mut s,
                    session(OWNER),
                    request(&[4; 16], SaveCondition::Absent),
                    &next,
                    "lost"
                ),
                Err(AdminError::Save(SaveRefusal::Condition { .. }))
            ));
            // Finish the preceding saves' asynchronous checkpoints before
            // comparing the main file and WAL across the rejected claim.
            s.into_store().unwrap().park().unwrap();
            let mut s = f.open();
            let before = f.bytes();
            let claim = SaveRequest {
                expected_plan_hash: Some(PlanHash([0; 32])),
                ..request(&[5; 16], SaveCondition::Revision(2))
            };
            assert!(matches!(
                save(&mut s, session(OWNER), claim, &next, "lost"),
                Err(AdminError::Save(SaveRefusal::Claim { .. }))
            ));
            assert_eq!(f.bytes(), before);
            assert_eq!(
                s.lineages(OWNER).unwrap()[0].succession.len(),
                usize::from(changed)
            );
        }
    }
}

#[test]
fn retry_after_lost_response_reopens_the_original_receipt_even_after_another_edit() {
    let f = Fixture::new("retry");
    let mut s = f.create();
    let req = request(&[1; 16], SaveCondition::Absent);
    let receipt = save(&mut s, session(OWNER), req, &plan(), "first").unwrap();
    drop(s);
    assert!(!f.0.join("space.space").exists());
    let mut s = f.open();
    assert_eq!(s.lineages(OWNER).unwrap()[0].revision, 1);
    install(&mut s, 2, &plan(), "second");
    drop(s);
    let mut s = f.open();
    let new_session = Session {
        session_signing_key: [99; 32],
        ..session(OWNER)
    };
    assert_eq!(
        s.save(new_session, req, || panic!("duplicate compile"))
            .unwrap(),
        receipt
    );
    assert_eq!(s.history(OWNER).unwrap().len(), 2);
    assert_eq!(s.lineages(OWNER).unwrap()[0].revision, 2);
}

fn with_note(note: &str) -> ExecutablePlan {
    let mut p = plan();
    let text = TypeId(p.types.len() as u32);
    p.types.push(TypeDef::String);
    stored(&mut p, &[(F, field(INT)), (FieldId(3), field(text))]);
    p.constants.push(Constant::Value {
        ty: text,
        value: Literal::String {
            value: Text::from(note),
        },
    });
    p.relations
        .get_mut(&R)
        .unwrap()
        .fields
        .get_mut(&FieldId(3))
        .unwrap()
        .default = Some(ConstantId(0));
    p
}

#[test]
fn source_save_supplies_the_introduced_default_on_populated_rows_after_reopen() {
    let f = Fixture::new("add-default");
    // Complete the setup checkpoint before comparing durable bytes.
    populated(&f).into_store().unwrap().park().unwrap();
    let mut s = f.open();
    let req = SaveRequest {
        check: true,
        ..request(&[2; 16], SaveCondition::Revision(1))
    };
    let p = with_note("writer's note");
    let before = f.bytes();
    let SaveResult::Checked(result) = save(&mut s, session(OWNER), req, &p, "note").unwrap() else {
        panic!()
    };
    assert_eq!(result.refusal, None);
    assert_eq!(f.bytes(), before);
    let saved = install(&mut s, 2, &p, "note");
    assert_eq!(saved.revision, 2);
    drop(s);
    let mut s = f.open();
    let read = |s: &SpaceInstance| s.store().read(|r| r.get(REL, &[10; 32])).unwrap().unwrap();
    let row = read(&s);
    assert_eq!(row.fields[&F.0], Value::Int(20));
    assert_eq!(row.fields[&3], Value::text(&Text::from("writer's note")));
    assert_eq!(row.field_labels[&3], 0);
    install(&mut s, 3, &with_note("changed"), "revision");
    assert_eq!(read(&s), row);
}

#[test]
fn saving_an_earlier_source_is_the_next_revision_and_keeps_every_row() {
    // LIFE-17, LIFE-56. The plan hash repeats in the succession.
    let f = Fixture::new("earlier-source");
    let mut s = populated(&f);
    let first = s.lineages(OWNER).unwrap()[0].plan_hash;
    let noted = install(&mut s, 2, &with_note("first note"), "note");
    drop(s);

    let mut s = f.open();
    let retired = lock_with_fields(LINEAGE, Some("amount"), None);
    let mut again = |lock: &LockSnapshot<'_>, id, check| {
        let request = SaveRequest {
            check,
            ..request(id, SaveCondition::Revision(2))
        };
        save_with_lock(
            &mut s,
            session(OWNER),
            request,
            &plan(),
            "original",
            lock,
            || true,
        )
    };
    // The earlier bundle's own lock does not extend the present one.
    assert!(matches!(
        again(&lock(LINEAGE), &[3; 16], false),
        Err(AdminError::Save(SaveRefusal::Upgrade(
            UpgradeRejection::InvalidLock
        )))
    ));
    let SaveResult::Checked(checked) = again(&retired, &[4; 16], true).unwrap() else {
        panic!()
    };
    assert_eq!(checked.refusal, None);
    let SaveResult::Saved {
        saved: returned, ..
    } = again(&retired, &[5; 16], false).unwrap()
    else {
        panic!()
    };
    assert_eq!((returned.plan_hash, returned.revision), (first, 3));
    let mut store = s.into_store().unwrap();
    Sequencer::open(&mut store, BatchLimits::default())
        .unwrap()
        .submit(
            vec![event(3000, WRITER)],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                let mut overlay = edit(30);
                overlay.upserts[0].1.id = [30; 32];
                Ok(overlay)
            },
            Default::default(),
        )
        .unwrap();
    drop(store);

    let s = f.open();
    let hops: Vec<_> = s.lineages(OWNER).unwrap()[0]
        .succession
        .iter()
        .map(|hop| (hop.predecessor, hop.successor))
        .collect();
    assert_eq!(hops, [(first, noted.plan_hash), (noted.plan_hash, first)]);
    for (id, amount) in [(10, 20), (30, 30)] {
        let row = s.store().read(|r| r.get(REL, &[id; 32])).unwrap().unwrap();
        assert_eq!(row.fields[&F.0], Value::Int(amount));
    }
}

#[test]
fn undo_before_a_column_addition_preserves_the_new_value_and_its_public_label() {
    let f = Fixture::new("undo-added-column");
    let mut s = populated(&f);
    install(&mut s, 2, &with_note("first"), "note");
    let mut p = with_note("changed");
    let mut extra = p.relations[&R].fields[&FieldId(3)].clone();
    extra.default = Some(ConstantId(1));
    let TypeDef::Row { fields } = &mut p.types[ROW.0 as usize] else {
        unreachable!()
    };
    fields.insert(FieldId(6), extra.ty.clone());
    p.constants.push(Constant::Value {
        ty: extra.ty.ty,
        value: Literal::String {
            value: Text::from("extra"),
        },
    });
    p.relations
        .get_mut(&R)
        .unwrap()
        .fields
        .insert(FieldId(6), extra);
    install(&mut s, 3, &p, "extra");
    let at = |position| {
        s.store()
            .read(|snapshot| {
                commonfabric_core_store::log::rebuild_at_batch(snapshot, 0, position, &[REL])
            })
            .unwrap()
    };
    let before = &at(6)[&REL][&[10; 32]];
    assert!(!before.fields.contains_key(&3));
    assert!(!before.field_labels.contains_key(&3));
    let first = &at(7)[&REL][&[10; 32]];
    assert_eq!(first.field_labels[&3], 0);
    assert!(!first.fields.contains_key(&6));
    assert_eq!(
        at(8)[&REL][&[10; 32]].fields[&6],
        Value::text(&Text::from("extra"))
    );
    let report = s
        .undo(session(WRITER), WRITER, &[20; 16], 120, None)
        .unwrap();
    assert_eq!(report.restored.len(), 1);
    assert_eq!(report.restored[0].field, Some(F.0));
    let row = s.store().read(|r| r.get(REL, &[10; 32])).unwrap().unwrap();
    assert_eq!(row.fields[&F.0], Value::Int(10));
    assert_eq!(row.fields[&3], Value::text(&Text::from("first")));
    assert_eq!(row.fields[&6], Value::text(&Text::from("extra")));
    assert_eq!(row.field_labels[&3], 0);
    assert_eq!(row.field_labels[&6], 0);
}

/// `with_note`, and a row needs no note.
fn with_optional_note() -> ExecutablePlan {
    let mut p = with_note("unused");
    let field = &mut p.relations.get_mut(&R).unwrap().fields;
    let field = field.get_mut(&FieldId(3)).unwrap();
    field.default = None;
    field.ty.optional = true;
    let ty = field.ty.clone();
    let TypeDef::Row { fields } = &mut p.types[ROW.0 as usize] else {
        unreachable!()
    };
    fields.insert(FieldId(3), ty);
    p
}

#[test]
fn a_restored_row_gets_the_introduced_default_without_writer_evidence() {
    for (restore, keep, latest) in [
        ("undo", true, with_note("second")),
        ("undo", false, with_note("second")),
        ("recovery", true, with_note("second")),
        ("undo", true, with_optional_note()),
        ("undo", false, with_optional_note()),
        ("recovery", true, with_optional_note()),
    ] {
        let f = Fixture::new(restore);
        let mut s = populated_with(&f, |n| {
            let mut change = edit(n);
            if n == 20 {
                change.deletes.push((REL, [10; 32]));
                if keep {
                    change.upserts[0].1.id = [30; 32];
                } else {
                    change.upserts.clear();
                }
            }
            change
        });
        install(&mut s, 2, &with_note("first"), "note");
        install(&mut s, 3, &latest, "revision");
        drop(s);
        let mut s = f.open();
        // A branch from before the note reads its rows from the log.
        let at = s.store().read(|snapshot| {
            commonfabric_core_store::log::rebuild_at_batch(snapshot, 0, 5, &[REL])
        });
        assert!(!at.unwrap()[&REL][&[10; 32]].fields.contains_key(&3));
        if restore == "undo" {
            s.undo(session(WRITER), WRITER, &[20; 16], 120, None)
                .unwrap();
        } else {
            s.recover(session(OWNER), 5, 110).unwrap();
        }
        let row = s.store().read(|r| r.get(REL, &[10; 32])).unwrap().unwrap();
        assert_eq!(row.fields[&F.0], Value::Int(10));
        assert_eq!(row.fields[&3], Value::text(&Text::from("first")));
        assert_eq!(row.field_labels[&3], 0);
    }
}

/// Runs `edit` for 10 and for 20 under `earlier`. Then installs a version that
/// has retired the third field of `earlier`.
fn with_retired_field(
    f: &Fixture,
    earlier: &ExecutablePlan,
    edit: impl Fn(i64) -> EventOverlay,
) -> SpaceInstance {
    let mut s = f.create();
    grant(&mut s, WRITER, Role::Writer);
    install(&mut s, 1, earlier, "earlier");
    s.instantiate(session(OWNER), LINEAGE, &BTreeMap::new(), false, 100)
        .unwrap();
    let mut store = s.into_store().unwrap();
    submit(&mut store, edit);
    let mut s = SpaceInstance::open(store, false).unwrap();
    save_with_lock(
        &mut s,
        session(OWNER),
        request(&[2; 16], SaveCondition::None),
        &plan(),
        "retired",
        &lock_with_fields(LINEAGE, Some("amount"), None),
        || true,
    )
    .unwrap();
    s
}

/// `edit` with a note. Each stored column has a label.
fn noted(n: i64) -> EventOverlay {
    let mut change = edit(n);
    let row = &mut change.upserts[0].1;
    row.fields.insert(3, Value::text(&Text::from("kept")));
    row.field_labels = [(F.0, 0), (3, 0)].into();
    change
}

/// Recovers the state after the first edit of `with_retired_field`.
fn recover_first_edit(s: &mut SpaceInstance) -> Result<(), AdminError> {
    s.recover(session(OWNER), 4, 110).map(|_| ())
}

#[test]
fn a_deleted_row_with_a_retired_column_is_not_restored() {
    let f = Fixture::new("retired");
    let mut s = with_retired_field(&f, &with_note("first"), |n| {
        let mut change = noted(n);
        if n == 20 {
            change.deletes.push((REL, [10; 32]));
            change.upserts.clear();
        }
        change
    });
    let report = s
        .undo(session(WRITER), WRITER, &[20; 16], 120, None)
        .unwrap();
    assert!(report.restored.is_empty());
    assert!(matches!(
        report.skipped.as_slice(),
        [(_, history::SkipReason::Policy)]
    ));
    assert!(matches!(
        recover_first_edit(&mut s),
        Err(AdminError::History(history::Error::WriteDenied(at))) if at.field == Some(3)
    ));
    let row = s.store().read(|r| r.get(REL, &[10; 32])).unwrap();
    assert!(row.is_none());
}

/// The log has lost the value of a retired column that an event did not
/// change, and still has its label.
#[test]
fn an_edit_from_before_a_column_was_retired_is_undone() {
    for recovery in [false, true] {
        let f = Fixture::new("retired-label");
        let mut s = with_retired_field(&f, &with_note("first"), noted);
        if recovery {
            recover_first_edit(&mut s).unwrap();
        } else {
            let report = s
                .undo(session(WRITER), WRITER, &[20; 16], 120, None)
                .unwrap();
            assert_eq!(report.skipped, []);
            let fields: Vec<_> = report.restored.iter().map(|at| at.field).collect();
            assert_eq!(fields, [Some(F.0)]);
        }
        let row = s.store().read(|r| r.get(REL, &[10; 32])).unwrap().unwrap();
        assert_eq!(row.fields, [(F.0, Value::Int(10))].into());
    }
}

#[test]
fn an_undo_names_a_new_value_that_went_with_its_retired_column() {
    let f = Fixture::new("retired-new-value");
    let mut s = with_retired_field(&f, &extended(true), |n| {
        let mut change = edit(n);
        let row = &mut change.upserts[0].1;
        row.field_labels.insert(3, 0);
        if n == 20 {
            row.fields.insert(3, Value::Bool(true));
        }
        change
    });
    let report = s
        .undo(session(WRITER), WRITER, &[20; 16], 120, None)
        .unwrap();
    let fields: Vec<_> = report.restored.iter().map(|at| at.field).collect();
    assert_eq!(fields, [Some(F.0)]);
    let skipped: Vec<_> = report.skipped.iter().map(|(at, _)| at.field).collect();
    assert_eq!(skipped, [Some(3)]);
    let row = s.store().read(|r| r.get(REL, &[10; 32])).unwrap().unwrap();
    assert_eq!(row.fields, [(F.0, Value::Int(10))].into());
}

#[test]
fn a_default_needing_blob_storage_requires_migration_only_for_populated_rows() {
    let f = Fixture::new("blob-default");
    // Complete the setup checkpoint before comparing durable bytes.
    populated(&f).into_store().unwrap().park().unwrap();
    let mut s = f.open();
    let p = with_note(&"x".repeat(1024));
    let req = request(&[2; 16], SaveCondition::Revision(1));
    let before = f.bytes();
    let check = SaveRequest { check: true, ..req };
    assert!(matches!(
        save(&mut s, session(OWNER), check, &p, "blob"),
        Ok(SaveResult::Checked(SaveCheck {
            refusal: Some(SaveRefusal::MigrationRequired),
            ..
        }))
    ));
    assert!(matches!(
        save(&mut s, session(OWNER), req, &p, "blob"),
        Err(AdminError::Save(SaveRefusal::MigrationRequired))
    ));
    assert_eq!(f.bytes(), before);

    let empty = Fixture::new("empty-blob");
    let mut s = empty.create();
    install(&mut s, 1, &plan(), "base");
    assert_eq!(install(&mut s, 2, &p, "blob").revision, 2);
}

#[test]
fn checks_return_schema_work_and_refusals_without_changing_durable_state() {
    let f = Fixture::new("check");
    let mut s = f.create();
    grant(&mut s, WRITER, Role::Writer);
    install(&mut s, 1, &plan(), "base");
    let req = SaveRequest {
        check: true,
        ..request(&[2; 16], SaveCondition::Revision(1))
    };
    let before = (
        s.history(OWNER).unwrap(),
        s.lineages(OWNER).unwrap(),
        s.store().authority_records().unwrap(),
    );
    for (p, added, refused) in [
        (extended(true), true, false),
        (extended(false), true, true),
        (plan(), false, false),
    ] {
        let SaveResult::Checked(result) = save(&mut s, session(OWNER), req, &p, "comment").unwrap()
        else {
            panic!()
        };
        assert_eq!(result.diagnostics, ["compiled"]);
        assert_eq!(
            result
                .comparison
                .changes
                .iter()
                .any(|c| matches!(c.change, Change::AddedField { .. })),
            added
        );
        assert_eq!(result.refusal.is_some(), refused);
        if refused {
            assert!(matches!(
                result.refusal,
                Some(SaveRefusal::Upgrade(UpgradeRejection::MissingDefault(_)))
            ));
        }
    }
    let stale = SaveRequest {
        condition: SaveCondition::Absent,
        ..req
    };
    assert!(matches!(
        save(&mut s, session(OWNER), stale, &plan(), "check"),
        Ok(SaveResult::Checked(SaveCheck {
            refusal: Some(SaveRefusal::Condition { .. }),
            ..
        }))
    ));
    needs(Role::Owner, s.save(session(WRITER), req, || panic!()));
    needs(
        Role::Owner,
        s.save(
            session(WRITER),
            SaveRequest {
                check: false,
                ..req
            },
            || panic!(),
        ),
    );
    assert_eq!(
        before,
        (
            s.history(OWNER).unwrap(),
            s.lineages(OWNER).unwrap(),
            s.store().authority_records().unwrap()
        )
    );
    assert_eq!(s.saved_receipt(OWNER, req.client_event_id).unwrap(), None);
}

/// A plan whose field `F` names these readers.
fn read_by(readers: &[&str]) -> ExecutablePlan {
    let policy = PolicyId(8);
    let mut p = plan();
    p.policies.insert(
        policy,
        PolicyDef {
            confidentiality: Confidentiality {
                clauses: [PolicyClause {
                    alternatives: readers
                        .iter()
                        .map(|reader| PolicyAtom {
                            kind: atom_kind::USER,
                            parameters: vec![AtomParameter::Principal {
                                value: (*reader).into(),
                            }],
                            guards: Default::default(),
                            evidence: Default::default(),
                        })
                        .collect(),
                }]
                .into_iter()
                .collect(),
            },
            integrity: IntegrityExpr::None,
            authorship: None,
            represented_principal: None,
            authorized_writers: None,
        },
    );
    let relation = p.relations.get_mut(&R).unwrap();
    relation.fields.get_mut(&F).unwrap().floor = Some(policy);
    p
}

/// Saves `p`, where the plan of `recompiled` is what this compiler makes of
/// the bundle with that hash.
fn save_over(
    space: &mut SpaceInstance,
    request: SaveRequest<'_>,
    p: &ExecutablePlan,
    recompiled: Option<([u8; 32], &ExecutablePlan)>,
) -> Result<SaveResult, AdminError> {
    let names = LockSnapshot::new(
        LINEAGE,
        [
            (1, LockScope::Relation, Some("rows")),
            (2, LockScope::Fields(R), Some("amount")),
            (8, LockScope::Policy, Some("readers")),
        ],
        BTreeMap::new(),
    )
    .unwrap();
    let files = SourceFiles {
        entry: "main.ts".into(),
        modules: [("main.ts".into(), request.client_event_id.to_vec())].into(),
        lock: b"fixed".to_vec(),
    };
    let plans = [SourcePlan {
        plan: p,
        entry: &files.entry,
        export: "default",
        debug: None,
    }];
    let previous = space
        .running(LINEAGE)
        .map(|saved| (saved.bundle_id, &names));
    let recompiled = recompiled.map(|(bundle, plan)| (bundle, verify_plan(plan).unwrap()));
    space.save(session(OWNER), request, || {
        Ok(CompiledSave {
            created: Default::default(),
            plans: &plans,
            files: &files,
            compiler_version: "v1",
            lock: &names,
            previous_lock: previous,
            recompiled: recompiled.as_ref().map(|(bundle, plan)| Recompiled {
                bundle: *bundle,
                plan,
                imports: &[],
            }),
            consumers: &[],
            diagnostics: vec![],
        })
    })
}

#[test]
fn a_save_accepts_a_label_that_only_the_compiler_loosened() {
    let f = Fixture::new("compiler-loosened");
    let mut s = f.create();
    let (strict, loose) = (read_by(&["a"]), read_by(&["a", "b"]));
    let first = request(&[1; 16], SaveCondition::Absent);
    let SaveResult::Saved { saved, .. } = save_over(&mut s, first, &strict, None).unwrap() else {
        panic!()
    };
    let bundle = saved.bundle_id.unwrap();
    let next = request(&[2; 16], SaveCondition::Revision(1));
    let check = SaveRequest {
        check: true,
        ..next
    };

    // Without the recompiled plan, or with that of another bundle, the
    // installed plan is the only basis. A recompiled plan that is as strict
    // shows that the source loosened the label.
    for recompiled in [None, Some(([0; 32], &loose)), Some((bundle, &strict))] {
        for request in [check, next] {
            let refusal = match save_over(&mut s, request, &loose, recompiled) {
                Ok(SaveResult::Checked(check)) => check.refusal.unwrap(),
                Err(AdminError::Save(refusal)) => refusal,
                other => panic!("{other:?}"),
            };
            assert!(matches!(
                refusal,
                SaveRefusal::Upgrade(UpgradeRejection::LoosenedConfidentiality(_))
            ));
        }
    }

    let basis = Some((bundle, &loose));
    let SaveResult::Checked(result) = save_over(&mut s, check, &loose, basis).unwrap() else {
        panic!()
    };
    assert_eq!(result.refusal, None);
    let changes = result.comparison.changes;
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].change, Change::LoosenedConfidentiality);
    assert_eq!(result.comparison.by_runtime, changes);
    let SaveResult::Saved { saved: second, .. } = save_over(&mut s, next, &loose, basis).unwrap()
    else {
        panic!()
    };

    // Each version keeps the source that a save compiled into its plan.
    let versions = |s: &SpaceInstance| {
        for (base, plan, saved) in [(saved.position, &strict, saved), (u64::MAX, &loose, second)] {
            let (found, source) = s.compiled_version(LINEAGE, base).unwrap().unwrap();
            assert_eq!(&s.plan(found).unwrap(), plan);
            assert_eq!(Some(source.bundle_hash), saved.bundle_id);
        }
        let unknown = s.compiled_version(LineageId([7; 32]), u64::MAX);
        assert!(unknown.unwrap().is_none());
    };
    versions(&s);
    drop(s);
    versions(&f.open());
}

/// T-LIFE-32. An owner states that no runtime update loosens a pattern. That holds
/// until an owner withdraws it, also while the pattern has no instance.
#[test]
fn a_save_keeps_what_an_owner_states_that_no_runtime_update_may_loosen() {
    let f = Fixture::new("never-relax");
    let mut s = f.create();
    let owner = session(OWNER);
    let writer = session(WRITER);
    grant(&mut s, WRITER, Role::Writer);
    let (strict, loose) = (read_by(&["a"]), read_by(&["a", "b"]));
    let first = request(&[1; 16], SaveCondition::Absent);
    let SaveResult::Saved { saved, .. } = save_over(&mut s, first, &strict, None).unwrap() else {
        panic!()
    };
    let bundle = saved.bundle_id.unwrap();
    let refusal = |s: &mut SpaceInstance, next: &ExecutablePlan, again: &ExecutablePlan| {
        let check = SaveRequest {
            check: true,
            ..request(&[2; 16], SaveCondition::Revision(1))
        };
        let result = save_over(s, check, next, Some((bundle, again))).unwrap();
        let SaveResult::Checked(result) = result else {
            panic!()
        };
        result.refusal
    };
    let held = |s: &mut SpaceInstance| match refusal(s, &loose, &loose) {
        None => false,
        Some(SaveRefusal::HeldBack {
            difference,
            by_owner: true,
            by_source: false,
        }) => {
            assert_eq!(difference.kind.name(), "confidentiality relaxed");
            true
        }
        Some(other) => panic!("{other:?}"),
    };
    let listed = |s: &SpaceInstance| {
        let all = s.lineages(OWNER).unwrap().into_iter();
        all.map(|v| v.never_relax).collect::<Vec<_>>()
    };
    let created = s.instantiate(writer, LINEAGE, &BTreeMap::new(), false, 100);
    let instance = created.unwrap().instance_id;
    assert!(!held(&mut s));
    assert_eq!(listed(&s), [false]);

    needs(
        Role::Owner,
        s.set_runtime_updates(writer, LINEAGE, true, 100),
    );
    assert!(!held(&mut s));
    s.set_runtime_updates(owner, LINEAGE, true, 100).unwrap();
    assert!(held(&mut s));
    assert_eq!(listed(&s), [true]);
    needs(
        Role::Owner,
        s.set_runtime_updates(writer, LINEAGE, false, 100),
    );

    // The source can take back what the compiler loosened. What the source loosens
    // itself is refused as such.
    assert_eq!(refusal(&mut s, &strict, &loose), None);
    assert!(matches!(
        refusal(&mut s, &loose, &strict),
        Some(SaveRefusal::Upgrade(
            UpgradeRejection::LoosenedConfidentiality(_)
        ))
    ));

    // Whoever made an instance can remove it, and ends no statement of an owner.
    s.remove(writer, instance, 100).unwrap();
    assert!(held(&mut s));
    drop(s);

    let mut s = f.open();
    assert!(held(&mut s), "after the server opens the space again");
    s.set_runtime_updates(owner, LINEAGE, false, 100).unwrap();
    assert!(!held(&mut s));
    assert_eq!(listed(&s), [false]);

    // The statement ends with the lineage, and it is about this lineage alone.
    s.set_runtime_updates(owner, LINEAGE, true, 100).unwrap();
    let mut unrelated = strict.clone();
    unrelated.header.lineage = LineageId([7; 32]);
    let unknown = s.set_runtime_updates(owner, unrelated.header.lineage, true, 100);
    assert!(matches!(
        unknown,
        Err(AdminError::Refused(ReasonClass::NotFound))
    ));
    assert!(s.never_relaxes(&strict).unwrap());
    assert!(!s.never_relaxes(&unrelated).unwrap());
    unrelated.interface.never_relax = true;
    assert!(s.never_relaxes(&unrelated).unwrap());
    s.forget(owner, LINEAGE, 100).unwrap();
    assert!(!s.never_relaxes(&strict).unwrap());
    drop(s);
    assert!(!f.open().never_relaxes(&strict).unwrap());
}

#[test]
fn a_plan_is_a_basis_only_once_it_is_known_to_come_from_its_source() {
    let f = Fixture::new("configured-basis");
    let mut store = f.create().into_store().unwrap();
    let (strict, loose) = (read_by(&["a"]), read_by(&["a", "b"]));
    let bundle = commonfabric_core_store::binding::SourceBundleRecord {
        bundle_hash: content_hash(b"source"),
        entry: "main.ts".into(),
        compiler_version: "v1".into(),
        bytes: b"source".to_vec(),
    };
    store
        .install_plan_with_source(&strict, Some(&bundle))
        .unwrap();
    store.park().unwrap();
    let mut s = f.open();
    let running = s.running(LINEAGE).unwrap();
    assert_eq!(running.bundle_id, Some(bundle.bundle_hash));
    let save = |s: &mut SpaceInstance, event| {
        let request = request(event, SaveCondition::None);
        save_over(s, request, &loose, Some((bundle.bundle_hash, &loose)))
    };
    assert!(s.compiled_version(LINEAGE, u64::MAX).unwrap().is_none());
    assert!(matches!(
        save(&mut s, &[2; 16]),
        Err(AdminError::Save(SaveRefusal::Upgrade(
            UpgradeRejection::LoosenedConfidentiality(_)
        )))
    ));

    // A server that compiles the source later can find the same plan.
    s.record_compiler(running.plan_hash, bundle.bundle_hash, "7")
        .unwrap();
    let (plan, _) = s.compiled_version(LINEAGE, u64::MAX).unwrap().unwrap();
    assert_eq!(plan, running.plan_hash);
    assert!(matches!(
        save(&mut s, &[3; 16]),
        Ok(SaveResult::Saved { .. })
    ));
}

#[test]
fn a_shared_import_comes_from_the_revision_of_a_visible_instance() {
    let fixture = Fixture::new("shared-import");
    let mut space = fixture.create();
    let shared = handler(2);
    let hash = executable_hash(&shared).unwrap();
    let save_revision = |space: &mut SpaceInstance, id, n, text: &str| {
        let SaveResult::Saved { saved, .. } = save_with_imports(
            space,
            session(OWNER),
            request(&[id; 16], SaveCondition::None),
            &handler(n),
            &[shared.clone(), handler(n + 3)],
            text,
            &lock(LINEAGE),
            || true,
        )
        .unwrap() else {
            panic!()
        };
        saved
    };
    let first = save_revision(&mut space, 1, 0, "first");
    let instance = space
        .instantiate(session(OWNER), LINEAGE, &Default::default(), false, 100)
        .unwrap();
    let next = save_revision(&mut space, 2, 1, "next");
    assert_ne!(first.bundle_id, next.bundle_id);
    assert_ne!(first.plan_hash, next.plan_hash);
    for version in [Some(first), Some(next), None] {
        let found = space
            .readable_revision(Role::Reader, hash, |id| {
                assert_eq!(id, instance.instance_id);
                version.map(|saved| saved.plan_hash)
            })
            .unwrap();
        assert_eq!(found, version);
    }
    let child = executable_hash(&handler(3)).unwrap();
    let later = executable_hash(&handler(4)).unwrap();
    assert_eq!(
        space
            .readable_revision(Role::Reader, hash, |_| Some(child))
            .unwrap(),
        Some(first)
    );
    assert_eq!(
        space
            .readable_revision(Role::Reader, child, |_| Some(hash))
            .unwrap(),
        Some(first)
    );
    assert_eq!(
        space
            .readable_revision(Role::Reader, later, |_| Some(hash))
            .unwrap(),
        None
    );
    assert_eq!(
        space
            .readable_revision(Role::Owner, hash, |_| None)
            .unwrap(),
        Some(next)
    );
}

#[test]
fn unused_source_and_recompilation_belong_to_the_lineage_in_one_space() {
    let f = Fixture::new("source");
    let other = Fixture::new("other");
    let mut s = f.create();
    let mut second = other.create();
    grant(&mut s, WRITER, Role::Writer);
    let original = install(&mut s, 1, &handler(0), "saved");
    install(&mut second, 1, &handler(0), "saved");
    assert!(s.instances(OWNER).unwrap().is_empty());
    let view = &s.lineages(OWNER).unwrap()[0];
    assert!(view.has_bundle);
    assert_eq!(view.bundle_id, original.bundle_id);
    assert_eq!(
        s.readable_revision(Role::Owner, original.plan_hash, |_| None)
            .unwrap(),
        Some(original)
    );
    assert_eq!(
        s.readable_revision(Role::Writer, original.plan_hash, |_| Some(
            original.plan_hash
        ))
        .unwrap(),
        None
    );
    assert_eq!(
        s.source(OWNER, LINEAGE).unwrap().1.files.unwrap().modules["main.ts"],
        b"saved"
    );
    assert!(matches!(
        s.source(WRITER, LINEAGE),
        Err(AdminError::Refused(ReasonClass::NotFound))
    ));
    let instance = s
        .instantiate(session(OWNER), LINEAGE, &Default::default(), false, 100)
        .unwrap();
    for visible in [false, true] {
        let found = s
            .readable_revision(Role::Reader, original.plan_hash, |id| {
                assert_eq!(id, instance.instance_id);
                visible.then_some(original.plan_hash)
            })
            .unwrap();
        assert_eq!(found, visible.then_some(original));
    }
    let next = install(&mut s, 99, &handler(1), "saved");
    assert_eq!((next.revision, next.bundle_id), (2, original.bundle_id));
    let earlier = |_| Some(original.plan_hash);
    assert_eq!(
        s.readable_revision(Role::Reader, next.plan_hash, earlier)
            .unwrap(),
        None
    );
    assert_eq!(
        s.readable_revision(Role::Reader, original.plan_hash, earlier)
            .unwrap(),
        Some(original)
    );
    let link = s.lineages(OWNER).unwrap()[0].succession[0];
    assert!(link.same_bundle && !link.by_host);
    assert_eq!(link.encode()[64], 1);
    assert_eq!(s.source(OWNER, LINEAGE).unwrap().1.compiler_version, "v2");
    let mut fork = plan();
    fork.header.lineage = LineageId([12; 32]);
    assert_eq!(install(&mut s, 3, &fork, "fork").revision, 1);
    assert_eq!(s.lineages(OWNER).unwrap().len(), 2);
    assert_eq!(
        second.source(OWNER, LINEAGE).unwrap().0,
        Saved {
            position: 1,
            ..original
        }
    );
}

fn binding(n: i64) -> Binding {
    Binding {
        source: Source::Value(Labeled {
            value: Value::Int(n),
            label: 0,
        }),
        fields: BTreeMap::new(),
        allow_skip: false,
    }
}

fn row_reader() -> ExecutablePlan {
    let mut p = plan();
    add_reference(&mut p, INPUT, RefKind::RowRef { row_type: ROW });
    p.inputs.get_mut(&INPUT).unwrap().kind = InputKind::Reference {
        reads: [F].into(),
        writes: Default::default(),
    };
    p
}

fn install_row_reader(s: &mut SpaceInstance) -> ExecutablePlan {
    let mut provider = plan();
    provider.header.lineage = LineageId([8; 32]);
    install(s, 3, &provider, "provider");
    let owner = session(OWNER);
    let target = s
        .instantiate(
            owner,
            provider.header.lineage,
            &Default::default(),
            false,
            100,
        )
        .unwrap();
    let reader = row_reader();
    install(s, 1, &reader, "base");
    let link = row_link(*target.instance_id.as_bytes());
    s.instantiate(owner, LINEAGE, &[(INPUT, link)].into(), false, 100)
        .unwrap();
    reader
}

fn row_link(instance: [u8; 32]) -> Binding {
    Binding {
        source: Source::Reference(Link {
            instance,
            relation: R.0,
            row: [7; 32],
            field: F.0,
            label: 0,
            supplier: 0,
            writable: false,
        }),
        fields: [(F.0, F.0)].into(),
        allow_skip: false,
    }
}

#[test]
fn check_and_save_refuse_dropped_or_retyped_row_links() {
    let f = Fixture::new("retained-link");
    let mut s = f.create();
    let p = install_row_reader(&mut s);
    let before = s.lineages(OWNER).unwrap();
    let owner = session(OWNER);
    let req = request(&[2; 16], SaveCondition::Revision(1));
    let check = SaveRequest { check: true, ..req };
    let mut changed = p.clone();
    changed.types.push(TypeDef::Row {
        fields: [(F, field(BOOL))].into(),
    });
    changed.types[3] = TypeDef::Reference {
        kind: RefKind::RowRef {
            row_type: TypeId(4),
        },
    };
    for candidate in [plan(), changed] {
        let reason = SaveRefusal::Upgrade(UpgradeRejection::ConsumerContractBroken(LINEAGE));
        let SaveResult::Checked(report) = save(&mut s, owner, check, &candidate, "edit").unwrap()
        else {
            panic!("Expected a preview");
        };
        assert_eq!(report.refusal, Some(reason));
        assert!(matches!(
            save(&mut s, owner, req, &candidate, "edit"),
            Err(AdminError::Save(r)) if r == reason
        ));
        assert_eq!(s.lineages(OWNER).unwrap(), before);
    }
    assert!(matches!(
        save(&mut s, owner, req, &p, "keep"),
        Ok(SaveResult::Saved { .. })
    ));
}

/// A creation and a new binding write rows without the sequencer. A refusal leaves
/// no instance, binding or row, and the next operation is accepted.
#[test]
fn a_row_that_its_table_cannot_hold_refuses_the_creation_and_the_binding() {
    use commonfabric_core_store::schema::outcome::Unsupported;
    let f = Fixture::new("unfit-rows");
    let mut s = f.create();
    let mut p = plan();
    stored(&mut p, &[(F, field(INT))]);
    p.inputs.insert(
        INPUT,
        InputDef {
            ty: INT,
            kind: InputKind::Value,
            default: None,
            requires_integrity: None,
            wish: None,
            scope: None,
        },
    );
    install(&mut s, 1, &p, "base");
    let owner = session(OWNER);
    let good: BTreeMap<u32, Value> = [(F.0, Value::Int(1))].into();
    let more = [(F.0, Value::Int(1)), (7, Value::Int(1))].into();
    let refusals = [
        (BTreeMap::new(), F.0),
        ([(F.0, Value::Bool(true))].into(), F.0),
        (more, 7),
    ];
    let bindings: BTreeMap<_, _> = [(INPUT, binding(10))].into();
    let make = |s: &mut SpaceInstance, is_root, fields: &BTreeMap<u32, Value>, visible| {
        let creation = Creation {
            session: owner,
            lineage: LINEAGE,
            bindings: &bindings,
            is_root,
            now_ms: 100,
            operation: None,
        };
        s.instantiate_with(creation, |store, instance| {
            let indexes = store.indexes(REL)?;
            let identity = store.space_identity()?;
            let mut row =
                initial_occurrence(&identity, instance, R, 0, fields.clone(), &indexes, 0);
            row.visibility.extend(visible);
            Ok(Some(InitialState {
                external: vec![],
                descriptor: None,
                members: vec![],
                rows: vec![(REL, row)],
            }))
        })
    };
    let made = make(&mut s, false, &good, None).unwrap().instance_id;
    let before = s.instances(OWNER).unwrap();
    let count = |s: &SpaceInstance| s.store().read(|s| s.scan_relation(REL)).unwrap().len();
    assert_eq!(count(&s), 1);
    for (fields, field) in &refusals {
        for is_root in [false, true] {
            let refused = make(&mut s, is_root, fields, None);
            let Err(AdminError::Unfit(unfit)) = refused else {
                panic!("{refused:?}")
            };
            assert_eq!((unfit.relation, unfit.field), (REL, Some(*field)));
            assert_eq!(unfit.class(), ReasonClass::Unsupported(Unsupported::Tables));
        }
        let mut row = s.store().read(|s| s.scan_relation(REL)).unwrap().remove(0);
        row.fields = fields.clone();
        let writes = BindingWrites {
            external: vec![],
            rows: vec![(REL, row)],
        };
        let refused = s.bind_with(owner, made, INPUT, &binding(11), 101, writes);
        assert!(
            matches!(&refused, Err(AdminError::Unfit(unfit)) if unfit.field == Some(*field)),
            "{refused:?}"
        );
    }
    // The table does not have this index.
    let refused = make(&mut s, false, &good, Some((Index::Declared(5), 0)));
    assert!(
        matches!(&refused, Err(AdminError::Unfit(unfit)) if unfit.field.is_none()),
        "{refused:?}"
    );
    assert_eq!(s.instances(OWNER).unwrap(), before);
    assert_eq!(count(&s), 1);
    let unchanged = s.store().read(|s| s.bindings(made)).unwrap();
    assert_eq!(unchanged, bindings);
    drop(s);
    let mut s = f.open();
    s.bind(owner, made, INPUT, &binding(12), 102).unwrap();
    assert!(make(&mut s, true, &good, None).unwrap().is_root);
    assert_eq!(count(&s), 2);
}

#[test]
fn creators_and_owners_control_instances_and_only_the_genesis_lineage_gets_one_root() {
    let f = Fixture::new("instances");
    let mut s = f.create();
    grant(&mut s, WRITER, Role::Writer);
    grant(&mut s, OTHER, Role::Writer);
    grant(&mut s, READER, Role::Reader);
    let mut p = plan();
    p.inputs.insert(
        INPUT,
        InputDef {
            ty: INT,
            kind: InputKind::Value,
            default: None,
            requires_integrity: None,
            wish: None,
            scope: None,
        },
    );
    install(&mut s, 1, &p, "base");
    let bindings = [(INPUT, binding(10))].into();
    let writer = session(WRITER);
    let owner = session(OWNER);
    needs(
        Role::Writer,
        s.instantiate(session(READER), LINEAGE, &bindings, false, 100),
    );
    needs(
        Role::Owner,
        s.instantiate(writer, LINEAGE, &bindings, true, 100),
    );
    needs(Role::Owner, s.instances(WRITER));
    needs(Role::Owner, s.lineages(READER));
    let instance = s
        .instantiate(writer, LINEAGE, &bindings, false, 100)
        .unwrap();
    let id = instance.instance_id;
    assert_eq!(instance.created_by, WRITER);
    assert_eq!(instance.created_at_position, 5);
    assert_eq!(instance.owning_row, None);
    assert!(matches!(
        s.forget(owner, LINEAGE, 101),
        Err(AdminError::Refused(ReasonClass::Guard))
    ));
    needs(
        Role::Owner,
        s.bind(session(OTHER), id, INPUT, &binding(11), 101),
    );
    needs(Role::Owner, s.remove(session(OTHER), id, 101));
    s.bind(writer, id, INPUT, &binding(12), 102).unwrap();
    assert_eq!(s.bound_by(OWNER, id, INPUT).unwrap(), WRITER);
    s.bind(owner, id, INPUT, &binding(13), 103).unwrap();
    let store = s.into_store().unwrap();
    assert_eq!(
        store
            .reader()
            .unwrap()
            .read(|snapshot| snapshot.bindings(id))
            .unwrap()[&INPUT],
        binding(13)
    );
    drop(store);
    let mut s = f.open();
    assert_eq!(s.instances(OWNER).unwrap(), [instance]);
    assert_eq!(s.bound_by(OWNER, id, INPUT).unwrap(), OWNER);
    s.remove(writer, id, 104).unwrap();
    let removed = s.history(OWNER).unwrap().last().unwrap().position;
    let check_history = |space: &SpaceInstance| {
        let created = instance.created_at_position;
        assert!(!space.instance_at(id, created - 1));
        assert_eq!(
            space.bindings_at(OWNER, id, created).unwrap()[&INPUT],
            binding(10)
        );
        assert_eq!(
            space.bindings_at(OWNER, id, removed - 1).unwrap()[&INPUT],
            binding(13)
        );
        assert!(!space.instance_at(id, removed));
    };
    check_history(&s);
    let second = s
        .instantiate(writer, LINEAGE, &bindings, false, 105)
        .unwrap();
    s.remove(owner, second.instance_id, 106).unwrap();
    s.forget(owner, LINEAGE, 107).unwrap();
    drop(s);
    let mut s = f.open();
    assert!(s.instances(OWNER).unwrap().is_empty());
    check_history(&s);
    assert!(s.lineages(OWNER).unwrap().is_empty());
    assert!(s.source(OWNER, LINEAGE).is_err());
    assert_eq!(install(&mut s, 2, &p, "again").revision, 2);
    let mut other = plan();
    other.header.lineage = LineageId([6; 32]);
    install(&mut s, 3, &other, "fork");
    assert!(matches!(
        s.instantiate(owner, other.header.lineage, &BTreeMap::new(), true, 108),
        Err(AdminError::Refused(ReasonClass::Guard))
    ));
    let root = s.instantiate(owner, LINEAGE, &bindings, true, 109).unwrap();
    assert!(root.is_root);
    assert!(matches!(
        s.instantiate(owner, LINEAGE, &bindings, true, 110),
        Err(AdminError::Refused(ReasonClass::Guard))
    ));
    s.remove(owner, root.instance_id, 111).unwrap();
    drop(s);
    assert!(matches!(
        f.open().instantiate(owner, LINEAGE, &bindings, true, 112),
        Err(AdminError::Refused(ReasonClass::Guard))
    ));
}

fn event(ingress: u64, actor: PrincipalId) -> QueuedEvent {
    QueuedEvent {
        ingress,
        principal: actor.0,
        target: b"edit".to_vec(),
        retry_key: None,
        plan_hash: executable_hash(&plan()).unwrap().0,
        arguments: vec![],
        evidence: None,
        admitted_at_ms: 110,
        random_seed: [0; 32],
        provenance: None,
    }
}

fn edit(n: i64) -> EventOverlay {
    let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
    overlay.upserts.push((
        REL,
        Row {
            id: [10; 32],
            partition: 0,
            owner: [11; 32],
            issuer: None,
            labels: Default::default(),
            expiry: None,
            version: 0,
            occurrence: None,
            fields: [(F.0, Value::Int(n))].into(),
            field_labels: Default::default(),
            reference_labels: Default::default(),
            visibility: [(Index::Owner, 0)].into(),
        },
    ));
    overlay
}

fn populated(f: &Fixture) -> SpaceInstance {
    populated_with(f, edit)
}

fn populated_with(f: &Fixture, edit: impl Fn(i64) -> EventOverlay) -> SpaceInstance {
    let mut store = installed_for_edits(f);
    submit(&mut store, edit);
    SpaceInstance::open(store, false).unwrap()
}

fn installed_for_edits(f: &Fixture) -> Store {
    let mut s = f.create();
    grant(&mut s, WRITER, Role::Writer);
    grant(&mut s, READER, Role::Reader);
    let agent = Session {
        acts_for: true,
        ..session(OWNER)
    };
    save(
        &mut s,
        agent,
        request(&[1; 16], SaveCondition::Absent),
        &plan(),
        "original",
    )
    .unwrap();
    s.instantiate(agent, LINEAGE, &BTreeMap::new(), false, 100)
        .unwrap();
    s.into_store().unwrap()
}

/// Commits the change that `edit` makes for 10, then the one for 20.
fn submit(store: &mut Store, edit: impl Fn(i64) -> EventOverlay) {
    let mut sequencer = Sequencer::open(store, BatchLimits::default()).unwrap();
    for n in [10, 20] {
        let options = BatchOptions {
            coarse_time_ms: 110,
            ..Default::default()
        };
        sequencer
            .submit(
                vec![event(n * 100, WRITER)],
                &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                    use commonfabric_core_store::schema::outcome::{Outcome, Positions, Shown};
                    let mut overlay = edit(n as i64);
                    overlay.commit_decision = EventOutcome::Invocation {
                        applied: true,
                        receipt: Box::new(Outcome {
                            not_kept: vec![],
                            observation: None,
                            event: Some(vec![n as u8; 16]),
                            request: None,
                            generation: 0,
                            disposition: Disposition::Committed {
                                positions: Positions {
                                    space: n / 10,
                                    user: None,
                                },
                                result: Shown::Value(Value::Unit),
                                minted: vec![],
                            },
                        }),
                    };
                    Ok(overlay)
                },
                options,
            )
            .unwrap();
    }
}

fn main_value(store: &Store) -> Value {
    store
        .reader()
        .unwrap()
        .read(|s| Ok(s.get(REL, &[10; 32])?.unwrap().fields[&F.0].clone()))
        .unwrap()
}

/// The list names the position and the time of each batch. It must not read what
/// the batches hold, which would make its cost grow with the size of the inputs.
#[test]
fn a_space_lists_its_history_without_reading_the_inputs_of_its_batches() {
    const INPUT_BYTES: u64 = 16 * 1024;
    for batches in [10, 1_000] {
        let f = Fixture::new(&format!("history-{batches}"));
        let s = populated(&f);
        let earlier = s.history(OWNER).unwrap().len() as u64;
        let mut store = s.into_store().unwrap();
        let mut sequencer = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
        for n in 1..=batches {
            let mut input = event(3_000 + n, WRITER);
            input.arguments.push(LoggedArgument {
                value: n.to_le_bytes().repeat(INPUT_BYTES as usize / 8),
                label: 0,
            });
            let options = BatchOptions {
                coarse_time_ms: 110 + n as i64,
                ..Default::default()
            };
            sequencer
                .submit(
                    vec![input],
                    &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(edit(n as i64)),
                    options,
                )
                .unwrap();
        }
        drop(sequencer);
        let s = SpaceInstance::open(store, false).unwrap();
        // Opening a connection must not count as a part of the list's reads.
        s.store().read(|s| s.image_positions()).unwrap();

        let before = thread_io().bytes_read;
        let history = s.history(OWNER).unwrap();
        let read = thread_io().bytes_read - before;

        assert_eq!(history.len() as u64, earlier + batches);
        assert_eq!(
            history.last(),
            Some(&HistoryView {
                position: earlier + batches,
                time_ms: 110 + batches as i64
            })
        );
        let limit = 64 * 1024 + batches * INPUT_BYTES / 8;
        assert!(read <= limit, "{batches} batches: {read} bytes read");
    }
}

#[test]
fn the_owner_recovers_a_writers_value_without_claiming_it() {
    use commonfabric_core_kernel::{IntegrityAtom, Label};
    use commonfabric_core_store::labels::LabelStore;

    for recovery in [false, true] {
        let f = Fixture::new("author");
        let mut store = installed_for_edits(&f);
        let claim = IntegrityAtom::AuthoredBy {
            sender: "Ben".into(),
            message_id: Some("message".into()),
        };
        let class = LabelStore::open(&store)
            .unwrap()
            .write(&mut store, |tx| {
                tx.intern_class(Label {
                    integrity: vec![claim.clone()],
                    ..Default::default()
                })
            })
            .unwrap();
        submit(&mut store, |n| {
            let mut change = edit(n);
            if n == 10 {
                change.upserts[0].1.field_labels.insert(F.0, class);
            }
            change
        });
        let mut s = SpaceInstance::open(store, false).unwrap();
        if recovery {
            needs(Role::Owner, s.recover(session(WRITER), 5, 110));
            assert_eq!(s.history(OWNER).unwrap().len(), 6);
            s.recover(session(OWNER), 5, 110).unwrap();
        } else {
            let report = s
                .undo(session(OWNER), WRITER, &[20; 16], 120, None)
                .unwrap();
            assert_eq!(report.restored.len(), 1);
        }
        drop(s);
        let store = f.store();
        let row = store.read(|r| r.get(REL, &[10; 32])).unwrap().unwrap();
        assert_eq!(row.fields[&F.0], Value::Int(10));
        let labels = LabelStore::open(&store).unwrap();
        assert_eq!(
            labels
                .class_shape(row.field_labels[&F.0])
                .unwrap()
                .integrity(),
            &[claim]
        );
    }
}

#[test]
fn recovery_needs_the_owner_role_even_for_a_delegate() {
    let f = Fixture::new("recover");
    let mut s = populated(&f);
    let owner = session(OWNER);
    let agent = Session {
        acts_for: true,
        ..owner
    };
    let branch = s.branch(agent, 5).unwrap();
    s.discard_branch(agent, branch).unwrap();
    let arguments = [
        1, 0, 0, 0, 1, 0, 0, 0, 5, 8, 0, 0, 0, 5, 0, 0, 0, 0, 0, 0, 0,
    ];
    assert_eq!(recovery_digest(5), content_hash(&arguments));
    needs(Role::Owner, s.recover(session(WRITER), 5, 110));
    assert_eq!(s.history(OWNER).unwrap().len(), 8);
    let report = s.recover(agent, 5, 110).unwrap();
    assert_eq!((report.batch, report.restored), (9, 1));
    let Value::Record(receipt) = recovery_result(&report) else {
        panic!()
    };
    assert_eq!(receipt[&1], Value::Bytes(9u64.to_le_bytes().to_vec()));
    assert_eq!(receipt[&5], Value::Bytes(5u64.to_le_bytes().to_vec()));
    drop(s);
    let s = f.open();
    assert_eq!(main_value(&s.into_store().unwrap()), Value::Int(10));
}

#[test]
fn an_owner_cannot_replay_a_save_after_the_sender_loses_the_owner_role() {
    let f = Fixture::new("replay-demoted");
    let mut s = populated(&f);
    let owner = session(OWNER);
    let id = s.branch(owner, 5).unwrap();
    let req = SaveRequest {
        branch: Some(id),
        ..request(&[2; 16], SaveCondition::Revision(1))
    };
    assert!(matches!(
        save(&mut s, owner, req, &extended(true), "upgrade").unwrap(),
        SaveResult::Rehearsed(..)
    ));
    grant(&mut s, OTHER, Role::Owner);
    grant(&mut s, OWNER, Role::Writer);
    let report = s
        .merge_branch(session(OTHER), id, 111, |_| unreachable!())
        .unwrap();
    assert_eq!(report.outcomes.len(), 1);
    assert_eq!(
        report.outcomes[0].1,
        EventOutcome::Refused(RefusalReason::class(ReasonClass::Role(Role::Owner)))
    );
    assert_eq!(s.source(OTHER, LINEAGE).unwrap().0.revision, 1);
}

#[test]
fn leaving_a_merge_step_restores_the_call_and_its_signer() {
    use commonfabric_core_store::{log::LoggedSignature, signers};

    let f = Fixture::new("merge-step");
    let mut space = populated(&f);
    let owner = session(OWNER);
    let id = space.branch(owner, 5).unwrap();
    space
        .branch_event(owner, id, event(30, OWNER), edit(30))
        .unwrap();
    let call = Call {
        instance: [9; 32],
        key: vec![8; 16],
        digest: [7; 32],
        created: 111,
        provenance: None,
    };
    let proof = signers::SignedBy {
        key: [5; commonfabric_core_identity::PUBLIC_KEY_LEN],
        signature: LoggedSignature::new(&[6; commonfabric_core_identity::SIGNATURE_LEN]).unwrap(),
    };
    space.set_authenticated_call(call, Some(proof.clone()));
    let mut merge = space.begin_merge(owner, id, 111).unwrap();
    let mut take = || {
        let mut guard = merge.next(&mut space, |s| s).unwrap().unwrap();
        guard.parts().1.event().ingress
    };
    assert_eq!(take(), take());
    // A branch event takes a proof only from an authenticated call.
    space
        .branch_event(owner, id, event(31, OWNER), edit(31))
        .unwrap();
    let branch = history::Branch::open(space.store(), OWNER, id).unwrap();
    let last = branch.events().last().unwrap();
    let signed = space
        .store()
        .read(|s| signers::for_event(s, last))
        .unwrap()
        .unwrap();
    assert_eq!(signed.key, proof.key);
    assert_eq!(signed.signature, proof.signature);
}

#[test]
fn rehearsals_use_retained_rows_private_effects_and_replay_only_inputs() {
    let f = Fixture::new("branch");
    let mut s = populated(&f);
    let owner = session(OWNER);
    let writer = session(WRITER);
    let history = s.history(OWNER).unwrap();
    assert_eq!(
        history[4],
        HistoryView {
            position: 5,
            time_ms: 110
        }
    );
    needs(Role::Owner, s.history(READER));
    needs(Role::Owner, s.branches(READER));
    needs(Role::Owner, s.branch(writer, 3));
    let id = s.branch(owner, 5).unwrap();
    let clearance = Clearance::new(&make_principal(10, &[]), &[], Default::default(), None);
    let read = |s: &SpaceInstance| {
        s.branch_row(READER, id, &clearance, REL, &[10; 32])
            .unwrap()
            .unwrap()
            .fields[&F.0]
            .clone()
    };
    assert_eq!(read(&s), Value::Int(10));
    let mut overlay = edit(30);
    overlay.outbox.push(OutboxEntry {
        idempotency_key: [5; 32],
        sink: vec![8; 32],
        payload: vec![1],
        label: 0,
        principal: WRITER.0,
        expires_at_ms: 200,
    });
    refused(
        ReasonClass::Invalid,
        s.branch_event(writer, id, event(30, OWNER), edit(40)),
    );
    s.branch_event(writer, id, event(30, WRITER), overlay)
        .unwrap();
    let req = SaveRequest {
        branch: Some(id),
        ..request(&[2; 16], SaveCondition::Revision(1))
    };
    let SaveResult::Rehearsed(saved, comparison) =
        save(&mut s, owner, req, &extended(true), "upgrade").unwrap()
    else {
        panic!()
    };
    assert_eq!(saved.revision, 2);
    assert!(
        comparison
            .changes
            .iter()
            .any(|c| matches!(c.change, Change::AddedField { .. }))
    );
    drop(s);
    let mut s = f.open();
    assert_eq!(read(&s), Value::Int(30));
    assert_eq!(
        s.branches(OWNER).unwrap(),
        [BranchView {
            branch_id: id,
            base_batch: 5,
            created_by: OWNER,
            event_count: 2,
            recorded_effects_count: 1
        }]
    );
    assert_eq!(s.history(OWNER).unwrap()[..history.len()], history);
    assert_eq!(s.source(OWNER, LINEAGE).unwrap().0.revision, 1);
    needs(Role::Owner, s.discard_branch(writer, id));
    needs(Role::Owner, s.merge_branch(writer, id, 111, |_| panic!()));
    let candidate = extended(true);
    let lock = lock(LINEAGE);
    let previous_lock = Some((s.lineages(OWNER).unwrap()[0].bundle_id, &lock));
    // Another owner can admit this installation. The rehearsal keeps
    // the original owner's signature and retry scope.
    grant(&mut s, OTHER, Role::Owner);
    let report = s
        .merge_branch(session(OTHER), id, 111, |replay| match replay {
            Replay::Removed | Replay::Apply(..) => panic!("Unexpected removal or release"),
            Replay::Event(store, event) => {
                assert_eq!(main_value(store), Value::Int(20));
                assert_eq!(event.target, b"edit");
                Ok(EventOutcome::Refused(RefusalReason::class(
                    ReasonClass::Guard,
                )))
            }
            Replay::Save(save) => {
                let bundle = save.bundle();
                let files = SourceFiles {
                    entry: bundle.entry.clone(),
                    modules: bundle
                        .modules
                        .iter()
                        .map(|(path, text)| (path.clone(), text.as_bytes().to_vec()))
                        .collect(),
                    lock: bundle.lock.clone().unwrap(),
                };
                let plans = [SourcePlan {
                    plan: &candidate,
                    entry: &files.entry,
                    export: "default",
                    debug: None,
                }];
                save.install(
                    || true,
                    || {
                        Ok(CompiledSave {
                            created: Default::default(),
                            plans: &plans,
                            files: &files,
                            compiler_version: "v1",
                            lock: &lock,
                            previous_lock,
                            recompiled: None,
                            consumers: &[],
                            diagnostics: vec![],
                        })
                    },
                )
            }
        })
        .unwrap();
    assert_eq!(report.outcomes.len(), 2);
    assert!(!report.outcomes[0].1.applied());
    assert!(report.outcomes[1].1.applied());
    assert_eq!(s.source(OWNER, LINEAGE).unwrap().0.revision, 2);
    drop(s);
    let s = f.open();
    assert_eq!(
        s.installations(OWNER).unwrap().last().unwrap().1.actor,
        OTHER
    );
    assert!(s.saved_receipt(OWNER, &[2; 16]).unwrap().is_some());
    assert!(s.saved_receipt(OTHER, &[2; 16]).unwrap().is_none());
    assert!(s.branches(OWNER).unwrap().is_empty());
    assert!(s.branch_row(OWNER, id, &clearance, REL, &[10; 32]).is_err());
    let store = s.into_store().unwrap();
    assert_eq!(main_value(&store), Value::Int(20));
    use commonfabric_core_store::{
        events::{AdmissionConfig, EventAdmission},
        outbox::Outbox,
    };
    let admission = EventAdmission::open(store, AdmissionConfig::default(), 0, |_| Ok(())).unwrap();
    assert!(Outbox::open(admission).unwrap().ready().unwrap().is_empty());
}

#[test]
fn one_queue_turn_has_one_winner_and_retries_are_scoped_to_the_actor() {
    for order in [[OWNER, OTHER], [OTHER, OWNER]] {
        let f = Fixture::new("queue");
        let mut s = f.create();
        grant(&mut s, OTHER, Role::Owner);
        let p = plan();
        let first = install(&mut s, 1, &p, "base");
        let lock = lock(LINEAGE);
        let plans = [SourcePlan {
            plan: &p,
            entry: "main.ts",
            export: "default",
            debug: None,
        }];
        let files = order.map(|actor| SourceFiles {
            entry: "main.ts".into(),
            modules: [("main.ts".into(), vec![b'/'; actor.0[0] as usize + 1])].into(),
            lock: b"fixed".to_vec(),
        });
        let request = request(&[2; 16], SaveCondition::Revision(1));
        let calls = order.into_iter().zip(&files).map(|(actor, files)| {
            let plans = &plans;
            let lock = &lock;
            (session(actor), request, move || {
                Ok(CompiledSave {
                    created: Default::default(),
                    plans,
                    files,
                    compiler_version: "v1",
                    lock,
                    previous_lock: Some((first.bundle_id, lock)),
                    recompiled: None,
                    consumers: &[],
                    diagnostics: vec![],
                })
            })
        });
        let outcomes = s.save_batch(calls);
        assert!(matches!(
            outcomes.as_slice(),
            [
                Ok(SaveResult::Saved {
                    saved: Saved { revision: 2, .. },
                    ..
                }),
                Err(AdminError::Save(SaveRefusal::Condition {
                    present_revision: Some(2)
                }))
            ]
        ));
        assert_eq!(
            s.source(OWNER, LINEAGE).unwrap().1.files.as_ref(),
            Some(&files[0])
        );
        drop(s);
        let mut s = f.open();
        assert!(matches!(
            s.save(session(order[1]), request, || panic!()),
            Err(AdminError::Save(SaveRefusal::Condition {
                present_revision: Some(2)
            }))
        ));
    }
}

#[test]
fn undo_targets_the_senders_event_and_history_starts_at_the_retained_floor() {
    let f = Fixture::new("undo");
    let mut s = populated(&f);
    grant(&mut s, OTHER, Role::Writer);
    needs(
        Role::Owner,
        s.undo(session(OTHER), WRITER, &[20; 16], 120, None),
    );
    let report = s
        .undo(session(WRITER), WRITER, &[20; 16], 120, None)
        .unwrap();
    assert_eq!(report.batch, 8);
    let mut store = s.into_store().unwrap();
    assert_eq!(main_value(&store), Value::Int(10));
    while commonfabric_core_store::log::trim_batch_log(&mut store, 7).unwrap() < 7 {}
    let mut s = SpaceInstance::open(store, false).unwrap();
    assert_eq!(
        s.history(OWNER)
            .unwrap()
            .iter()
            .map(|r| r.position)
            .collect::<Vec<_>>(),
        [7, 8]
    );
    assert!(s.branch(session(OWNER), 3).is_err());
    assert!(matches!(
        s.undo(session(OWNER), WRITER, &[10; 16], 121, None),
        Err(AdminError::Refused(ReasonClass::NotFound))
    ));
}

#[test]
fn reopening_adopts_the_active_plan_of_each_configured_lineage() {
    let f = Fixture::new("configured-upgrade");
    let space = f.create();
    assert!(space.running(LINEAGE).is_none());
    let mut store = space.into_store().unwrap();
    let other = LineageId([6; 32]);
    let mut original = handler(3);
    original.header.lineage = other;
    store.install_plan(&original).unwrap();
    let mut stable = handler(4);
    stable.header.lineage = other;
    store.install_plan(&stable).unwrap();

    // Returning to the first version exercises both hash orders.
    for version in [handler(1), handler(2), handler(1)] {
        store.install_plan(&version).unwrap();
        store.park().unwrap();
        let space = f.open();
        for active in [&version, &stable] {
            let saved = space.running(active.header.lineage).unwrap();
            assert_eq!(saved.plan_hash, executable_hash(active).unwrap());
        }
        store = space.into_store().unwrap();
    }
}

#[test]
fn reopening_adopts_the_plan_that_decodes_among_those_never_installed() {
    let f = Fixture::new("never-installed");
    let mut store = f.create().into_store().unwrap();
    let mut plan = handler(3);
    plan.header.lineage = LineageId([6; 32]);
    let hash = store.write(|w| w.retain_executable(&plan)).unwrap();
    store.park().unwrap();
    // These bytes match their hash, which comes first, and do not decode.
    let bytes = (0u32..)
        .map(|n| [encode_executable(&plan).unwrap(), n.to_le_bytes().to_vec()].concat())
        .find(|bytes| content_hash(bytes) < hash.0)
        .unwrap();
    rusqlite::Connection::open(f.0.join("space"))
        .unwrap()
        .execute(
            "INSERT INTO plans (hash, executable) VALUES (?, ?)",
            (content_hash(&bytes), &bytes),
        )
        .unwrap();
    let running = f.open().running(plan.header.lineage).unwrap();
    assert_eq!(running.plan_hash, hash);
}

#[test]
fn reopening_keeps_source_history_when_a_plan_only_install_changes_the_head() {
    let f = Fixture::new("configured-source");
    let mut store = f.create().into_store().unwrap();
    let first = handler(1);
    for (plan, text) in [(&first, "first"), (&handler(2), "second")] {
        let bundle = commonfabric_core_store::binding::SourceBundleRecord {
            bundle_hash: content_hash(text.as_bytes()),
            entry: "main.ts".into(),
            compiler_version: "v1".into(),
            bytes: text.as_bytes().to_vec(),
        };
        store.install_plan_with_source(plan, Some(&bundle)).unwrap();
    }
    store.install_plan(&first).unwrap();
    store.park().unwrap();

    let mut space = f.open();
    let (saved, source) = space.source(OWNER, LINEAGE).unwrap();
    assert_eq!(saved.plan_hash, executable_hash(&first).unwrap());
    assert_eq!(source.bytes, b"first");
    assert_eq!(saved.revision, 3);
    assert!(space.installations(OWNER).unwrap().is_empty());
    let managed = install(&mut space, 7, &handler(3), "third");
    assert_eq!(managed.revision, 4);
    space.into_store().unwrap().park().unwrap();
    let reopened = f.open();
    assert_eq!(reopened.running(LINEAGE), Some(managed));
    assert_eq!(
        reopened.installations(OWNER).unwrap(),
        [(saved.plan_hash, managed)]
    );
}

#[test]
fn shortened_save_history_preserves_the_approved_revision_and_retry() {
    use commonfabric_core_store::kept::Definition;
    let f = Fixture::new("shortened-save-history");
    let mut space = f.create();
    let first = install(&mut space, 1, &handler(1), "first");
    install(&mut space, 2, &handler(1), "comment");
    let last = install(&mut space, 3, &handler(2), "second");
    let mut store = space.into_store().unwrap();
    let saves = Definition {
        key: RelationKey {
            lineage: SPACE_LINEAGE,
            relation: RelationId(1),
        },
        indexes: Default::default(),
    };
    // Restore the first and third receipts, omitting a source-only edit.
    let rows = store
        .read(|s| {
            [first, last]
                .map(|save| {
                    let id = commonfabric_core_ir::identity::Id::from_bytes(content_hash(
                        &save.position.to_le_bytes(),
                    ));
                    Ok(s.kept_get(&saves, id)?.unwrap())
                })
                .into_iter()
                .collect::<commonfabric_core_store::binding::Result<Vec<_>>>()
        })
        .unwrap();
    store.rebuild_kept(&saves, &rows).unwrap();
    store.park().unwrap();
    let mut reopened = f.open();
    assert_eq!(reopened.running(LINEAGE), Some(last));
    assert_eq!(reopened.saved_receipt(OWNER, &[3; 16]).unwrap(), Some(last));
    assert_eq!(install(&mut reopened, 4, &handler(3), "third").revision, 4);
}

#[test]
fn opening_finds_retained_saves_without_decoding_their_batches() {
    let f = Fixture::new("save-events");
    let mut space = f.create();
    let first = install(&mut space, 1, &handler(1), "first");
    let last = install(&mut space, 2, &handler(2), "second");
    drop(space);
    let db = rusqlite::Connection::open(f.0.join("space")).unwrap();
    let damaged = db.execute(
        "UPDATE batch_log SET record=x'00' WHERE batch=?",
        [first.position],
    );
    assert_eq!(damaged.unwrap(), 1);
    drop(db);
    let reopened = f.open();
    assert_eq!(reopened.running(LINEAGE), Some(last));
    assert_eq!(
        reopened.saved_receipt(OWNER, &[1; 16]).unwrap(),
        Some(first)
    );
}

#[test]
fn opening_leaves_out_a_retained_save_whose_event_differs() {
    for change in [
        "DELETE FROM events WHERE batch=?",
        "UPDATE events SET principal=zeroblob(32) WHERE batch=?",
        "UPDATE events SET batch=batch+1 WHERE batch=?",
        "UPDATE events SET outcome=NULL WHERE batch=?",
    ] {
        let f = Fixture::new("save-without-event");
        let mut space = f.create();
        let first = install(&mut space, 1, &handler(1), "first");
        let last = install(&mut space, 2, &handler(2), "second");
        drop(space);
        let db = rusqlite::Connection::open(f.0.join("space")).unwrap();
        assert_eq!(db.execute(change, [last.position]).unwrap(), 1);
        drop(db);
        assert_eq!(f.open().running(LINEAGE), Some(first), "{change}");
    }
}

#[test]
fn expired_update_authority_cannot_install_or_consume_the_retry_key() {
    let f = Fixture::new("save-expiry");
    let mut space = f.create();
    let first = install(&mut space, 1, &handler(1), "first");
    let req = request(&[2; 16], SaveCondition::Revision(first.revision));
    refused(
        ReasonClass::ENDED,
        save_if_current(
            &mut space,
            session(OWNER),
            req,
            &handler(2),
            "second",
            || false,
        ),
    );
    assert_eq!(space.running(LINEAGE), Some(first));
    assert!(
        space
            .saved_receipt(OWNER, req.client_event_id)
            .unwrap()
            .is_none()
    );
    assert_eq!(install(&mut space, 2, &handler(2), "second").revision, 2);
}

#[test]
fn configured_guard_and_forget_keep_the_revision_across_reopen() {
    let f = Fixture::new("configured-forget");
    let mut store = f.create().into_store().unwrap();
    store.install_plan(&handler(1)).unwrap();
    store.park().unwrap();
    let mut space = f.open();
    let stale = request(&[99; 16], SaveCondition::Absent);
    let refused = |result| {
        assert!(matches!(
            result,
            Err(AdminError::Save(SaveRefusal::Condition {
                present_revision: Some(1)
            }))
        ))
    };
    refused(save(
        &mut space,
        session(OWNER),
        stale,
        &handler(2),
        "second",
    ));
    drop(space);
    let mut space = f.open();
    refused(save(
        &mut space,
        session(OWNER),
        stale,
        &handler(2),
        "second",
    ));
    space.forget(session(OWNER), LINEAGE, 105).unwrap();
    drop(space);
    let mut space = f.open();
    assert_eq!(install(&mut space, 8, &handler(2), "second").revision, 2);
    assert!(space.installations(OWNER).unwrap().is_empty());
}

#[test]
fn configured_genesis_is_listed_once_and_removed_ids_stay_retired() {
    let f = Fixture::new("configured");
    let mut store = f.store();
    let p = plan();
    store.install_plan(&p).unwrap();
    store.prepare_instances().unwrap();
    let id = store.configured_instance(LINEAGE).unwrap();
    store
        .write(|writer| {
            writer.initialize_root(Some(OWNER))?;
            writer.install_root_candidate(Instance {
                id,
                lineage: LINEAGE,
                plan: executable_hash(&p).unwrap(),
                owner: None,
            })?;
            writer.set_root(Some(id))
        })
        .unwrap();
    let mut s = SpaceInstance::create(
        store,
        Genesis {
            space_id: [9; 32],
            first_owner: OWNER,
            root_lineage: Some(LINEAGE),
            created_at_ms: 1,
        },
        false,
    )
    .unwrap();
    assert!(s.live_instance(id));
    assert_eq!(
        s.instances(OWNER).unwrap(),
        [InstanceView {
            instance_id: id,
            lineage: LINEAGE,
            owning_row: None,
            created_by: OWNER,
            delegate: None,
            created_at_position: 0,
            is_root: true
        }]
    );
    let view = &s.lineages(OWNER).unwrap()[0];
    assert!(!view.has_bundle);
    assert_eq!(view.revision, 1);
    s.remove(session(OWNER), id, 110).unwrap();
    let removed = s.history(OWNER).unwrap().last().unwrap().position;
    drop(s);
    let s = f.open();
    assert!(s.instance_at(id, 0));
    assert!(!s.instance_at(id, removed));
    assert!(!s.live_instance(id));
    assert!(s.instances(OWNER).unwrap().is_empty());
}

#[test]
fn a_refused_recovery_leaves_history_unchanged() {
    let f = Fixture::new("refused");
    let mut s = f.create();
    assert!(matches!(
        s.recover(session(OWNER), 1, 110),
        Err(AdminError::History(
            commonfabric_core_store::history::Error::OutsideHistory { .. }
        ))
    ));
    drop(s);
    let s = f.open();
    assert!(s.history(OWNER).unwrap().is_empty());
}

#[test]
fn replay_reopens_the_saved_source_designated_root_and_branch_image() {
    let source = Fixture::new("live-admin");
    let dest = Fixture::new("replayed-admin");
    let mut live = source.create();
    let mut replay = dest.create().into_store().unwrap();
    let owner = session(OWNER);
    let installed = install(&mut live, 1, &plan(), "original");
    assert!(matches!(
        save(
            &mut live,
            owner,
            request(&[2; 16], SaveCondition::Absent),
            &plan(),
            "conflict"
        ),
        Err(AdminError::Save(SaveRefusal::Condition { .. }))
    ));
    let id = live
        .instantiate(owner, LINEAGE, &Default::default(), false, 100)
        .unwrap()
        .instance_id;
    assert!(live.designate_root(OWNER, &[3; 32], id).unwrap());
    let batch = || {
        live.store()
            .read(|s| Ok(s.image_positions()?.batch))
            .unwrap()
    };
    let base = batch();
    assert_eq!(base, 4);
    assert!(live.designate_root(OWNER, &[3; 32], id).unwrap());
    let branch = live.fork(owner, base, b"frozen".to_vec(), 101).unwrap();
    live.store()
        .read(|snapshot| {
            assert_eq!(snapshot.image_positions()?.batch, base + 1);
            let mut sequencer = Sequencer::open(&mut replay, Default::default())?;
            for batch in 1..=base + 1 {
                sequencer.replay_batch(
                    snapshot,
                    0,
                    batch,
                    &mut |_, _, _| panic!("unexpected handler"),
                    Default::default(),
                )?;
            }
            Ok(())
        })
        .unwrap();
    replay.park().unwrap();
    let recovered = dest.open();
    assert_eq!(recovered.source(OWNER, LINEAGE).unwrap().0, installed);
    assert_eq!(
        recovered.instances(OWNER).unwrap(),
        live.instances(OWNER).unwrap()
    );
    assert!(recovered.instances(OWNER).unwrap()[0].is_root);
    assert_eq!(recovered.branch_image(OWNER, branch).unwrap().0, b"frozen");
}

/// Installs `p` as the server does after it has compiled the bundle of `text`.
fn recompiled(
    space: &mut SpaceInstance,
    running: Saved,
    p: &ExecutablePlan,
    text: &str,
) -> Result<Saved, Declined> {
    let files = SourceFiles {
        entry: "main.ts".into(),
        modules: [("main.ts".into(), text.as_bytes().to_vec())].into(),
        lock: b"fixed".to_vec(),
    };
    let plans = [SourcePlan {
        plan: p,
        entry: &files.entry,
        export: "default",
        debug: None,
    }];
    let names = lock_with_fields(p.header.lineage, Some("amount"), Some("ready"));
    let installed = space.install_recompiled(
        running,
        &[77; 32],
        2,
        CompiledSave {
            created: Default::default(),
            plans: &plans,
            files: &files,
            compiler_version: "v2",
            lock: &names,
            previous_lock: Some((running.bundle_id, &names)),
            recompiled: None,
            consumers: &[],
            diagnostics: vec![],
        },
    );
    installed.unwrap()
}

#[test]
fn the_server_installs_what_it_compiled_from_the_running_bundle() {
    let f = Fixture::new("recompiled");
    let mut space = f.create();
    let first = install(&mut space, 1, &handler(1), "main");

    let other = recompiled(&mut space, first, &handler(2), "other").unwrap_err();
    assert!(other.reason.contains("Invalid"), "{other:?}");
    assert_eq!(space.running(LINEAGE), Some(first));
    assert!(!space.replaced_by_host(&first));

    let second = recompiled(&mut space, first, &handler(2), "main").unwrap();
    assert_eq!(second.actor, history::HOST);
    assert_eq!(second.revision, 2);
    assert_eq!(second.bundle_id, first.bundle_id);
    assert_ne!(second.plan_hash, first.plan_hash);

    // Another version was installed while the server compiled.
    let late = recompiled(&mut space, first, &handler(3), "main").unwrap_err();
    assert!(
        late.reason.contains("present_revision: Some(2)"),
        "{late:?}"
    );
    drop(space);
    let space = f.open();
    assert_eq!(space.running(LINEAGE), Some(second));
    assert_eq!(
        space.installations(OWNER).unwrap(),
        [(first.plan_hash, second)]
    );

    // An owner who read the first version has the source that runs, and goes
    // back to its plan. Another save from there would lose that change.
    let mut space = space;
    let mut save_from_first = |id: u8, p: &ExecutablePlan| {
        let condition = SaveCondition::Revision(first.revision);
        let key = [id; 16];
        let request = request(&key, condition);
        let result = save(&mut space, session(OWNER), request, p, "main");
        result.map_err(|error| format!("{error:?}"))
    };
    let Ok(SaveResult::Saved { saved: third, .. }) = save_from_first(3, &handler(1)) else {
        panic!()
    };
    let late = save_from_first(4, &handler(3)).unwrap_err();
    assert!(late.contains("present_revision: Some(3)"), "{late:?}");
    assert_eq!(third.plan_hash, first.plan_hash);
    assert!(space.replaced_by_host(&third));
    assert!(!space.replaced_by_host(&second));
}

/// T-LIFE-32. A server cannot withdraw a statement made in the source.
#[test]
fn a_server_keeps_the_statement_in_the_source() {
    let f = Fixture::new("recompiled-source-statement");
    let mut space = f.create();
    let mut stated = handler(1);
    stated.interface.never_relax = true;
    let running = install(&mut space, 1, &stated, "main");
    let refused = recompiled(&mut space, running, &handler(2), "main").unwrap_err();
    assert!(!refused.for_now);
    assert!(refused.reason.contains("HeldBack"), "{refused:?}");
    assert_eq!(space.running(LINEAGE), Some(running));

    let mut edited = handler(2);
    edited.interface.never_relax = true;
    recompiled(&mut space, running, &edited, "main").unwrap();
}

#[test]
fn a_plan_that_the_server_compiled_can_have_other_writers() {
    let other = HandlerId(8);
    let written_by = |writers: &[HandlerId]| {
        let id = PolicyId(9);
        let mut p = handler(1);
        let edit = p.handlers[&HandlerId(7)].clone();
        p.handlers.insert(other, edit);
        let alternatives = writers
            .iter()
            .map(|writer| PolicyAtom {
                kind: atom_kind::HANDLER,
                parameters: vec![AtomParameter::Int {
                    value: writer.0.into(),
                }],
                guards: Default::default(),
                evidence: Default::default(),
            })
            .collect();
        p.policies.insert(
            id,
            PolicyDef {
                confidentiality: Confidentiality {
                    clauses: Default::default(),
                },
                integrity: IntegrityExpr::None,
                authorship: None,
                represented_principal: None,
                authorized_writers: Some(Confidentiality {
                    clauses: [PolicyClause { alternatives }].into(),
                }),
            },
        );
        let field = p.relations.get_mut(&R).unwrap().fields.get_mut(&F).unwrap();
        field.write_ceiling = Some(id);
        p
    };
    let f = Fixture::new("recompiled-writers");
    let mut space = f.create();
    let first = install(&mut space, 1, &written_by(&[HandlerId(7)]), "main");
    let wider = written_by(&[HandlerId(7), other]);
    // An owner can hold back this change and then let the same build try again.
    let owner = session(OWNER);
    space.set_runtime_updates(owner, LINEAGE, true, 1).unwrap();
    let held = recompiled(&mut space, first, &wider, "main").unwrap_err();
    assert!(held.for_now);
    assert!(held.reason.contains("HeldBack"), "{held:?}");
    assert_eq!(space.running(LINEAGE), Some(first));
    space.set_runtime_updates(owner, LINEAGE, false, 2).unwrap();
    let second = recompiled(&mut space, first, &wider, "main").unwrap();
    // Owners can read what changed.
    let record = space.save_approval(OWNER, second).unwrap().unwrap();
    assert_eq!(record.prior, Some(first.plan_hash.0));
    let WriterChanges::V1(changes) = record.changes;
    assert_eq!(changes.len(), 1);

    let link = space.lineages(OWNER).unwrap()[0].succession[0];
    let plans = [first.plan_hash.0, second.plan_hash.0].concat();
    assert_eq!(link.encode(), [plans.as_slice(), &[2]].concat()[..]);
    assert_eq!(space.compiled_from(second.lineage), Some(first.plan_hash));

    // The comparison with the plan that ran refuses a looser floor.
    let mut open = wider.clone();
    open.policies
        .get_mut(&PolicyId(9))
        .unwrap()
        .authorized_writers = None;
    let refused = recompiled(&mut space, second, &open, "main").unwrap_err();
    assert!(refused.reason.contains("LoosenedIntegrity"), "{refused:?}");
    assert_eq!(space.running(LINEAGE), Some(second));
}

#[test]
fn a_space_keeps_the_last_try_for_the_plan_that_runs() {
    let f = Fixture::new("recompile-entry");
    let mut space = f.create();
    let first = install(&mut space, 1, &handler(1), "main");
    assert_eq!(space.recompile(LINEAGE).unwrap(), None);
    for refused in [None, Some("main.ts does not compile".into())] {
        let entry = Recompile {
            plan: first.plan_hash,
            bundle: first.bundle_id.unwrap(),
            build: "a build".into(),
            starts: 3,
            time_ms: 5,
            refused,
        };
        space.record_recompile(LINEAGE, &entry).unwrap();
        drop(space);
        space = f.open();
        assert_eq!(space.recompile(LINEAGE).unwrap(), Some(entry));
    }

    // A source edit can keep the executable. The new source has no refusal.
    let edited = install(&mut space, 5, &handler(1), "edited");
    assert_eq!(edited.plan_hash, first.plan_hash);
    assert_ne!(edited.bundle_id, first.bundle_id);
    drop(space);
    space = f.open();
    assert_eq!(space.recompile(LINEAGE).unwrap(), None);

    // The entry says nothing of the next plan, also after a removal.
    install(&mut space, 2, &handler(2), "main");
    assert_eq!(space.recompile(LINEAGE).unwrap(), None);
    space.forget(session(OWNER), LINEAGE, 3).unwrap();
    install(&mut space, 4, &handler(1), "main");
    assert_eq!(space.recompile(LINEAGE).unwrap(), None);
}

#[test]
fn an_open_editor_does_not_install_a_removed_pattern_again() {
    let f = Fixture::new("removed-while-edited");
    let mut space = f.create();
    let first = install(&mut space, 1, &handler(1), "main");
    space.forget(session(OWNER), LINEAGE, 105).unwrap();
    let stale = request(&[2; 16], SaveCondition::Revision(first.revision));
    let refused = save(&mut space, session(OWNER), stale, &handler(2), "main");
    assert!(
        matches!(
            refused,
            Err(AdminError::Save(SaveRefusal::Condition {
                present_revision: None
            }))
        ),
        "{refused:?}"
    );
    assert_eq!(space.running(LINEAGE), None);
}

fn add_reference(p: &mut ExecutablePlan, id: InputId, kind: RefKind) {
    let ty = TypeId(p.types.len() as u32);
    p.types.push(TypeDef::Reference { kind });
    p.inputs.insert(
        id,
        InputDef {
            ty,
            kind: InputKind::Reference {
                reads: Default::default(),
                writes: Default::default(),
            },
            default: None,
            requires_integrity: None,
            wish: None,
            scope: None,
        },
    );
}

fn assert_incompatible(s: &mut SpaceInstance, p: &ExecutablePlan) {
    let req = request(&[9; 16], SaveCondition::Revision(1));
    let preview = save(
        s,
        session(OWNER),
        SaveRequest { check: true, ..req },
        p,
        "change",
    )
    .unwrap();
    let SaveResult::Checked(report) = preview else {
        panic!("Expected preview")
    };
    assert!(matches!(
        report.refusal,
        Some(SaveRefusal::Upgrade(
            UpgradeRejection::ConsumerContractBroken(_)
        ))
    ));
    let result = save(s, session(OWNER), req, p, "change");
    assert!(
        matches!(
            result,
            Err(AdminError::Save(SaveRefusal::Upgrade(
                UpgradeRejection::ConsumerContractBroken(_)
            )))
        ),
        "{result:?}"
    );
}

#[test]
fn retained_query_requires_the_same_parameter_id() {
    let f = Fixture::new("query");
    let mut s = f.create();
    let mut p = plan();
    p.types.push(TypeDef::Signature {
        parameters: vec![INT],
        result: ROW,
    });
    add_reference(
        &mut p,
        INPUT,
        RefKind::Query {
            signature: TypeId(3),
        },
    );
    p.types.push(TypeDef::String);
    let query = |n, source| InputKind::Query {
        parameters: vec![
            Parameter {
                id: ParameterId(n),
                ty: INT,
                source: ParameterSource::Caller,
            },
            Parameter {
                id: ParameterId(3),
                ty: TypeId(5),
                source,
            },
        ],
    };
    p.inputs.get_mut(&INPUT).unwrap().kind = query(1, ParameterSource::Locale);
    install(&mut s, 1, &p, "base");
    let link = Binding {
        source: Source::Query {
            target_instance: [8; 32],
            query_id: 5,
            parameters: Default::default(),
        },
        fields: [(F.0, F.0)].into(),
        allow_skip: false,
    };
    s.instantiate(session(OWNER), LINEAGE, &[(INPUT, link)].into(), false, 100)
        .unwrap();
    p.inputs.get_mut(&INPUT).unwrap().kind = query(2, ParameterSource::Locale);
    assert_incompatible(&mut s, &p);
    p.inputs.get_mut(&INPUT).unwrap().kind = query(1, ParameterSource::TimeZone);
    assert_incompatible(&mut s, &p);
}

#[test]
fn retained_reference_allows_an_unused_field_to_change() {
    let f = Fixture::new("unused");
    let mut s = f.create();
    let mut next = install_row_reader(&mut s);
    next.types.push(TypeDef::Row {
        fields: [(F, field(INT)), (FieldId(3), field(BOOL))].into(),
    });
    next.types[3] = TypeDef::Reference {
        kind: RefKind::RowRef {
            row_type: TypeId(4),
        },
    };
    assert_eq!(install(&mut s, 2, &next, "edit").revision, 2);
}

#[test]
fn retained_inbound_link_blocks_removing_the_producer_field() {
    let f = Fixture::new("inbound");
    let mut s = f.create();
    install(&mut s, 1, &plan(), "producer");
    let provider = s
        .instantiate(session(OWNER), LINEAGE, &Default::default(), false, 100)
        .unwrap();
    let mut reader = row_reader();
    reader.header.lineage = LineageId([11; 32]);
    install(&mut s, 2, &reader, "reader");
    let link = row_link(*provider.instance_id.as_bytes());
    s.instantiate(
        session(OWNER),
        reader.header.lineage,
        &[(INPUT, link)].into(),
        false,
        100,
    )
    .unwrap();
    let mut removed = plan();
    stored(&mut removed, &[]);
    assert_incompatible(&mut s, &removed);
}

#[test]
fn retained_instance_requires_compatible_slot() {
    handle_upgrade(Some(INPUT));
}

#[test]
fn retained_verb_requires_compatible_slot() {
    handle_upgrade(Some(InputId(5)));
}

#[test]
fn retained_handles_follow_both_endpoints() {
    handle_upgrade(None);
}

fn captured_handles(
    owned_provider: bool,
) -> (
    Fixture,
    SpaceInstance,
    ExecutablePlan,
    ExecutablePlan,
    Instance,
) {
    use commonfabric_core_ir::identity::Id;
    use commonfabric_core_store::instances::{InstanceSource, VerbSource};
    let f = Fixture::new("handles");
    let mut s = f.create();
    let mut provider = handler(0);
    provider.header.lineage = LineageId([12; 32]);
    let a = install(&mut s, 1, &provider, "provider");
    let parent = if owned_provider {
        Id::from_bytes([24; 32])
    } else {
        s.instantiate(
            session(OWNER),
            provider.header.lineage,
            &Default::default(),
            false,
            100,
        )
        .unwrap()
        .instance_id
    };
    let mut reader = plan();
    let interface = InterfaceId(8);
    reader.interface.requires.insert(
        interface,
        MinimumInterface {
            inputs: Default::default(),
            outputs: Default::default(),
            queries: Default::default(),
            verbs: Default::default(),
            allow_skip: false,
        },
    );
    add_reference(&mut reader, INPUT, RefKind::Instance { interface });
    reader.types.push(TypeDef::Signature {
        parameters: vec![ROW],
        result: INT,
    });
    let verb = InputId(5);
    add_reference(
        &mut reader,
        verb,
        RefKind::Verb {
            signature: TypeId(4),
        },
    );
    let b = install(&mut s, 2, &reader, "reader");
    let child = Instance {
        id: Id::from_bytes([23; 32]),
        owner: Some(Id::from_bytes([24; 32])),
        lineage: LINEAGE,
        plan: b.plan_hash,
    };
    let target = |id: InputId, interface| InstanceSource {
        instance: *parent.as_bytes(),
        provider: a.plan_hash.0,
        consumer: b.plan_hash.0,
        input: id.0,
        interface,
        label: 0,
    };
    let capture = VerbSource {
        target: target(verb, 4),
        handle: [25; 32],
        handler: 7,
        captured_input: 6,
        relation: R.0,
        statement: [24; 32],
        principal: "owner".into(),
        session: vec![1],
    };
    let mut store = s.into_store().unwrap();
    let bindings = [
        (
            INPUT,
            Binding {
                source: Source::Instance(target(INPUT, 8)),
                ..binding(0)
            },
        ),
        (
            verb,
            Binding {
                source: Source::Verb(Box::new(capture)),
                ..binding(0)
            },
        ),
    ]
    .into();
    Sequencer::open(&mut store, BatchLimits::default())
        .unwrap()
        .submit(
            vec![event(100, OWNER)],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                Ok(EventOverlay::new(EventOutcome::Accepted(vec![])))
            },
            BatchOptions {
                coarse_time_ms: 110,
                write_plane: Some(Box::new(|w, _| {
                    if owned_provider {
                        w.create_instance(
                            Instance {
                                id: parent,
                                owner: Some(Id::from_bytes([26; 32])),
                                lineage: provider.header.lineage,
                                plan: a.plan_hash,
                            },
                            &Default::default(),
                        )?;
                    }
                    w.create_instance(child, &bindings)
                })),
                ..Default::default()
            },
        )
        .unwrap();
    (
        f,
        SpaceInstance::open(store, false).unwrap(),
        reader,
        provider,
        child,
    )
}

fn renumber_signature(reader: &mut ExecutablePlan) {
    // A signature number is local to the consumer's type table.
    reader.types.push(reader.types[4].clone());
    reader.types[4] = TypeDef::String;
    reader.types[5] = TypeDef::Reference {
        kind: RefKind::Verb {
            signature: TypeId(6),
        },
    };
}

#[test]
fn branch_provider_save_checks_a_privately_renumbered_capture() {
    let (_fixture, mut s, mut reader, mut provider, _) = captured_handles(false);
    let owner = session(OWNER);
    let base = s.history(OWNER).unwrap().last().unwrap().position;
    let branch = s.branch(owner, base).unwrap();
    renumber_signature(&mut reader);
    provider.types.push(TypeDef::String);
    for (key, plan) in [(3, reader), (4, provider)] {
        let key = [key; 16];
        let req = SaveRequest {
            branch: Some(branch),
            ..request(&key, SaveCondition::Revision(1))
        };
        let result = save(&mut s, owner, req, &plan, "change");
        assert!(
            matches!(result, Ok(SaveResult::Rehearsed(..))),
            "{result:?}"
        );
    }
}

fn handle_upgrade(drop_input: Option<InputId>) {
    let (_fixture, mut s, mut reader, mut provider, child) = captured_handles(false);
    let verb = InputId(5);
    if let Some(id) = drop_input {
        let mut dropped = reader.clone();
        dropped.inputs.remove(&id);
        assert_incompatible(&mut s, &dropped);
        return;
    }
    renumber_signature(&mut reader);
    let next = install(&mut s, 3, &reader, "reader2");
    provider.types.push(TypeDef::String);
    let next_provider = install(&mut s, 4, &provider, "provider2");
    let mut store = s.into_store().unwrap();
    let links = store
        .read(|snapshot| {
            snapshot.authenticated_bindings(Instance {
                plan: next.plan_hash,
                ..child
            })
        })
        .unwrap();
    let Source::Verb(v) = &links[&verb].source else {
        panic!()
    };
    assert_eq!(v.target.interface, 6);
    assert_eq!(v.target.provider, next_provider.plan_hash.0);
    store
        .write(|w| w.claim_verb(child.id, v, "owner", &[1]))
        .unwrap();
}

#[test]
fn rehearsal_checks_the_provider_bound_at_the_fork_after_main_rebinds() {
    use commonfabric_core_exec::upgrade::rehearsal_bindings_fit;
    use commonfabric_core_verify::{
        upgrade::{LockUpgradeInput, UpgradeCheckInput},
        verify_plan,
    };

    let f = Fixture::new("branch-binding");
    let mut s = f.create();
    let owner = session(OWNER);
    let first = extended(true);
    let mut second = first.clone();
    second.header.lineage = LineageId([6; 32]);
    let mut reader = row_reader();
    reader.header.lineage = LineageId([7; 32]);
    install(&mut s, 1, &first, "first");
    install(&mut s, 2, &second, "second");
    install(&mut s, 3, &reader, "reader");
    let a = s
        .instantiate(owner, LINEAGE, &Default::default(), false, 100)
        .unwrap();
    let b = s
        .instantiate(
            owner,
            second.header.lineage,
            &Default::default(),
            false,
            100,
        )
        .unwrap();
    let c = s
        .instantiate(
            owner,
            reader.header.lineage,
            &[(INPUT, row_link(*a.instance_id.as_bytes()))].into(),
            false,
            100,
        )
        .unwrap();
    s.branch(owner, c.created_at_position).unwrap();
    let rebind = |s: &mut SpaceInstance, target: &InstanceView, time| {
        s.bind(
            owner,
            c.instance_id,
            INPUT,
            &row_link(*target.instance_id.as_bytes()),
            time,
        )
        .unwrap();
        s.history(OWNER).unwrap().last().unwrap().position
    };
    let on_second = rebind(&mut s, &b, 101);
    let on_first = rebind(&mut s, &a, 102);
    let latest = rebind(&mut s, &b, 103);
    drop(s);
    let mut s = f.open();
    let branch = s.branches(OWNER).unwrap()[0];
    let mut incompatible = first.clone();
    stored(
        &mut incompatible,
        &[(
            FieldId(3),
            FieldType {
                optional: true,
                ..field(BOOL)
            },
        )],
    );
    let current = verify_plan(&first).unwrap();
    let candidate = verify_plan(&incompatible).unwrap();
    let locks = lock(LINEAGE);
    let input = UpgradeCheckInput::new(
        &current,
        &candidate,
        LockUpgradeInput {
            current: &locks,
            candidate: &locks,
        },
    );
    let fits = |base| rehearsal_bindings_fit(&s, base, &[], &input, |_| None).unwrap();
    assert!(fits(latest));
    assert!(!fits(on_first));
    assert!(fits(on_second));
    let req = SaveRequest {
        branch: Some(branch.branch_id),
        ..request(&[4; 16], SaveCondition::Revision(1))
    };
    assert!(!fits(branch.base_batch));
    let result = save(&mut s, owner, req, &incompatible, "retire");
    assert!(
        matches!(result, Err(AdminError::Save(SaveRefusal::Upgrade(UpgradeRejection::ConsumerContractBroken(id)))) if id == reader.header.lineage),
        "{result:?}"
    );
    assert_eq!(s.branches(OWNER).unwrap()[0].event_count, 0);
    incompatible.header.lineage = second.header.lineage;
    assert!(matches!(
        save(&mut s, owner, req, &incompatible, "unbound"),
        Ok(SaveResult::Rehearsed(..))
    ));
}

#[test]
fn branch_save_preserves_row_owned_handles_at_the_fork() {
    let (_fixture, mut s, reader, _, _) = captured_handles(false);
    let owner = session(OWNER);
    let base = s.history(OWNER).unwrap().last().unwrap().position;
    let branch = s.branch(owner, base).unwrap();
    for id in [INPUT, InputId(5)] {
        let mut dropped = reader.clone();
        dropped.inputs.remove(&id);
        let key = [id.0 as u8; 16];
        let req = SaveRequest {
            branch: Some(branch),
            ..request(&key, SaveCondition::Revision(1))
        };
        let result = save(&mut s, owner, req, &dropped, "drop");
        assert!(
            matches!(
                result,
                Err(AdminError::Save(SaveRefusal::Upgrade(
                    UpgradeRejection::ConsumerContractBroken(LINEAGE)
                )))
            ),
            "{result:?}"
        );
    }
    assert_eq!(s.branches(OWNER).unwrap()[0].event_count, 0);
}

#[test]
fn branch_save_ignores_row_owned_handles_created_after_the_fork() {
    let (_fixture, mut s, mut reader, _, _) = captured_handles(false);
    let owner = session(OWNER);
    let created = s.history(OWNER).unwrap().last().unwrap().position;
    let branch = s.branch(owner, created - 1).unwrap();
    reader.inputs.clear();
    let req = SaveRequest {
        branch: Some(branch),
        ..request(&[6; 16], SaveCondition::Revision(1))
    };
    let result = save(&mut s, owner, req, &reader, "drop");
    assert!(
        matches!(result, Ok(SaveResult::Rehearsed(..))),
        "{result:?}"
    );
}

#[test]
fn rehearsal_refuses_row_owned_handles_when_the_base_is_trimmed() {
    use commonfabric_core_exec::upgrade::rehearsal_bindings_fit;
    use commonfabric_core_verify::{
        upgrade::{LockUpgradeInput, UpgradeCheckInput},
        verify_plan,
    };
    let (_fixture, mut s, reader, _, _) = captured_handles(false);
    let base = s.history(OWNER).unwrap().last().unwrap().position;
    s.branch(session(OWNER), base).unwrap();
    let mut store = s.into_store().unwrap();
    while commonfabric_core_store::log::trim_batch_log(&mut store, base + 1).unwrap() < base + 1 {}
    let s = SpaceInstance::open(store, false).unwrap();
    let plan = verify_plan(&reader).unwrap();
    let locks = lock(LINEAGE);
    let input = UpgradeCheckInput::new(
        &plan,
        &plan,
        LockUpgradeInput {
            current: &locks,
            candidate: &locks,
        },
    );
    assert!(rehearsal_bindings_fit(&s, base, &[], &input, |_| None).is_err());
}

#[test]
fn branch_save_preserves_captures_after_main_deletes_the_owner() {
    // Removing an ancestor retires the provider before its consumer.
    for owned_provider in [false, true] {
        let (fixture, mut s, mut reader, _, child) = captured_handles(owned_provider);
        let removed = if owned_provider {
            commonfabric_core_ir::identity::Id::from_bytes([26; 32])
        } else {
            child.owner.unwrap()
        };
        let owner = session(OWNER);
        let base = s.history(OWNER).unwrap().last().unwrap().position;
        let branch = s.branch(owner, base).unwrap();
        let mut store = s.into_store().unwrap();
        let removal = Sequencer::open(&mut store, BatchLimits::default())
            .unwrap()
            .submit(
                vec![event(101, OWNER)],
                &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                    Ok(EventOverlay::new(EventOutcome::Accepted(vec![])))
                },
                BatchOptions {
                    coarse_time_ms: 120,
                    write_plane: Some(Box::new(|w, _| w.remove_owned(removed))),
                    ..Default::default()
                },
            )
            .unwrap()
            .durable
            .batch;
        assert_eq!(store.read(|s| s.instance(child.id)).unwrap(), None);
        drop(store);

        let mut s = fixture.open();
        let mut compatible = reader.clone();
        reader.inputs.remove(&InputId(5));
        let req = SaveRequest {
            branch: Some(branch),
            ..request(&[6; 16], SaveCondition::Revision(1))
        };
        let result = save(&mut s, owner, req, &reader, "drop");
        assert!(
            matches!(
                result,
                Err(AdminError::Save(SaveRefusal::Upgrade(
                    UpgradeRejection::ConsumerContractBroken(LINEAGE)
                )))
            ),
            "{result:?}"
        );
        assert_eq!(s.branches(OWNER).unwrap()[0].event_count, 0);
        // A compatible edit still rehearses at the fork. Only the branch
        // retains the capture, so main may drop the input.
        renumber_signature(&mut compatible);
        assert!(matches!(
            save(&mut s, owner, req, &compatible, "renumber"),
            Ok(SaveResult::Rehearsed(..))
        ));
        install(&mut s, 7, &reader, "drop");
        let mut store = s.into_store().unwrap();
        let trim = commonfabric_core_store::log::trim_batch_log;
        while trim(&mut store, base).unwrap() < base {}
        assert_eq!(
            store.read(|s| s.retired_endpoint(child.id, base)).unwrap(),
            Some((child, false))
        );
        while trim(&mut store, removal).unwrap() < removal {}
        assert_eq!(
            store.read(|s| s.retired_endpoint(child.id, base)).unwrap(),
            None
        );
        let mut s = SpaceInstance::open(store, false).unwrap();
        assert!(matches!(
            save(&mut s, owner, req, &compatible, "renumber"),
            Err(AdminError::History(
                commonfabric_core_store::history::Error::OutsideHistory { .. }
            ))
        ));
    }
}

/// A repeatable sequence of bounded choices.
struct Choices(u64);

impl Choices {
    fn below(&mut self, bound: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) % bound as u64) as usize
    }
}

/// Adds a type for plain content. The first kinds contain other types.
fn plain_type(types: &mut Vec<TypeDef>, choices: &mut Choices, depth: usize) -> TypeId {
    let first = if depth == 0 { 4 } else { 0 };
    let ty = match first + choices.below(19 - first) {
        0 => {
            let fields = (0..=choices.below(3))
                .map(|id| {
                    let mut field = field(plain_type(types, choices, depth - 1));
                    field.optional = choices.below(3) == 0;
                    (id as u32, field)
                })
                .collect();
            TypeDef::Record { fields }
        }
        1 => {
            let cases = (0..=choices.below(3))
                .map(|id| (id as u32, plain_type(types, choices, depth - 1)))
                .collect();
            TypeDef::Union { cases }
        }
        2 => TypeDef::Array {
            element: plain_type(types, choices, depth - 1),
        },
        3 => {
            let value = plain_type(types, choices, depth - 1);
            if matches!(types[value.0 as usize], TypeDef::Optional { .. }) {
                return value;
            }
            TypeDef::Optional { value }
        }
        4 => TypeDef::Unit,
        5 => TypeDef::Bool,
        6 => TypeDef::Int,
        7 => TypeDef::Number,
        8 => TypeDef::Decimal { scale: 2 },
        9 => TypeDef::String,
        10 => TypeDef::Bytes,
        11 => TypeDef::Time,
        12 => TypeDef::Date,
        13 => TypeDef::Opaque,
        14 => TypeDef::Principal,
        15 => TypeDef::Blob,
        16 => TypeDef::Vector {
            source: VectorSource::Numbers,
        },
        17 => TypeDef::Null,
        _ => TypeDef::Enum {
            cases: [(0, Text::from("a")), (3, Text::from("b"))].into(),
        },
    };
    types.push(ty);
    TypeId(types.len() as u32 - 1)
}

/// Makes a value that nearly always has the given type. `strict` is set when
/// a caller may not supply the value although the store can hold it.
fn plain_value(
    types: &[TypeDef],
    ty: TypeId,
    choices: &mut Choices,
    strict: &mut bool,
) -> Option<Value> {
    use commonfabric_core_store::schema::BlobRef;
    let changed = choices.below(20);
    if changed == 0 {
        return None;
    }
    let ty = if changed == 1 {
        let inner = match types[ty.0 as usize] {
            TypeDef::Optional { value } => value,
            _ => ty,
        };
        // The store takes any bytes for an identity.
        *strict |= matches!(types[inner.0 as usize], TypeDef::Principal);
        TypeId(choices.below(types.len()) as u32)
    } else {
        ty
    };
    let mut child = |ty| plain_value(types, ty, choices, strict);
    Some(match &types[ty.0 as usize] {
        TypeDef::Record { fields } => {
            let mut values: BTreeMap<_, _> = fields
                .iter()
                .filter_map(|(&id, field)| Some((id, child(field.ty)?)))
                .collect();
            if choices.below(20) == 0 {
                values.insert(9, Value::Unit);
            }
            Value::Record(values)
        }
        TypeDef::Union { cases } => {
            let tag = choices.below(cases.len()) as u32;
            let payload = plain_value(types, cases[&tag], choices, strict);
            let unknown = choices.below(20) == 0;
            Value::Union(if unknown { 9 } else { tag }, payload.map(Box::new))
        }
        TypeDef::Array { element } => Value::Array((0..3).map(|_| child(*element)).collect()),
        TypeDef::Optional { value } => return child(*value),
        TypeDef::Bool => Value::Bool(true),
        TypeDef::Int | TypeDef::Time | TypeDef::Date => Value::Int(7),
        TypeDef::Number => Value::Number(0.5f64.to_bits()),
        TypeDef::Decimal { scale } => Value::Decimal {
            coefficient: 12,
            scale: scale + u32::from(choices.below(10) == 0),
        },
        TypeDef::String => Value::text(&Text::from("text")),
        TypeDef::Bytes => Value::Bytes(vec![1]),
        TypeDef::Opaque => Value::Opaque(vec![2]),
        TypeDef::Principal => {
            use commonfabric_core_identity::MlDsa65Did;
            let mut name = MlDsa65Did::from_digest([1; 32]).to_string().into_bytes();
            if choices.below(10) == 0 {
                name.truncate(9);
                *strict = true;
            }
            if choices.below(2) == 0 {
                Value::Text(name)
            } else {
                Value::Opaque(name)
            }
        }
        TypeDef::Blob => Value::Blob(Box::new(BlobRef {
            space: [9; 32],
            hash: [1; 32],
            media_type: "text/plain".into(),
            size: 1,
            upload: None,
        })),
        TypeDef::Vector { .. } => {
            let part = if choices.below(10) == 0 {
                *strict = true;
                f32::NAN
            } else {
                1.0
            };
            Value::Vector(vec![part.to_bits()])
        }
        TypeDef::Enum { .. } => Value::Enum([0, 3, 0, 3, 1][choices.below(5)]),
        _ => Value::Unit,
    })
}

/// A value from a call reaches a row only in a form that the store accepts,
/// and the call refuses only what the store refuses.
#[test]
fn a_supplied_value_is_accepted_exactly_when_the_store_accepts_it() {
    let f = Fixture::new("supplied-values");
    let mut choices = Choices(1);
    let mut p = plan();
    let mut fields = vec![(F, field(INT))];
    for id in 10..90 {
        let mut column = field(plain_type(&mut p.types, &mut choices, 3));
        column.optional = true;
        fields.push((FieldId(id), column));
    }
    stored(&mut p, &fields);
    let mut store = f.store();
    store.install_plan(&p).unwrap();
    let mut row = edit(1).upserts.remove(0).1;
    let mut accepts = |field: FieldId, value: &Value| {
        row.fields = [(F.0, Value::Int(1)), (field.0, value.clone())].into();
        store.write(|w| w.upsert(REL, &row)).is_ok()
    };
    let (mut kept, mut refused) = (0, 0);
    for (field, column) in &fields[1..] {
        for _ in 0..25 {
            let mut strict = false;
            let Some(value) = plain_value(&p.types, column.ty, &mut choices, &mut strict) else {
                continue;
            };
            let ty = &p.types[column.ty.0 as usize];
            if let Some(form) = stored_value(&p, column.ty, &value) {
                kept += 1;
                assert!(accepts(*field, &form), "{ty:?}: {value:?}");
                assert_eq!(stored_value(&p, column.ty, &form), Some(form));
            } else if !strict {
                refused += 1;
                assert!(!accepts(*field, &value), "{ty:?}: {value:?}");
            }
        }
    }
    assert!(kept > 500 && refused > 100, "{kept} {refused}");
}

const LARGE_ROWS: usize = 6_400;
const LARGE_BATCH: usize = 800;
/// Sixteen values of this size stay in the row and fill about two pages.
const NARROW: Texts = Texts {
    fields: 16,
    bytes: 480,
};
/// Each value fills a page of its own outside the row.
const WIDE: Texts = Texts {
    fields: 250,
    bytes: 3_600,
};

#[derive(Clone, Copy)]
struct Texts {
    fields: u32,
    bytes: usize,
}

impl Texts {
    fn row(self, n: usize) -> Row {
        let mut id = [0; 32];
        id[..8].copy_from_slice(&(n as u64 + 1).to_be_bytes());
        let mut fields = BTreeMap::from([(F.0, Value::Int(n as i64))]);
        for field in 0..self.fields {
            let text = format!("{n}/{field}/{}", "x".repeat(self.bytes));
            fields.insert(20 + field, Value::text(&Text::from(text.as_str())));
        }
        Row {
            id,
            partition: 0,
            owner: [11; 32],
            issuer: None,
            labels: Default::default(),
            expiry: None,
            version: 0,
            occurrence: None,
            fields,
            field_labels: Default::default(),
            reference_labels: Default::default(),
            visibility: [(Index::Owner, 0)].into(),
        }
    }

    fn plan(self, indexed: bool) -> ExecutablePlan {
        let mut p = plan();
        let text = TypeId(p.types.len() as u32);
        p.types.push(TypeDef::String);
        let mut fields = vec![(F, field(INT))];
        fields.extend((0..self.fields).map(|n| (FieldId(20 + n), field(text))));
        stored(&mut p, &fields);
        if indexed {
            let keys = [OrderColumn::Field { field: F }, OrderColumn::RowIdentity]
                .map(|column| OrderKey {
                    column,
                    direction: Direction::Ascending,
                })
                .into();
            p.relations
                .get_mut(&R)
                .unwrap()
                .indexes
                .insert(SearchIndexId(1), IndexDef::Ordered { keys });
        }
        p
    }

    fn save(self, s: &mut SpaceInstance, id: u8, indexed: bool) -> Result<SaveResult, AdminError> {
        self.compiled(s.running(LINEAGE), id, indexed, |compiled| {
            let key = [id; 16];
            let request = request(&key, SaveCondition::None);
            s.save(session(OWNER), request, || Ok(compiled))
        })
    }

    /// Runs `work` with the plan that a compiler gave for the source `source`.
    fn compiled<T>(
        self,
        previous: Option<Saved>,
        source: u8,
        indexed: bool,
        work: impl FnOnce(CompiledSave<'_>) -> T,
    ) -> T {
        let p = self.plan(indexed);
        let files = SourceFiles {
            entry: "main.ts".into(),
            modules: [("main.ts".into(), vec![b'a' + source])].into(),
            lock: b"fixed".to_vec(),
        };
        let plans = [SourcePlan {
            plan: &p,
            entry: &files.entry,
            export: "default",
            debug: None,
        }];
        let texts: Vec<_> = (0..self.fields).map(|n| format!("text{n}")).collect();
        let mut names = vec![
            (1, LockScope::Relation, Some("rows")),
            (2, LockScope::Fields(R), Some("amount")),
        ];
        names.extend(
            (20..)
                .zip(&texts)
                .map(|(n, name)| (n, LockScope::Fields(R), Some(name.as_str()))),
        );
        let lock = LockSnapshot::new(LINEAGE, names, BTreeMap::new()).unwrap();
        work(CompiledSave {
            created: Default::default(),
            plans: &plans,
            files: &files,
            compiler_version: "v1",
            lock: &lock,
            previous_lock: previous.map(|saved| (saved.bundle_id, &lock)),
            recompiled: None,
            consumers: &[],
            diagnostics: vec![],
        })
    }

    /// Runs one instance of the plan without the index over `rows` rows.
    fn populated(self, f: &Fixture, rows: usize, batch: usize) -> SpaceInstance {
        let mut s = f.create();
        assert!(matches!(
            self.save(&mut s, 1, false),
            Ok(SaveResult::Saved { .. })
        ));
        s.instantiate(session(OWNER), LINEAGE, &BTreeMap::new(), false, 100)
            .unwrap();
        let mut store = s.into_store().unwrap();
        let mut sequencer = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
        let running = executable_hash(&self.plan(false)).unwrap().0;
        for start in (0..rows).step_by(batch) {
            let event = QueuedEvent {
                plan_hash: running,
                ..event(1_000 + start as u64, OWNER)
            };
            let options = BatchOptions {
                coarse_time_ms: 110,
                ..Default::default()
            };
            sequencer
                .submit(
                    vec![event],
                    &mut |event: &QueuedEvent, _: &mut OverlayView<'_>| {
                        Ok(self.insert(event, batch))
                    },
                    options,
                )
                .unwrap();
        }
        drop(sequencer);
        SpaceInstance::open(store, false).unwrap()
    }

    fn insert(self, event: &QueuedEvent, batch: usize) -> EventOverlay {
        let start = event.ingress as usize - 1_000;
        let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
        overlay.upserts = (start..start + batch).map(|n| (REL, self.row(n))).collect();
        overlay
    }
}

fn active_plans(s: &SpaceInstance) -> Vec<PlanHash> {
    let instances = s.instances(OWNER).unwrap();
    instances
        .into_iter()
        .map(|i| {
            let id = i.instance_id;
            s.store().read(|r| r.instance(id)).unwrap().unwrap().plan
        })
        .collect()
}

#[test]
fn a_save_adds_an_index_to_more_rows_than_one_transaction_can_rewrite() {
    let f = Fixture::new("large-save");
    let copy = Fixture::new("large-save-copy");
    let mut replay = copy.create().into_store().unwrap();
    let mut s = NARROW.populated(&f, LARGE_ROWS, LARGE_BATCH);
    let hash = executable_hash(&NARROW.plan(true)).unwrap();
    let SaveResult::Saved { saved, .. } = NARROW.save(&mut s, 2, true).unwrap() else {
        panic!()
    };
    assert_eq!((saved.revision, saved.plan_hash), (2, hash));
    assert_eq!(active_plans(&s), [hash]);

    s.store()
        .read(|snapshot| {
            let head = snapshot.image_positions()?.batch;
            let mut sequencer = Sequencer::open(&mut replay, Default::default())?;
            for batch in 1..=head {
                sequencer.replay_batch(
                    snapshot,
                    0,
                    batch,
                    &mut |_, event, _| Ok(NARROW.insert(event, LARGE_BATCH)),
                    Default::default(),
                )?;
            }
            Ok(())
        })
        .unwrap();
    drop(s);
    assert!(!replay.reclaim_release(LINEAGE, 1).unwrap(), "tables left");
    drop(replay);
    for path in [&f, &copy] {
        let reopened = path.open();
        assert_eq!(reopened.running(LINEAGE).unwrap().plan_hash, hash);
        assert_eq!(active_plans(&reopened), [hash]);
        for n in [0, 1, LARGE_ROWS - 1] {
            let mut expected = NARROW.row(n);
            expected.visibility.insert(Index::Declared(1), 0);
            let row = reopened
                .store()
                .read(|r| r.get(REL, &expected.id))
                .unwrap()
                .unwrap();
            expected.version = row.version;
            assert_eq!(row, expected);
        }
    }
}

#[test]
fn a_recompiled_plan_that_exceeds_the_commit_limit_is_declined_for_now() {
    let f = Fixture::new("oversized-recompile");
    let mut s = WIDE.populated(&f, 64, 8);
    let first = s.running(LINEAGE).unwrap();
    let result = WIDE.compiled(Some(first), 1, true, |compiled| {
        s.install_recompiled(first, &[77; 32], 120, compiled)
    });
    let declined = result.unwrap().unwrap_err();
    assert!(declined.for_now, "{declined:?}");
    assert_eq!(s.running(LINEAGE), Some(first));
    assert_eq!(active_plans(&s), [first.plan_hash]);
}

#[test]
fn a_save_that_exceeds_the_commit_limit_is_refused_and_keeps_the_running_plan() {
    let f = Fixture::new("oversized-save");
    let mut s = WIDE.populated(&f, 64, 8);
    let first = s.running(LINEAGE).unwrap();
    let result = WIDE.save(&mut s, 2, true);
    assert!(
        matches!(result, Err(AdminError::Save(SaveRefusal::TooLarge))),
        "{result:?}"
    );
    assert!(result.unwrap_err().to_string().contains("commit-pages"));
    assert_eq!(SaveRefusal::TooLarge.class(), ReasonClass::Budget);
    assert_eq!(s.running(LINEAGE), Some(first));
    assert_eq!(active_plans(&s), [first.plan_hash]);
    drop(s);
    let mut s = f.open();
    assert_eq!(s.running(LINEAGE).unwrap().plan_hash, first.plan_hash);
    let SaveResult::Saved { saved: next, .. } = WIDE.save(&mut s, 3, false).unwrap() else {
        panic!()
    };
    assert_eq!(next.revision, 2);
}
