//! Checks the developer entry point against the in-process and framed compilers.
#![cfg(not(target_arch = "wasm32"))]

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, LockMode, PlanLock, compile_in_process,
    isolated::{read_frame, write_frame},
};
use commonfabric_core_ir::plan::{PlanHash, decode_plan};
use commonfabric_core_verify::{InstalledPlan, verify_plan_with_imports};
use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_commonfabric-compiler");

#[test]
fn check_tests_compiles_every_scenario_without_running_it() {
    let dir = Temp::new("test-check");
    let entry = dir.0.join("main.test.ts");
    let source = include_str!("fixtures/pattern-test/main.test.ts");
    fs::write(
        dir.0.join("main.tsx"),
        include_str!("fixtures/pattern-test/main.tsx"),
    )
    .unwrap();
    fs::write(&entry, source.replace("votes: 1", "votes: 2")).unwrap();
    let check = |files: &[&Path]| {
        Command::new(BIN)
            .arg("--check-tests")
            .args(files)
            .output()
            .unwrap()
    };
    assert!(!check(&[]).status.success());
    assert!(check(&[&entry]).status.success());
    let second = dir.0.join("second.test.tsx");
    fs::write(&second, source.replace("votes: 1", "votes: false")).unwrap();
    fs::write(&entry, source.replace("votes: 1", "votes: true")).unwrap();
    let failed = check(&[&entry, &second]);
    assert!(!failed.status.success());
    let errors = String::from_utf8_lossy(&failed.stderr);
    assert!(errors.contains("main.test.ts:17:"), "{errors}");
    assert!(errors.contains("second.test.tsx:17:"), "{errors}");
}

/// The learning examples share helpers and build on each other. Other siblings
/// of a test stay outside its bundle.
#[test]
fn check_tests_admits_the_sources_that_learning_examples_share() {
    let dir = Temp::new("test-learn");
    let learn = dir.0.join("patterns/examples/learn");
    let other = dir.0.join("patterns/examples/other");
    let source = include_str!("fixtures/pattern-test/main.test.ts")
        .replace("./main.tsx", "../shared/main.tsx");
    for root in [&learn, &other] {
        fs::create_dir_all(root.join("shared")).unwrap();
        fs::create_dir_all(root.join("first")).unwrap();
        fs::write(
            root.join("shared/main.tsx"),
            include_str!("fixtures/pattern-test/main.tsx"),
        )
        .unwrap();
        fs::write(root.join("first/main.test.ts"), &source).unwrap();
    }
    let check = |root: &Path| {
        Command::new(BIN)
            .arg("--check-tests")
            .arg(root.join("first/main.test.ts"))
            .output()
            .unwrap()
    };
    let admitted = check(&learn);
    assert!(
        admitted.status.success(),
        "{}",
        String::from_utf8_lossy(&admitted.stderr)
    );
    let refused = check(&other);
    assert!(!refused.status.success());
    let errors = String::from_utf8_lossy(&refused.stderr);
    assert!(errors.contains("outside test bundle"), "{errors}");
}

struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("compiler-{name}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn compile(entry: &Path, out: &Path, flags: &[&str]) -> Output {
    Command::new(BIN)
        .arg("--compile")
        .arg(entry)
        .arg("--out-dir")
        .arg(out)
        .args(flags)
        .output()
        .unwrap()
}

fn manifest(out: &Path, output: Output) -> Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&fs::read(out.join("manifest.json")).unwrap()).unwrap()
}

fn frames(out: &Path, artifact: &Value) -> (Vec<u8>, Vec<u8>) {
    let read = |key: &str| fs::read(out.join(artifact[key].as_str().unwrap())).unwrap();
    (read("plan"), read("debug"))
}

