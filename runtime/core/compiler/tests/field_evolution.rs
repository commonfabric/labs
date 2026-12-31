//! Compiles source across lock baselines and verifies the emitted upgrades.

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, Limits, LockMode, PlanLock, compile_in_process, lock::Edits,
};
use commonfabric_core_ir::plan::{
    ExecutablePlan, ExportOutput, FieldId, LabelExpr, LineageId, PolicyClause, PolicyId,
    RelationId, TemplateNode, Text, atom_kind, decode_executable, executable_hash,
};
use commonfabric_core_verify::{PlanSchema, upgrade::*, verify_plan};

const LIST: &str = r#"
import {pattern,handler,type PatternState,type Default} from '@commonfabric/pattern-language';
type Item = {title:string; priority:Default<number,1>};
type State = {items:Default<Item[],[]>};
const append = handler<{title:string},State>(({title},s)=>{s.items.push({title});});
export const List = pattern((s:PatternState<State>)=>({add:append(s),count:s.items.length}));
"#;

const ITEMS: &str = "entry#List.items";

fn compile(source: &str, mode: LockMode, lock: Option<&PlanLock>) -> CompileResponse {
    compile_with(source, mode, lock, Default::default())
}

fn compile_with(
    source: &str,
    mode: LockMode,
    lock: Option<&PlanLock>,
    edits: BTreeMap<String, Edits>,
) -> CompileResponse {
    compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.into())].into(),
        lock: lock.cloned(),
        edits,
        lock_mode: mode,
        limits: Limits::default(),
    })
}

struct Version {
    lock: PlanLock,
    plan: ExecutablePlan,
}

fn version(source: &str, mode: LockMode, lock: Option<&PlanLock>) -> Version {
    version_with(source, mode, lock, Default::default())
}

fn version_with(
    source: &str,
    mode: LockMode,
    lock: Option<&PlanLock>,
    edits: BTreeMap<String, Edits>,
) -> Version {
    let response = compile_with(source, mode, lock, edits);
    let CompileResponse::Analyzed {
        executable: Some(output),
        ..
    } = response
    else {
        panic!("{response:?}");
    };
    Version {
        lock: output.updated_lock,
        plan: decode_executable(&output.plan_bytes).unwrap(),
    }
}

fn upgrade(a: &Version, b: &Version) -> UpgradePlan {
    check(a, b).unwrap()
}

fn check(a: &Version, b: &Version) -> Result<UpgradePlan, UpgradeRejection> {
    b.lock.check_extends(&a.lock).unwrap();
    let current = verify_plan(&a.plan).unwrap();
    let candidate = verify_plan(&b.plan).unwrap();
    let locks = LockUpgradeInput {
        current: &a.lock.upgrade_snapshot().unwrap(),
        candidate: &b.lock.upgrade_snapshot().unwrap(),
    };
    verify_upgrade(&UpgradeCheckInput::new(&current, &candidate, locks))
}

#[test]
fn t_life_1_local_names_declaration_order_and_format_preserve_lock_bytes_and_sites() {
    let before = version(LIST, LockMode::Init, None);
    let after = version(
        r#"
import {handler,pattern,type Default,type PatternState} from '@commonfabric/pattern-language';
type Model = {items:Default<Entry[],[]>};
type Entry = { priority: Default<number,1>; title:string };
const append = handler<{title:string},Model>(({title},model)=>{
    model.items.push({title});
});
export const List = pattern((state:PatternState<Model>)=>({
    count: state.items.length,
    add: append(state)
}));
"#,
        LockMode::Check,
        Some(&before.lock),
    );
    assert_eq!(
        before.lock.to_json().unwrap(),
        after.lock.to_json().unwrap()
    );
    let report = upgrade(&before, &after);
    assert!(!report.kept_sites.is_empty());
    assert_eq!(
        report.kept_sites.len(),
        before.lock.derived_sites.active.len()
    );
    assert!(report.added_sites.is_empty() && report.retired_sites.is_empty());
    assert!(report.changes.is_empty());
}

#[test]
fn t_life_1_baseline_detects_disappeared_renumbered_swapped_and_moved_reservations() {
    let base = version(LIST, LockMode::Init, None).lock;
    let id = base.relations.active[ITEMS];
    let title = base.fields[&id].active["title"];
    let priority = base.fields[&id].active["priority"];
    let mut broken = base.clone();
    broken.fields.get_mut(&id).unwrap().active.remove("title");
    assert!(broken.check_extends(&base).is_err());
    assert!(
        matches!(compile(LIST,LockMode::Check,Some(&broken)), CompileResponse::Rejected(errors) if errors.iter().any(|e|e.rule=="PLAN-11"))
    );
    broken.handlers.active.insert("moved".into(), title);
    assert!(broken.check_extends(&base).is_err());
    let mut broken = base.clone();
    let fields = &mut broken.fields.get_mut(&id).unwrap().active;
    fields.insert("title".into(), priority);
    fields.insert("priority".into(), title);
    assert!(broken.check_extends(&base).is_err());
    let mut broken = base.clone();
    broken
        .fields
        .get_mut(&id)
        .unwrap()
        .active
        .insert("title".into(), 42);
    assert!(broken.check_extends(&base).is_err());
    let mut broken = base.clone();
    broken.lineage = "ab".repeat(32);
    assert!(broken.check_extends(&base).is_err());
}

#[test]
fn t_life_1_explicit_retirement_prevents_reuse_even_when_the_same_name_returns() {
    let base = version(LIST, LockMode::Init, None).lock;
    let id = base.relations.active[ITEMS];
    let original = base.fields[&id].active["priority"];
    let reduced = LIST.replace("; priority:Default<number,1>", "");
    let retired = version(&reduced, LockMode::Update, Some(&base)).lock;
    retired.check_extends(&base).unwrap();
    assert_eq!(retired.fields[&id].retired, [original]);
    let restored = version(LIST, LockMode::Update, Some(&retired)).lock;
    restored.check_extends(&retired).unwrap();
    assert_ne!(restored.fields[&id].active["priority"], original);
    assert!(base.check_extends(&retired).is_err());
    let mut lost = restored;
    lost.fields.get_mut(&id).unwrap().retired.clear();
    assert!(lost.check_extends(&retired).is_err());
}

