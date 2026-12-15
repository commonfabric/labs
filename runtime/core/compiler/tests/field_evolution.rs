//! Compiles source across lock baselines and verifies the emitted upgrades.

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, Limits, LockMode, PlanLock, compile_in_process, lock::Edits,
};
use commonfabric_core_ir::plan::{ExecutablePlan, FieldId, RelationId, decode_executable};
use commonfabric_core_verify::{upgrade::*, verify_plan};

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
        type State = {items:TrustedActionWrite<Default<Item[],[]>,typeof append>};
        const append = handler<{text:string},State>(({text},s)=>{s.items.push({title:text});});
        export const List = pattern((s:PatternState<State>)=>({
            [UI]:<cf-submit-input onSubmit={append(s)}/>
        }));"#;
    let before = version(reviewed, LockMode::Init, None);
    let after = version(
        &reviewed.replace(
            "TrustedActionWrite<Default<Item[],[]>,typeof append>",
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
    let result = verify_upgrade(&UpgradeCheckInput::new(&current, &candidate, locks));
    assert!(
        matches!(result, Err(UpgradeRejection::LoosenedIntegrity(_))),
        "{result:?}"
    );
}