#[test]
fn flow_notices_leave_standard_output_for_the_manifest_path() {
    let dir = Temp::new("mixed");
    let out = dir.0.join("compiled");
    let entry = dir.0.join("mixed.tsx");
    fs::write(&entry, r#"import {handler,pattern,type PatternState,type Confidential} from '@commonfabric/pattern-language';
type Team=readonly [{type:'https://commonfabric.org/cfc/atom/User';subject:'alice'}];
type State={secret:Confidential<number,Team>;visible:number;gate:boolean};
const copy=handler<void,State>((_,s)=>{s.visible=s.gate?s.secret:0;});
export const App=pattern((s:PatternState<State>)=>({copy:copy(s)}));"#).unwrap();
    let result = compile(&entry, &out, &[]);
    let notice = String::from_utf8_lossy(&result.stderr);
    assert!(
        notice.contains("notice: mixed.tsx:4:") && notice.contains("[D18]"),
        "{notice}"
    );
    let stdout = String::from_utf8_lossy(&result.stdout);
    assert_eq!(
        Path::new(stdout.trim()),
        out.canonicalize().unwrap().join("manifest.json")
    );
    assert_eq!(manifest(&out, result)["flowNotices"], 1);
}

#[test]
fn a_lookup_that_reads_every_row_is_printed_once_and_is_no_flow_notice() {
    let dir = Temp::new("lookup");
    let out = dir.0.join("compiled");
    let entry = dir.0.join("lookup.tsx");
    fs::write(
        &entry,
        r#"import {handler,pattern,type PatternState,type Default} from '@commonfabric/pattern-language';
type Item={name:string;done:boolean};
type State={items:Default<Item[],[]>;seen:Default<boolean,false>};
const open=(s:State)=>s.items.some((r)=>!r.done);
const look=handler<void,State>((_,s)=>{s.seen=open(s);});
const flip=handler<void,State>((_,s)=>{s.seen=!open(s);});
export const App=pattern((s:PatternState<State>)=>({look:look(s),flip:flip(s)}));"#,
    )
    .unwrap();
    let result = compile(&entry, &out, &[]);
    let printed = String::from_utf8_lossy(&result.stderr);
    assert_eq!(printed.matches("notice: ").count(), 1, "{printed}");
    assert!(
        printed.contains("notice: lookup.tsx:4:") && printed.contains("[LANG-126]"),
        "{printed}"
    );
    assert!(manifest(&out, result).get("flowNotices").is_none());
}

#[test]
fn an_event_without_a_prediction_is_not_counted_as_a_flow_notice() {
    let dir = Temp::new("confirmed");
    let out = dir.0.join("compiled");
    let entry = dir.0.join("names.tsx");
    fs::write(&entry, r#"import {handler,pattern,UI,type PatternState,type Default} from '@commonfabric/pattern-language';
type State={items:Default<{name:string}[],[]>};
const add=handler<void,State>((_,s,ctx)=>{if(ctx.random()<0.5)s.items.push({name:"Ada"});});
export const App=pattern((s:PatternState<State>)=>({[UI]:<button onClick={add(s)}>Add</button>}));"#).unwrap();
    let result = compile(&entry, &out, &[]);
    let notice = String::from_utf8_lossy(&result.stderr);
    assert!(
        notice.contains("notice: names.tsx:4:") && notice.contains("[CLIENT-50]"),
        "{notice}"
    );
    assert!(manifest(&out, result)["flowNotices"].is_null());
}

#[test]
fn lunch_poll_files_match_in_process_and_zero_argument_worker_bytes() {
    let dir = Temp::new("lunch");
    let out = dir.0.join("compiled");
    let entry = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../base/pattern-language/survey/lunch-poll/main.tsx");
    let request = CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), fs::read_to_string(&entry).unwrap())].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    };
    let response = compile_in_process(&request);
    let mut child = Command::new(BIN)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    write_frame(child.stdin.take().unwrap(), &request.encode().unwrap()).unwrap();
    let frame = read_frame(child.stdout.take().unwrap()).unwrap();
    assert!(child.wait().unwrap().success());
    assert_eq!(frame, response.encode().unwrap());
    let CompileResponse::Analyzed {
        executable: Some(plan),
        ..
    } = response
    else {
        panic!()
    };
    let summary = manifest(&out, compile(&entry, &out, &[]));
    assert_eq!(summary["entry"], "main.tsx");
    assert_eq!(
        summary["compilerVersion"],
        commonfabric_core_compiler::VERSION
    );
    assert_eq!(summary["links"], serde_json::json!([]));
    let root = &summary["root"];
    assert_eq!(root["root"], plan.root);
    assert_eq!(
        root["planHash"],
        plan.plan_hash.map(|b| format!("{b:02x}")).concat()
    );
    assert_eq!(root["flows"], plan.flows.len());
    assert_eq!(frames(&out, root), (plan.plan_bytes, plan.debug_frame));
    let lock = out.join(summary["lock"].as_str().unwrap());
    assert_eq!(
        fs::read_to_string(&lock).unwrap(),
        plan.updated_lock.to_json().unwrap()
    );
    let replay = manifest(
        &out,
        compile(&entry, &out, &["--check-lock", lock.to_str().unwrap()]),
    );
    assert_eq!(replay["root"], *root);
}