#[test]
fn removing_and_adding_a_compatible_field_requires_a_decision() {
    let base = version(LIST, LockMode::Init, None).lock;
    let id = base.relations.active[ITEMS];
    let section = format!("fields/{id}");
    let original = base.fields[&id].active["priority"];
    let mut request = CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), LIST.replace("priority", "rank"))].into(),
        lock: Some(base.clone()),
        lock_mode: LockMode::Update,
        limits: Limits::default(),
        edits: BTreeMap::new(),
    };
    let CompileResponse::Rejected(errors) = compile_in_process(&request) else {
        panic!("unconfirmed replacement compiled");
    };
    assert_eq!(errors[0].rule, "PLAN-11");
    for name in [&section, "priority", "rank"] {
        assert!(errors[0].message.contains(name));
    }
    let mut update = |edits| {
        request.edits.insert(section.clone(), edits);
        let decoded = CompileRequest::decode(&request.encode().unwrap()).unwrap();
        let CompileResponse::Analyzed {
            executable: Some(output),
            ..
        } = compile_in_process(&decoded)
        else {
            panic!("confirmed replacement rejected");
        };
        output.updated_lock.check_extends(&base).unwrap();
        output.updated_lock
    };
    let retired = update(Edits {
        retire: vec!["priority".into()],
        ..Default::default()
    });
    assert_ne!(retired.fields[&id].active["rank"], original);
    assert_eq!(retired.fields[&id].retired, [original]);
    let renamed = update(Edits {
        renames: vec![("priority".into(), "rank".into())],
        ..Default::default()
    });
    assert_eq!(renamed.fields[&id].active["rank"], original);
}

#[test]
fn three_versions_keep_the_renamed_field_then_retire_another_and_tighten_confidentiality() {
    let v1 = version(LIST, LockMode::Init, None);
    let id = v1.lock.relations.active[ITEMS];
    let relation = RelationId(id);
    let priority = v1.lock.fields[&id].active["priority"];
    // Apply the explicit lock edit before compilation, as the rename tool does.
    let mut edited = v1.lock.clone();
    let fields = &mut edited.fields.get_mut(&id).unwrap().active;
    let title = fields.remove("title").unwrap();
    fields.insert("text".into(), title);
    let source = LIST.replace("title", "text").replace(
        "text:string; priority",
        "text:string; rank:Default<number,0>; priority",
    );
    let v2 = version(&source, LockMode::Update, Some(&edited));
    let rank = FieldId(v2.lock.fields[&id].active["rank"]);
    let first = upgrade(&v1, &v2);
    let text = Target::Field(relation, FieldId(title));
    let default = v2.plan.relations[&relation].fields[&rank].default;
    assert!(default.is_some());
    assert_eq!(first.changes.len(), 2);
    assert!(first.changes.contains(&SchemaChange {
        target: text,
        change: Change::Renamed
    }));
    assert!(first.changes.contains(&SchemaChange {
        target: Target::Field(relation, rank),
        change: Change::AddedField {
            default,
            floor: None
        }
    }));
    assert!(
        first
            .changes
            .iter()
            .all(|c| c.row_work() == RowWork::NoRowRewrite)
    );

    let source=source.replace("; priority:Default<number,1>","")
        .replace("type PatternState","type Confidential,type PatternState")
        .replace("text:string; rank", "text:Confidential<string,readonly [{type:'https://commonfabric.org/cfc/atom/User';subject:'alice'}]>; rank");
    let v3 = version(&source, LockMode::Update, Some(&v2.lock));
    let second = upgrade(&v2, &v3);
    assert_eq!(v3.lock.fields[&id].retired, [priority]);
    assert_eq!(
        second.changes,
        [
            SchemaChange {
                target: Target::Field(relation, FieldId(priority)),
                change: Change::RetiredForMaintenance
            },
            SchemaChange {
                target: text,
                change: Change::TightenedConfidentiality
            },
        ]
    );
    assert_eq!(second.changes[1].row_work(), RowWork::NoRowRewrite);
    assert_eq!(first.kept_sites, second.kept_sites);
    assert!(second.retired_sites.is_empty() && second.added_sites.is_empty());
}

#[test]
fn a_recompiled_request_keeps_its_locked_site_and_fixed_response_layout() {
    let source = r#"import {embed, pattern, type PerSpace} from "@commonfabric/pattern-language";
        interface Input { query: PerSpace<string> }
        export const Search = pattern<Input, { waiting: boolean }>(s => {
            const answer = embed({ sink: "encoder", text: s.query });
            return { waiting: answer.pending };
        });"#;
    let before = version(source, LockMode::Init, None);
    let after = version(
        &source
            .replace("s =>", "state =>")
            .replace("s.query", "state.query"),
        LockMode::Check,
        Some(&before.lock),
    );
    let report = upgrade(&before, &after);
    assert!(report.changes.is_empty());
    assert!(!report.kept_sites.is_empty());

    // The constant is part of the name, so the author decides about a new one.
    let source = source.replace("answer", "result");
    let undecided = compile(&source, LockMode::Update, Some(&before.lock));
    assert!(
        matches!(&undecided, CompileResponse::Rejected(errors) if errors.iter().all(|e| e.rule == "PLAN-11")),
        "{undecided:?}"
    );
    let [from, to] = ["answer", "result"].map(|name| {
        let mut names = before.lock.relations.active.keys();
        let old = names.find(|n| n.contains("/const:answer/")).unwrap();
        old.replace("/const:answer/", &format!("/const:{name}/"))
    });
    let renames = Edits {
        renames: vec![(from, to)],
        ..Default::default()
    };
    let edits = [("relations".into(), renames)].into();
    let renamed = version_with(&source, LockMode::Update, Some(&before.lock), edits);
    let report = upgrade(&before, &renamed);
    let changes: Vec<_> = report.changes.into_iter().map(|c| c.change).collect();
    assert_eq!(changes, [Change::Renamed]);
    assert!(report.added_sites.is_empty() && report.retired_sites.is_empty());
}

