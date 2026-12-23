//! Compiles source across lock baselines and verifies the emitted upgrades.

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, Limits, LockMode, PlanLock, compile_in_process, lock::Edits,
};
use commonfabric_core_ir::plan::{
    ExecutablePlan, FieldId, PolicyClause, RelationId, TemplateNode, atom_kind, decode_executable,
    executable_hash,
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
    compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.into())].into(),
        lock: lock.cloned(),
        edits: Default::default(),
        lock_mode: mode,
        limits: Limits::default(),
    })
}

struct Version {
    lock: PlanLock,
    plan: ExecutablePlan,
}

fn version(source: &str, mode: LockMode, lock: Option<&PlanLock>) -> Version {
    let response = compile(source, mode, lock);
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
    b.lock.check_extends(&a.lock).unwrap();
    let current = verify_plan(&a.plan).unwrap();
    let candidate = verify_plan(&b.plan).unwrap();
    let locks = LockUpgradeInput {
        current: &a.lock.upgrade_snapshot().unwrap(),
        candidate: &b.lock.upgrade_snapshot().unwrap(),
    };
    verify_upgrade(&UpgradeCheckInput::new(&current, &candidate, locks)).unwrap()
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
    assert_eq!(second.changes[1].row_work(), RowWork::RewriteRowHeaders);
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
        &source.replace("answer", "result"),
        LockMode::Check,
        Some(&before.lock),
    );
    let report = upgrade(&before, &after);
    assert!(report.changes.is_empty());
    assert!(!report.kept_sites.is_empty());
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