#[test]
fn follows_only_reachable_imports_and_reconciles_an_explicit_lock() {
    let dir = Temp::new("links");
    let out = dir.0.join("out");
    let entry = dir.0.join("main.tsx");
    let lock = dir.0.join("pattern.lock");
    let file = lock.to_str().unwrap();
    fs::create_dir(dir.0.join("components")).unwrap();
    fs::write(
        dir.0.join("components/index.ts"),
        "export {Label} from '../label';",
    )
    .unwrap();
    fs::write(
        dir.0.join("label.tsx"),
        r#"
import {pattern, type PatternState, UI} from '@commonfabric/pattern-language';
export const Label=pattern((s:PatternState<{name:string}>)=>({[UI]:<p>{s.name}</p>}));
"#,
    )
    .unwrap();
    fs::write(dir.0.join("unused.ts"), "invalid syntax!").unwrap();
    let source = r#"
import {pattern, type PatternState, UI} from '@commonfabric/pattern-language';
import {Label} from './components';
export const Page=pattern((s:PatternState<{name:string}>)=>({[UI]:<Label name={s.name}/>}));
"#;
    fs::write(&entry, source).unwrap();
    let summary = manifest(&out, compile(&entry, &out, &["--init-lock", file]));
    assert_eq!(summary["links"].as_array().unwrap().len(), 1);
    let (child, debug) = frames(&out, &summary["links"][0]);
    let child_plan = decode_plan(&[child.as_slice(), &debug].concat()).unwrap();
    let hash = verify_plan_with_imports(&child_plan.executable, &[])
        .unwrap()
        .hash();
    let installed = InstalledPlan::install_with_imports(&child, hash, &[]).unwrap();
    let (root, debug) = frames(&out, &summary["root"]);
    let plan = decode_plan(&[root.as_slice(), &debug].concat()).unwrap();
    let verified = verify_plan_with_imports(&plan.executable, &[&installed]).unwrap();
    let PlanHash(hash) = verified.hash();
    assert_eq!(
        summary["root"]["planHash"],
        hash.map(|b| format!("{b:02x}")).concat()
    );
    let original = fs::read_to_string(&lock).unwrap();
    let view_id = commonfabric_core_compiler::PlanLock::parse(&original)
        .unwrap()
        .root_view_id()
        .unwrap();
    assert_eq!(summary["rootViewId"], view_id);
    assert!(
        plan.executable.views[&commonfabric_core_ir::plan::ViewId(view_id)]
            .template
            .is_some()
    );
    let copy = dir.0.join("copy.lock");
    let other = dir.0.join("other");
    let independent = manifest(
        &other,
        compile(&entry, &other, &["--init-lock", copy.to_str().unwrap()]),
    );
    assert_ne!(independent["lineage"], summary["lineage"]);
    assert!(
        !compile(&entry, &out, &["--init-lock", file])
            .status
            .success()
    );
    fs::write(&entry, source.replace("{[UI]", "{value:s.name,[UI]")).unwrap();
    let failed = compile(&entry, &out, &["--check-lock", file]);
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("PLAN-11"));
    assert_eq!(fs::read_to_string(&lock).unwrap(), original);
    manifest(&out, compile(&entry, &out, &["--lock", file]));
    let updated = fs::read_to_string(&lock).unwrap();
    assert_ne!(original, updated);
    assert_eq!(
        PlanLock::parse(&updated).unwrap().lineage,
        PlanLock::parse(&original).unwrap().lineage
    );
    manifest(&out, compile(&entry, &out, &["--check-lock", file]));
}