#[test]
fn t_label_38_upgrade_cannot_drop_the_reviewed_membership_policy() {
    let reviewed = r#"import {pattern,handler,UI,type PatternState,type Default,type TrustedActionWrite} from "@commonfabric/pattern-language";
        type Item = {title:string};
        type State = {items:TrustedActionWrite<Default<Item[],[]>,typeof append,"Append","Room">};
        const append = handler<{text:string},State>(({text},s)=>{s.items.push({title:text});});
        export const List = pattern((s:PatternState<State>)=>({
            [UI]:<cf-submit-input data-ui-pattern="Room" data-ui-event-integrity="Room" data-ui-action="Append" onSubmit={append(s)}/>
        }));"#;
    let before = version(reviewed, LockMode::Init, None);
    let mut legacy = before.plan.clone();
    for writers in legacy
        .policies
        .values_mut()
        .filter_map(|p| p.authorized_writers.as_mut())
    {
        writers.clauses = std::mem::take(&mut writers.clauses)
            .into_iter()
            .map(|clause| PolicyClause {
                alternatives: clause
                    .alternatives
                    .into_iter()
                    .map(|mut atom| {
                        assert_eq!(atom.kind, atom_kind::REVIEWED_HANDLER);
                        atom.parameters.truncate(1);
                        atom
                    })
                    .collect(),
            })
            .collect();
    }
    let TemplateNode::Component { properties, .. } =
        &mut legacy.templates.values_mut().next().unwrap().root
    else {
        panic!()
    };
    properties.retain(|name, _| !name.index_key().starts_with(b"data-ui-"));
    assert!(verify_plan(&legacy).is_err());
    let hash = executable_hash(&legacy).unwrap();
    let stored = PlanSchema::stored(&legacy, hash).unwrap();
    let parent = version(LIST, LockMode::Init, None);
    let root = executable_hash(&parent.plan).unwrap();
    PlanSchema::stored_bundle(&parent.plan, root, &[(hash, legacy.clone())]).unwrap();
    assert!(PlanSchema::stored_bundle(&parent.plan, root, &[(root, legacy.clone())]).is_err());
    let paired = verify_plan(&before.plan).unwrap();
    let lock = before.lock.upgrade_snapshot().unwrap();
    verify_upgrade(&UpgradeCheckInput::new(
        &stored,
        &paired,
        LockUpgradeInput {
            current: &lock,
            candidate: &lock,
        },
    ))
    .unwrap();
    for changed in [
        reviewed.replace("Append", "Archive"),
        reviewed.replace("Room", "Studio"),
        reviewed
            .replace("TrustedActionWrite", "TrustedActionWriteWithIntegrity")
            .replace(r#""Append","Room">"#, r#""Append","Room",["Approved"]>"#)
            .replace(
                r#"data-ui-event-integrity="Room""#,
                r#"data-ui-event-integrity="Approved""#,
            ),
        reviewed
            .replace("type TrustedActionWrite}", "type TrustedActionWrite,type WritePolicyAnyOf}")
            .replace(
                r#"TrustedActionWrite<Default<Item[],[]>,typeof append,"Append","Room">"#,
                r#"WritePolicyAnyOf<Default<Item[],[]>,[TrustedActionWrite<unknown,typeof append,"Append","Room">,TrustedActionWrite<unknown,typeof another,"Append","Room">]>"#,
            )
            .replace("export const List", r#"const another = handler<{text:string},State>(({text},s)=>{s.items.push({title:text});}); export const List"#)
            .replace("[UI]:", "another:another(s),[UI]:"),
    ] {
        let next = version(&changed, LockMode::Update, Some(&before.lock));
        let next_plan = verify_plan(&next.plan).unwrap();
        let snapshot = next.lock.upgrade_snapshot().unwrap();
        let check = |current| {
            verify_upgrade(&UpgradeCheckInput::new(
                current,
                &next_plan,
                LockUpgradeInput {
                    current: &lock,
                    candidate: &snapshot,
                },
            ))
        };
        for current in [&*paired, &stored] {
            let report = check(current).unwrap();
            assert_eq!(writer_changes(current, &next_plan), report.changes);
            let [change] = report.changes.as_slice() else {
                panic!("{changed}: {:?}", report.changes);
            };
            assert_eq!(change.row_work(), RowWork::NoRowRewrite);
            let Change::ReauthorizedWriters { before, after } = &change.change else {
                panic!("{changed}: {change:?}");
            };
            assert_eq!(before.len(), 1);
            assert_eq!(after.len(), if changed.contains("another") { 2 } else { 1 });
            assert!(after.iter().all(|w| matches!(w, WriterBinding::Paired(..))));
        }
    }
    let after = version(
        &reviewed.replace(
            r#"TrustedActionWrite<Default<Item[],[]>,typeof append,"Append","Room">"#,
            "Default<Item[],[]>",
        ),
        LockMode::Update,
        Some(&before.lock),
    );
    let current = verify_plan(&before.plan).unwrap();
    let candidate = verify_plan(&after.plan).unwrap();
    let locks = LockUpgradeInput {
        current: &before.lock.upgrade_snapshot().unwrap(),
        candidate: &after.lock.upgrade_snapshot().unwrap(),
    };
    let result = verify_upgrade(&UpgradeCheckInput::new(
        &stored,
        &candidate,
        LockUpgradeInput {
            current: locks.current,
            candidate: locks.candidate,
        },
    ));
    assert!(
        matches!(result, Err(UpgradeRejection::LoosenedIntegrity(_))),
        "{result:?}"
    );
    let result = verify_upgrade(&UpgradeCheckInput::new(&current, &candidate, locks));
    assert!(
        matches!(result, Err(UpgradeRejection::LoosenedIntegrity(_))),
        "{result:?}"
    );
}

#[test]
fn a_scalar_upgrade_preserves_the_gesture_when_rebinding_a_writer() {
    let source = r#"import {pattern,handler,type PatternState,type WriteAuthorizedBy,type TrustedActionWrite} from "@commonfabric/pattern-language";
        const save=handler<void,{title:string}>((_,s)=>{s.title="saved";});
        type Input={title:WriteAuthorizedBy<string,typeof save>};
        export const App=pattern((s:PatternState<Input>)=>({save:save(s)}));"#;
    let before = version(source, LockMode::Init, None);
    let mut previous = before.plan.clone();
    let handler = *previous.handlers.keys().next().unwrap();
    previous.interface.reviewed_writers.insert(handler);
    let writers = previous
        .policies
        .values_mut()
        .find_map(|p| p.authorized_writers.as_mut())
        .unwrap();
    let mut clause = writers.clauses.pop_first().unwrap();
    let mut atom = clause.alternatives.pop_first().unwrap();
    assert_eq!(atom.kind, atom_kind::HANDLER);
    atom.kind = atom_kind::REVIEWED_HANDLER;
    clause.alternatives.insert(atom);
    writers.clauses.insert(clause);
    let current = PlanSchema::stored(&previous, executable_hash(&previous).unwrap()).unwrap();
    let lock = before.lock.upgrade_snapshot().unwrap();
    let check = |version: &Version| {
        let next = verify_plan(&version.plan).unwrap();
        verify_upgrade(&UpgradeCheckInput::new(
            &current,
            &next,
            LockUpgradeInput {
                current: &lock,
                candidate: &version.lock.upgrade_snapshot().unwrap(),
            },
        ))
    };
    assert!(matches!(
        check(&before),
        Err(UpgradeRejection::LoosenedIntegrity(_))
    ));
    let after = version(
        &source.replace(
            "WriteAuthorizedBy<string,typeof save>",
            r#"TrustedActionWrite<string,typeof save,"Save","Editor">"#,
        ),
        LockMode::Update,
        Some(&before.lock),
    );
    let report = check(&after).unwrap();
    assert_eq!(report.changes.len(), 1);
    assert_eq!(report.changes[0].row_work(), RowWork::NoRowRewrite);
    let replacement = version(
        &source.replace(
            "WriteAuthorizedBy<string,typeof save>",
            r#"TrustedActionWrite<string,typeof save,"Publish","Board">"#,
        ),
        LockMode::Update,
        Some(&after.lock),
    );
    let report = upgrade(&after, &replacement);
    let [
        SchemaChange {
            change: Change::ReauthorizedWriters { before, after },
            ..
        },
    ] = report.changes.as_slice()
    else {
        panic!("{report:?}");
    };
    assert!(matches!(&before[..], [WriterBinding::Paired(_, ui)] if ui.action=="Save"));
    assert!(matches!(&after[..], [WriterBinding::Paired(_, ui)] if ui.action=="Publish"));
}

#[test]
fn changing_writers_preserves_independent_conditions_and_stored_floors() {
    let source = r#"import {pattern,handler,type PatternState,type Cfc,type CurrentPrincipal,
        type WritePolicyAnyOf,type WriteAuthorizedBy,type TrustedActionUiContract,type TrustedActionWrite,
        type AuthoredByCurrentUser,type RequiresIntegrity,type Confidential} from "@commonfabric/pattern-language";
        const a=handler<void,{title:string}>((_,s)=>{s.title="a";});
        const b=handler<void,{title:string}>((_,s)=>{s.title="b";});
        type Input={title:POLICY};
        export const App=pattern((s:PatternState<Input>)=>({a:a(s),b:b(s)}));"#;
    let compare = |prior: &str, next: &str| {
        let before = version(&source.replace("POLICY", prior), LockMode::Init, None);
        let after = version(
            &source.replace("POLICY", next),
            LockMode::Update,
            Some(&before.lock),
        );
        let old = verify_plan(&before.plan).unwrap();
        let new = verify_plan(&after.plan).unwrap();
        let locks = LockUpgradeInput {
            current: &before.lock.upgrade_snapshot().unwrap(),
            candidate: &after.lock.upgrade_snapshot().unwrap(),
        };
        verify_upgrade(&UpgradeCheckInput::new(&old, &new, locks))
    };
    let single = r#"TrustedActionUiContract<WriteAuthorizedBy<string,typeof a>,"Save","Editor">"#;
    let pair = r#"TrustedActionUiContract<WritePolicyAnyOf<string,[WriteAuthorizedBy<unknown,typeof a>, WriteAuthorizedBy<unknown,typeof b>]>,"Save","Editor">"#;
    let inline =
        r#"WritePolicyAnyOf<string,[TrustedActionWrite<unknown,typeof a,"Save","Editor">]>"#;
    let scalar = r#"TrustedActionWrite<string,typeof a,"Save","Editor">"#;
    // With one paired writer, every write requires a gesture (§8.15.12).
    assert!(matches!(
        compare(scalar, "WriteAuthorizedBy<string,typeof a>"),
        Err(UpgradeRejection::LoosenedIntegrity(_))
    ));
    for (a, b) in [(scalar, inline), (inline, scalar)] {
        assert!(compare(a, b).unwrap().changes.is_empty());
    }
    // A lock with an unmarked UI condition keeps that condition when
    // recompiled, even if the source uses the shorthand for a pair.
    let locked = version(&source.replace("POLICY", single), LockMode::Init, None);
    let recompiled = version(
        &source.replace("POLICY", scalar),
        LockMode::Check,
        Some(&locked.lock),
    );
    assert_eq!(locked.plan.policies, recompiled.plan.policies);
    assert!(upgrade(&locked, &recompiled).changes.is_empty());
    let other = single.replace("typeof a", "typeof b");
    for (a, b) in [(single, pair), (pair, single), (single, other.as_str())] {
        let report = compare(a, b).unwrap();
        assert_eq!(report.changes.len(), 1);
        assert_eq!(report.changes[0].row_work(), RowWork::NoRowRewrite);
        let Change::ReauthorizedWriters { before, after } = &report.changes[0].change else {
            panic!("{report:?}");
        };
        assert!(before.iter().chain(after).all(|binding| {
            matches!(binding, WriterBinding::Paired(_, ui) if ui.action == "Save" && ui.trusted_pattern == "Editor")
        }));
    }
    let post = r#"TrustedActionWrite<string,typeof a,"Post","Room">"#;
    // A standalone condition remains independent even on a single writer.
    for next in [
        post.to_owned(),
        // An intermediate update cannot convert the condition to a pair
        // and thereby let a later update discard the condition.
        inline.to_owned(),
        single.replace("Save", "Publish"),
        single.replace("Editor", "Room"),
        single.replace(r#""Editor">"#, r#""Editor",["Other"]>"#),
    ] {
        assert!(
            matches!(
                compare(single, &next),
                Err(UpgradeRejection::LoosenedIntegrity(_))
            ),
            "{next}"
        );
    }
    let removal = r#"TrustedActionWrite<string,typeof b,"Remove","Room">"#;
    let secret = format!(
        "Confidential<{post},readonly [{{type:'https://commonfabric.org/cfc/atom/User';subject:'alice'}}]>"
    );
    assert!(matches!(
        compare(&secret, removal),
        Err(UpgradeRejection::LoosenedConfidentiality(_))
    ));
    for previous in [
        format!("Cfc<{post},{{ownerPrincipal:CurrentPrincipal}}>"),
        format!("AuthoredByCurrentUser<{post}>"),
        format!(r#"RequiresIntegrity<{post},"Approval">"#),
        r#"TrustedActionUiContract<string,"Save","Editor">"#.to_owned(),
    ] {
        assert!(
            matches!(
                compare(&previous, removal),
                Err(UpgradeRejection::LoosenedIntegrity(_))
            ),
            "{previous}"
        );
    }
}

// DATA-34, LIFE-12. A tuple has no field names. A record of the same types
// that the pattern gains elsewhere does not change it.
#[test]
fn a_stored_tuple_is_unchanged_when_the_pattern_gains_a_record_of_the_same_types() {
    let source = |state: &str| {
        format!(
            r#"
import {{pattern,type PatternState}} from '@commonfabric/pattern-language';
type State = {{{state}pair:[number,string]}};
export const Page = pattern((s:PatternState<State>)=>({{pair:s.pair}}));
"#
        )
    };
    let named = "card?:{load:number,name:string};";
    for (old, new) in [
        ("", named),
        (
            named,
            "aaa?:{a:number,b:string};card?:{load:number,name:string};",
        ),
    ] {
        let before = version(&source(old), LockMode::Init, None);
        let after = version(&source(new), LockMode::Update, Some(&before.lock));
        for plan in [&before.plan, &after.plan] {
            let field = plan.interface.outputs.values().next().unwrap();
            let pair = field.fields.values().next().unwrap().ty.ty;
            assert!(
                !plan.interface.record_names.contains_key(&pair),
                "{old} {new}"
            );
        }
        upgrade(&before, &after);
    }
}

/// A private field in the output, under another name.
const HEADING: &str = r#"
import {pattern,type PatternState,type Confidential,type Default} from '@commonfabric/pattern-language';
type Owner = readonly [{type:'https://commonfabric.org/cfc/atom/User';subject:'alice'}];
type Both = readonly [{type:'https://commonfabric.org/cfc/atom/User';subject:'alice'},{type:'https://commonfabric.org/cfc/atom/User';subject:'bob'}];
type State = {title:Confidential<Default<string,''>,Owner>};
export const Page = pattern((s:PatternState<State>):{heading:Confidential<string,Owner>}=>({heading:s.title}));
"#;

/// The lock that version 1 of the compiler made for `HEADING`.
const HEADING_LOCK: &str = r#"{
    "version": 1,
    "lineage": "bcd7fd9d2b4ddc5617503f4d22bf489c6b7520ec3ce05247ec4864efb9b9f507",
    "relations": {"active": {"entry#Page/PerSpace": 3102225286}, "retired": []},
    "fields": {"3102225286": {"active": {"title": 378690614}, "retired": []}},
    "derivedSites": {"active": {"entry#Page.heading/apply": 1406355058}, "retired": []},
    "handlers": {"active": {}, "retired": []},
    "views": {"active": {"entry#Page.heading": 835759431}, "retired": []},
    "templates": {"active": {}, "retired": []},
    "exports": {"active": {
        "input:entry#Page.title": 589641944,
        "output:entry#Page.heading": 2357819107,
        "state:entry#Page.title": 3823565236
    }, "retired": []},
    "policies": {"active": {
        "entry#Page.heading:floor": 1807118748,
        "entry#Page.title:floor": 3489982822
    }, "retired": []}
}"#;

/// Returns the number of clauses in the read floors of the stored field and of
/// the output with this name.
fn reader_clauses(version: &Version, name: &str) -> (Option<usize>, usize) {
    let clauses = |id| version.plan.policies[&id].confidentiality.clauses.len();
    let field = version.lock.fields.iter().find_map(|(&relation, fields)| {
        let id = FieldId(*fields.active.get(name)?);
        version.plan.relations[&RelationId(relation)].fields[&id].floor
    });
    let output = version
        .plan
        .interface
        .outputs
        .values()
        .find(|o| o.name.current.index_key() == name.as_bytes())
        .unwrap();
    let LabelExpr::Declared { policy } = output.label else {
        panic!("{:?}", output.label);
    };
    (field.map(clauses), clauses(policy))
}

#[test]
fn a_new_export_under_the_name_of_a_private_field_extends_an_earlier_lock() {
    let lock = PlanLock::parse(HEADING_LOCK).unwrap();
    let v1 = version(HEADING, LockMode::Check, Some(&lock));
    assert_eq!(v1.lock, lock);

    let source = HEADING
        .replace("Owner>}=>", "Owner>;title:Confidential<string,Both>}=>")
        .replace("{heading:s.title}", "{heading:s.title,title:s.title}");
    let v2 = version(&source, LockMode::Update, Some(&lock));
    let mut policies = v2.lock.policies.active.clone();
    assert!(policies.remove("output:entry#Page.title:floor").is_some());
    assert_eq!(policies, lock.policies.active);
    assert_eq!(reader_clauses(&v2, "title"), (Some(1), 2));
    assert_eq!(reader_clauses(&v2, "heading"), (None, 1));
    assert_eq!(upgrade(&v1, &v2).changes, []);

    // The output keeps its name in the lock when the field goes.
    let source = source
        .replace("State = {title:", "State = {text:")
        .replace("s.title", "s.text");
    let mut edited = v2.lock.clone();
    let fields = &mut edited.fields.values_mut().next().unwrap().active;
    let id = fields.remove("title").unwrap();
    fields.insert("text".into(), id);
    for scope in [&mut edited.exports, &mut edited.policies] {
        for (name, id) in std::mem::take(&mut scope.active) {
            let name = match name.as_str() {
                "input:entry#Page.title" => "input:entry#Page.text".into(),
                "state:entry#Page.title" => "state:entry#Page.text".into(),
                "entry#Page.title:floor" => "entry#Page.text:floor".into(),
                _ => name,
            };
            scope.active.insert(name, id);
        }
    }
    let v3 = version(&source, LockMode::Check, Some(&edited));
    assert_eq!(v3.lock, edited);
    assert_eq!(reader_clauses(&v3, "title"), (None, 2));
}

#[test]
fn a_new_private_field_cannot_take_the_name_of_an_earlier_private_output() {
    let source = HEADING
        .replace("title:Confidential<Default", "text:Confidential<Default")
        .replace(
            "heading:Confidential<string,Owner>",
            "title:Confidential<string,Both>",
        )
        .replace("heading:s.title", "title:s.text");
    let v1 = version(&source, LockMode::Init, None);
    assert_eq!(
        v1.lock.policies.active.keys().collect::<Vec<_>>(),
        ["entry#Page.text:floor", "entry#Page.title:floor"]
    );
    let both = source.replace(
        "State = {",
        "State = {title:Confidential<Default<string,''>,Owner>;",
    );
    let CompileResponse::Rejected(errors) = compile(&both, LockMode::Update, Some(&v1.lock)) else {
        panic!("the lock cannot name both policies");
    };
    assert_eq!(errors[0].rule, "PLAN-10");
    assert_eq!(errors[0].line, 6);
    assert!(errors[0].message.contains("stored field `title`"));

    // Without an earlier lock, each policy gets its own name.
    let fresh = version(&both, LockMode::Init, None);
    assert_eq!(reader_clauses(&fresh, "title"), (Some(1), 2));
    let renamed = both.replace("State = {title:", "State = {name:");
    let v2 = version(&renamed, LockMode::Update, Some(&v1.lock));
    assert_eq!(upgrade(&v1, &v2).changes.len(), 1);
}

#[test]
fn an_earlier_lock_keeps_the_policy_name_of_an_output_beside_a_public_field() {
    let source = HEADING
        .replace(
            "Confidential<Default<string,''>,Owner>",
            "Default<string,''>",
        )
        .replace("heading", "title");
    let current = version(&source, LockMode::Init, None);
    assert_eq!(
        current.lock.policies.active.keys().collect::<Vec<_>>(),
        ["output:entry#Page.title:floor"]
    );
    let mut lock = current.lock.clone();
    let id = lock.policies.active.remove("output:entry#Page.title:floor");
    let name = "entry#Page.title:floor".to_owned();
    lock.policies.active.insert(name, id.unwrap());
    let replayed = version(&source, LockMode::Check, Some(&lock));
    assert_eq!(replayed.lock, lock);
    assert_eq!(replayed.plan, current.plan);
}

/// XSPACE-37. An instance that reads the output `list` of the first version
/// stays bound to the second one if the order or the numbers of the plan
/// change, and not if the rows get their identity in another way.
#[test]
fn an_upgrade_keeps_the_row_identity_of_a_list_that_another_instance_reads() {
    let source = |before: &str, list: &str| {
        format!(
            r#"
import {{pattern,type PatternState,type Default}} from '@commonfabric/pattern-language';
type Item = {{title:string; kind:string; at:number}};
export const List = pattern((s:PatternState<{{items:Default<Item[],[]>; more:Default<Item[],[]>}}>)=>({{
    {before} list:{list}
}}));
"#
        )
    };
    let keeps = |old: &str, new: &str| {
        let before = version(old, LockMode::Init, None);
        let after = version(new, LockMode::Update, Some(&before.lock));
        let bound = verify_plan(&before.plan).unwrap();
        let next = verify_plan(&after.plan).unwrap();
        let columns = |(id, output): (&_, &ExportOutput)| {
            let named = output.name.current == Text::from("list");
            named.then(|| (*id, output.fields.keys().copied().collect()))
        };
        let outputs = before.plan.interface.outputs.iter();
        let views: BTreeMap<_, _> = outputs.filter_map(columns).collect();
        assert_eq!(views.len(), 1);
        let contract = ConsumerContract {
            consumer: LineageId([9; 32]),
            bound: &bound,
            verbs: Default::default(),
            views,
            read: Default::default(),
            queries: Default::default(),
        };
        assert!(contract.accepts(&bound));
        contract.accepts(&next)
    };
    // Each of these moves the numbers of types, constants or functions.
    let edits = [
        "",
        "about:'seven',",
        "count:s.items.filter(i=>i.at>41).length,",
        "kinds:[...new Set(s.items.map(i=>i.kind))],",
        "ats:s.items.filter(i=>i.at>41).map(i=>({at:i.at,n:7})),",
    ];
    let titles = "s.items.map(i=>i.title)";
    let sorted = "s.items.toSorted((a,b)=>(a.at>5?0:1)-(b.at>5?0:1)).map(i=>i.title)";
    let window = "s.items.map(r=>({at:r.at,title:r.title})).toSorted((a,b)=>b.at-a.at).slice(0,3)";
    let distinct = "[...new Set(s.items.map(i=>i.title))]";
    let ordered = "[...new Set(s.items.map(i=>i.title))].toSorted((a,b)=>a<b?-1:1)";
    let both = "[...s.items,...s.more].map(i=>i.title)";
    let some = "s.items.filter(i=>i.kind==='x').map(i=>i.title)";
    // Its columns do not depend on the key.
    let newest = "[...new Set(s.items.map(i=>i.kind))]
        .map(k=>s.items.filter(i=>i.kind===k).toSorted((a,b)=>b.at-a.at)[0])";
    let mut wrong = vec![];
    for (old, new, expected) in [
        (titles, titles.to_owned(), true),
        // The label of a title names the stored field that it comes from.
        (titles, titles.replace("items", "more"), false),
        (titles, both.to_owned(), false),
        (
            both,
            both.replace("s.items", "s.items.toSorted((a,b)=>b.at-a.at)"),
            true,
        ),
        (titles, sorted.to_owned(), true),
        (sorted, sorted.replace("at>5", "at>9"), true),
        (sorted, titles.to_owned(), true),
        (window, window.to_owned(), true),
        (window, window.replace("b.at-a.at", "a.at-b.at"), true),
        (distinct, ordered.to_owned(), true),
        (ordered, ordered.replace("a<b", "a>b"), true),
        (ordered, ordered.replace("i.title", "i.kind"), true),
        (titles, distinct.to_owned(), false),
        (distinct, titles.to_owned(), false),
        (distinct, distinct.replace("i.title", "i.at"), false),
        // Only the identity of the rows differs in the rest.
        (some, both.to_owned(), true),
        (both, some.to_owned(), true),
        (both, distinct.to_owned(), false),
        (distinct, both.to_owned(), false),
        (newest, newest.replace("i.kind", "i.title"), true),
        (newest, newest.replace("i.kind", "i.at"), false),
    ] {
        for before in edits {
            if keeps(&source("", old), &source(before, &new)) != expected {
                wrong.push((expected, old, before, new.clone()));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A known exception to LIFE-2 and not the wanted result. Only a lock from an
/// earlier compiler holds the shorter name for the output.
#[test]
fn a_public_field_that_becomes_private_takes_the_policy_name_of_an_earlier_output() {
    let private = HEADING
        .replace(
            "heading:Confidential<string,Owner>",
            "title:Confidential<string,Both>",
        )
        .replace("heading:s.title", "title:s.title");
    let public = private.replace(
        "Confidential<Default<string,''>,Owner>",
        "Default<string,''>",
    );
    let (short, own) = ("entry#Page.title:floor", "output:entry#Page.title:floor");
    let mut lock = version(&public, LockMode::Init, None).lock;
    let id = lock.policies.active.remove(own).unwrap();
    lock.policies.active.insert(short.into(), id);
    let v1 = version(&public, LockMode::Check, Some(&lock));
    let v2 = version(&private, LockMode::Update, Some(&lock));
    let moved = v2.lock.policies.active[own];
    assert_eq!(v2.lock.policies.active[short], id);
    assert_ne!(moved, id);
    // Both still have the readers that the source declares for them, the
    // output under its new number.
    let clauses = |v: &Version, id| v.plan.policies[&PolicyId(id)].confidentiality.clauses.len();
    assert_eq!(reader_clauses(&v1, "title"), (None, 2));
    assert_eq!(reader_clauses(&v2, "title"), (Some(1), 2));
    assert_eq!([clauses(&v2, id), clauses(&v2, moved)], [1, 2]);
    // The check compares the readers and not the numbers, so it reports only
    // that the field became private.
    let changes = upgrade(&v1, &v2).changes;
    assert!(
        matches!(
            &changes[..],
            [SchemaChange {
                target: Target::Field(..),
                change: Change::TightenedConfidentiality
            }]
        ),
        "{changes:?}"
    );
}

#[test]
fn an_installed_page_can_start_to_wish_for_a_list_of_records() {
    let source = |field: &str| {
        format!(
            r#"
import {{pattern,type Default,type PatternState,type Wish}} from '@commonfabric/pattern-language';
interface Tag {{text:string}}
export const Page = pattern((s:PatternState<{{note:Default<string,"">;{field}}}>)=>({{note:s.note}}));
"#
        )
    };
    let first = version(&source(""), LockMode::Init, None);
    for wish in [
        r#"tags:Wish<Tag[],"space","tags">"#,
        r#"tags?:Wish<Tag[],"space","tags">"#,
        r#"tags:Wish<{text:string;size:number}[],"space","tags">"#,
    ] {
        let next = version(&source(wish), LockMode::Update, Some(&first.lock));
        upgrade(&first, &next);
    }
    // A value that the page stores still needs a default.
    let given = version(&source("tags:string"), LockMode::Update, Some(&first.lock));
    assert!(matches!(
        check(&first, &given),
        Err(UpgradeRejection::MissingDefault(_))
    ));
}

/// A page that creates notes. A note has a private field, a list and handlers.
const BOARD: &str = r#"
import {handler,pattern,type Confidential,type Default,type InstanceRef,type JSX,type PatternState,type Verb,UI} from "@commonfabric/pattern-language";
type Owner = readonly [{type:"https://commonfabric.org/cfc/atom/User"; subject:"did:example:owner"}];
interface Shown {
    title:string; secret:Confidential<string,Owner>; hide:Verb<void>; add:Verb<void>;
    texts:{text:string}[]; [UI]:JSX.Element;
}
interface Bare {}
type Line = {text:string; rank:Default<number,0>};
type NoteInput = {title:Default<string,"Note">; secret:Confidential<Default<string,"unset">,Owner>; lines:Default<Line[],[]>};
const hide = handler<void,Pick<NoteInput,"secret">>((_,s)=>{ s.secret = "hidden"; });
const add = handler<void,Pick<NoteInput,"lines">>((_,s)=>{ s.lines.push({text:"added line", rank:9}); });
export const Note = pattern<NoteInput,Shown>((s:PatternState<NoteInput>)=>({
    title:s.title, secret:s.secret, hide:hide(s), add:add(s),
    texts:s.lines.map(line=>({text:line.text})),
    [UI]: <article><h1>{s.title}</h1>{s.lines.map(line=><p>{line.text}</p>)}</article>
}));
type Board = {notes:Default<{name:string; piece:InstanceRef<Bare>}[],[]>};
const make = handler<void,Board>((_,s)=>{
    const name = s.notes.length === 0 ? "first" : "second";
    const piece:InstanceRef<Bare> = Note({title:name, lines:[{text:`${name} line`, rank:7}]});
    s.notes.push({name, piece});
});
export const Page = pattern((s:PatternState<Board>)=>({
    make:make(s), [UI]: <main>{s.notes.map(n=><p>{n.name}</p>)}</main>
}));
"#;

/// The versions of the created pattern in two bundles, compared as a save does.
fn upgrade_created(edited: &str) -> Result<Vec<SchemaChange>, UpgradeRejection> {
    let note = |source: &str, mode, lock: Option<&PlanLock>| {
        let response = compile(source, mode, lock);
        let CompileResponse::Analyzed {
            executable: Some(output),
            ..
        } = response
        else {
            panic!("{response:?}");
        };
        let link = output
            .links
            .iter()
            .find(|link| link.root.ends_with("#Note"));
        let plan = decode_executable(&link.unwrap().plan_bytes).unwrap();
        (output.updated_lock, plan)
    };
    let (before, old) = note(BOARD, LockMode::Init, None);
    let (after, new) = note(edited, LockMode::Update, Some(&before));
    let (old, new) = (verify_plan(&old).unwrap(), verify_plan(&new).unwrap());
    let locks = LockUpgradeInput {
        current: &before.upgrade_snapshot().unwrap(),
        candidate: &after.upgrade_snapshot().unwrap(),
    };
    let mut input = UpgradeCheckInput::new(&old, &new, locks);
    input.created = true;
    verify_upgrade(&input).map(|plan| plan.changes)
}

/// The page refers to its notes through an interface. A note's `[UI]` for the
/// page has the number of that interface, which the lock keeps with the exports.
#[test]
fn a_created_pattern_is_compared_with_its_own_earlier_version() {
    assert_eq!(upgrade_created(BOARD), Ok(vec![]));
    let edit = |parts: &[(&str, &str)]| {
        parts.iter().fold(BOARD.to_owned(), |source, (from, to)| {
            assert_eq!(source.matches(from).count(), 1, "{from}");
            source.replace(from, to)
        })
    };
    let toned = edit(&[
        (
            "type Line = {",
            r#"type Line = {tone:Default<string,"calm">; "#,
        ),
        ("({text:line.text})", "({text:line.text+line.tone})"),
    ]);
    let changes = upgrade_created(&toned).unwrap();
    let added = |c: &SchemaChange| {
        matches!(
            c.change,
            Change::AddedField {
                default: Some(_),
                ..
            }
        )
    };
    assert!(changes.len() == 1 && added(&changes[0]), "{changes:?}");
    let retyped = edit(&[
        ("rank:Default<number,0>", r#"rank:Default<string,"low">"#),
        ("rank:9", r#"rank:"nine""#),
        ("rank:7", r#"rank:"seven""#),
    ]);
    let refused = upgrade_created(&retyped);
    assert!(
        matches!(
            refused,
            Err(UpgradeRejection::IncompatibleTypeWithoutMigration(_))
        ),
        "{refused:?}"
    );
    let owned = edit(&[
        ("type NoteInput = {", "type NoteInput = {maker:string; "),
        ("Note({title:name,", "Note({maker:name, title:name,"),
    ]);
    let refused = upgrade_created(&owned);
    assert!(
        matches!(refused, Err(UpgradeRejection::MissingInput(_))),
        "{refused:?}"
    );
    let public = edit(&[
        (
            r#"secret:Confidential<Default<string,"unset">,Owner>"#,
            r#"secret:Default<string,"unset">"#,
        ),
        ("secret:Confidential<string,Owner>", "secret:string"),
    ]);
    let refused = upgrade_created(&public);
    assert!(
        matches!(refused, Err(UpgradeRejection::LoosenedConfidentiality(_))),
        "{refused:?}"
    );
}