#[test]
fn rejects_invalid_imports_and_conflicting_lock_flags_before_publication() {
    let dir = Temp::new("errors");
    let entry = dir.0.join("main.ts");
    let out = dir.0.join("out");
    for spec in ["./missing", "../outside", "external"] {
        fs::write(&entry, format!("export * from '{spec}';")).unwrap();
        let failure = compile(&entry, &out, &[]);
        assert!(!failure.status.success());
        let message = String::from_utf8_lossy(&failure.stderr);
        assert!(
            message.contains("main.ts:1:") && message.contains("PLAN-3") && message.contains(spec),
            "{message}"
        );
    }
    let failure = compile(&entry, &out, &["--lock", "one", "--init-lock", "two"]);
    assert!(!failure.status.success());
    assert!(String::from_utf8_lossy(&failure.stderr).contains("Usage"));
    assert!(!out.exists());
}

#[test]
fn shared_imports_require_a_containing_source_root() {
    let dir = Temp::new("shared");
    let child = dir.0.join("child");
    fs::create_dir(&child).unwrap();
    let entry = child.join("main.ts");
    fs::write(&entry, "import { pattern, type PatternState } from '@commonfabric/pattern-language'; import { double } from '../lib.ts'; export default pattern((s:PatternState<{n:number}>)=>({value:double(s.n)}));").unwrap();
    fs::write(
        dir.0.join("lib.ts"),
        "export function double(n:number){return n+n;}",
    )
    .unwrap();
    let out = dir.0.join("out");
    assert!(!compile(&entry, &out, &[]).status.success());
    let result = manifest(
        &out,
        compile(&entry, &out, &["--root", dir.0.to_str().unwrap()]),
    );
    assert_eq!(result["entry"], "child/main.ts");
    assert!(
        !compile(&entry, &out, &["--root", out.to_str().unwrap()])
            .status
            .success()
    );
}

#[test]
fn compare_lists_the_differences_and_the_plans_that_no_longer_verify() {
    let dir = Temp::new("compare");
    let entry = dir.0.join("main.tsx");
    let label = |text: &str| {
        let source = format!(
            r#"
import {{pattern, type PatternState, UI}} from '@commonfabric/pattern-language';
export const Label=pattern((s:PatternState<{{name:string}}>)=>({{[UI]:{text}}}));
"#
        );
        fs::write(dir.0.join("label.tsx"), source).unwrap();
    };
    let source = r#"
import {pattern, type PatternState, UI} from '@commonfabric/pattern-language';
import {Label} from './label';
export const Page=pattern((s:PatternState<{name:string}>)=>({[UI]:<Label name={s.name}/>}));
"#;
    fs::write(&entry, source).unwrap();
    let (before, after) = (dir.0.join("before"), dir.0.join("after"));
    label("<p>{s.name}</p>");
    manifest(&before, compile(&entry, &before, &[]));
    label("<p title={s.name}>{s.name}</p>");
    manifest(&after, compile(&entry, &after, &[]));
    let run = |args: &[&Path]| {
        Command::new(BIN)
            .arg("--compare")
            .args(args)
            .output()
            .unwrap()
    };
    let compare = |before: &Path, after: &Path| -> Value {
        let output = run(&[before, after]);
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice(&output.stdout).unwrap()
    };

    let same = compare(&before, &before);
    assert_eq!(same, serde_json::json!({"refused": [], "differences": []}));

    // The page names the label's plan by its hash, which is no difference.
    let changed = compare(&before, &after);
    assert_eq!(changed["refused"], serde_json::json!([]));
    let found = changed["differences"].as_array().unwrap();
    assert!(!found.is_empty());
    for difference in found {
        assert_eq!(difference["plan"], "label.tsx#Label", "{difference}");
    }

    // A later compile without the linked plan, and an earlier one without it.
    let edit = |out: &Path, change: &dyn Fn(&mut Value)| {
        let file = out.join("manifest.json");
        let mut manifest = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        change(&mut manifest);
        fs::write(&file, manifest.to_string()).unwrap();
    };
    edit(&after, &|manifest| {
        manifest["links"] = serde_json::json!([])
    });
    for (x, y) in [(&before, &after), (&after, &before)] {
        let found = compare(x, y);
        let missing = found["differences"].as_array().unwrap().iter();
        let missing: Vec<_> = missing.filter(|d| d["part"] == "linked plan").collect();
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0]["plan"], "label.tsx#Label");
        assert_eq!(missing[0]["urgent"], true);
    }

    // A plan that this build cannot read, and the page that needs it.
    fs::write(before.join("link-0.plan"), "no plan").unwrap();
    let refused = compare(&before, &after);
    let plans = refused["refused"].as_array().unwrap();
    assert_eq!(plans[0]["plan"], "label.tsx#Label");
    assert_eq!(plans[1]["plan"], "entry#Page");

    for args in [&[][..], &[before.as_path()][..]] {
        let failure = run(args);
        assert!(!failure.status.success());
        assert!(String::from_utf8_lossy(&failure.stderr).contains("Usage"));
    }
    assert!(!run(&[&dir.0, &after]).status.success());
}

/// The board makes a card for each new member. Its guest and its drop zone
/// send the same handler a card, but only the guest must name a collection.
#[test]
fn a_guest_and_a_drop_zone_can_send_the_same_handler_a_row() {
    use commonfabric_core_compiler::compile_test_file;
    use commonfabric_core_ir::plan::{EventArgument, TemplateNode, decode_executable};

    let dir = Temp::new("drop-board");
    let root = dir.0.join("patterns/board");
    fs::create_dir_all(root.join("assets/icons")).unwrap();
    fs::write(root.join("assets/icons/card.png"), [255, 0, 1]).unwrap();
    fs::write(root.join("index.html"), "<main></main>").unwrap();
    fs::write(root.join("guest.js"), "// Card list").unwrap();
    fs::write(
        root.join("contract.ts"),
        r#"
export interface Card { count: number }
export interface Contract { inputs: {cards: Card[]}; verbs: {mark: {sourceCell: Card}} }
"#,
    )
    .unwrap();
    fs::write(root.join("board.tsx"), r#"
import { guest, handler, members, onInsert, pattern, type Default, type PatternState, type Principal, UI } from "@commonfabric/pattern-language";
import type { Card, Contract } from "./contract.ts";
type Entry = { role: "sender" | "reader" | "writer" | "owner"; subject?: Principal };
interface State { cards: Default<Card[], []> }
const List = guest<Contract>({document:"./index.html",script:"./guest.js",assets:"./assets"});
const add = handler<Entry, State>((_, s) => { s.cards.push({count: 0}); });
const mark = handler<{sourceCell: Card}, State>(({sourceCell}, s) => {
  if (s.cards.includes(sourceCell)) sourceCell.count = sourceCell.count + 1;
});
export default pattern((s: PatternState<State>) => {
  onInsert(members(), add(s));
  return {count: s.cards.length, [UI]: <main>
    <List cards={s.cards} onMark={mark(s)} />
    <cf-drop-zone oncf-drop={mark(s)}>Mark</cf-drop-zone>
    {s.cards.map(card => <cf-drag-source $cell={card}>{card.count}</cf-drag-source>)}
  </main>};
});
"#).unwrap();
    let test = root.join("board.test.ts");
    fs::write(
        &test,
        r#"
import { test } from "@commonfabric/pattern-language/test";
import Board from "./board.tsx";
export const opened = test("the first member has one card", t => {
  const ada = t.owner("ada");
  const board = Board({});
  return [ada.sees(board.count, 1)];
});
"#,
    )
    .unwrap();

    let compiled = compile_test_file(test).unwrap();
    let board = &compiled.patterns["board.tsx"];
    assert_eq!(board.modules["assets/icons/card.png"], [255, 0, 1]);
    let plan = decode_executable(&board.plans[0].bytes).unwrap();
    assert_eq!(plan.rules.len(), 1);
    let (guest, drop) = plan
        .templates
        .values()
        .find_map(|template| {
            let TemplateNode::Element { children, .. } = &template.root else {
                return None;
            };
            let [
                TemplateNode::Guest { events: guest, .. },
                TemplateNode::Component { events: zone, .. },
                ..,
            ] = children.as_slice()
            else {
                return None;
            };
            Some((
                guest.values().next().unwrap(),
                zone.values().next().unwrap(),
            ))
        })
        .expect("the board shows the guest and the drop zone together");
    assert_eq!(guest.target, drop.target);
    assert!(
        matches!(guest.arguments.values().next(), Some(EventArgument::GuestRow { name, .. }) if name.index_key() == b"sourceCell")
    );
    assert!(
        matches!(drop.arguments.values().next(), Some(EventArgument::Handle { name }) if name.index_key() == b"sourceCell")
    );
}
