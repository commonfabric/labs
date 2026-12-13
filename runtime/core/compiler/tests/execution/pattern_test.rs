//! T-LIFE-24 links the native compiler and runner exactly as a CLI does.

use commonfabric_core_compiler::{CompileRequest, LockMode, compile_test_bundle};
use commonfabric_core_workloads::pattern_test::{Report, ResultKind, run_tests};
const MAIN: &str = include_str!("../fixtures/pattern-test/main.tsx");
const TEST: &str = include_str!("../fixtures/pattern-test/main.test.ts");

fn run(main: &str, test: &str, seed: u64, dir: Option<&std::path::Path>) -> Report {
    let req = CompileRequest {
        entry: "main.test.ts".into(),
        modules: [
            ("main.test.ts".into(), test.into()),
            ("main.tsx".into(), main.into()),
        ]
        .into(),
        lock: None,
        lock_mode: LockMode::Init,
        limits: Default::default(),
    };
    run_tests(compile_test_bundle(&req), seed, dir)
}

#[test]
fn counted_once() {
    let report = run(MAIN, TEST, 42, None);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn deterministic_batches_and_offline_store() {
    let report = run(MAIN, TEST, 42, Some("target/debug".as_ref()));
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
    let test = &report.tests[0];
    let path = test.store.as_ref().unwrap();
    let store = commonfabric_core_store::binding::Store::open(path).unwrap();
    let head = store
        .reader()
        .unwrap()
        .read(|s| s.image_positions())
        .unwrap();
    assert!(head.batch > 0);
    assert_eq!(head.batch as usize, test.batch_log.len());
    let space = commonfabric_core_exec::space_instance::SpaceInstance::open(store, true).unwrap();
    assert!(!space.deleted());
    drop(space);
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    let again = run(MAIN, TEST, 42, None);
    let other = run(MAIN, TEST, 43, None);
    assert_eq!(again.kind, ResultKind::Passed, "{again}");
    assert_eq!(other.kind, ResultKind::Passed, "{other}");
    assert!(again.tests[0].store.is_none());
    assert!(
        test.batch_log == again.tests[0].batch_log,
        "batch mismatch at {:?}",
        test.batch_log
            .iter()
            .zip(&again.tests[0].batch_log)
            .position(|(a, b)| a != b)
    );
    assert!(test.batch_log != other.tests[0].batch_log);
}

#[test]
fn diagnostic_reports() {
    let report = run(MAIN, &TEST.replace(".vote,", ".vtoe,"), 9, None);
    assert_eq!(report.kind.exit_code(), 2);
    assert!(report.tests.is_empty());
    assert!(report.to_string().contains("main.test.ts:13:"), "{report}");
    let report = run(&MAIN.replace("votes += 1", "votes += 2"), TEST, 9, None);
    assert_eq!(report.kind.exit_code(), 1, "{report}");
    for part in [
        "seed 9",
        "main.test.ts:17:",
        "ada.sees(tasting.tally",
        "plum",
        "votes: stated 1, read 2",
    ] {
        assert!(report.to_string().contains(part), "{report}");
    }
    assert!(report.json().unwrap().contains("\"line\":17"));
    let predicate = "rows => rows.every(row => row.votes === 2)";
    let report = run(
        MAIN,
        &TEST.replace("[{ name: \"plum\", votes: 1 }]", predicate),
        9,
        None,
    );
    let fail = report.tests[0].failure.as_ref().unwrap();
    assert!(
        fail.detail.contains(predicate) && fail.detail.contains("plum"),
        "{report}"
    );
}

#[test]
fn activation_refusals_and_deadline() {
    for (source, test, part) in [
        (
            MAIN.replace("name: s.draft", "name: \"pear\""),
            TEST.replace(
                "ben.lacks",
                "ada.sees(tasting.flavors, [\"plum\"]), ben.lacks",
            ),
            "pear",
        ),
        (
            MAIN.into(),
            TEST.replace("ben.lacks", "ben.presses"),
            "Add flavor",
        ),
        (
            MAIN.into(),
            TEST.replace("hours: 25", "hours: 23"),
            "committed",
        ),
        (
            MAIN.into(),
            TEST.replace(".refused(\"handler\")", ""),
            "refused handler",
        ),
    ] {
        let report = run(&source, &test, 9, None);
        assert_eq!(report.kind, ResultKind::TestFailed, "{report}");
        assert!(report.to_string().contains(part), "{report}");
    }
    let early = TEST
        .replace("hours: 25", "hours: 23")
        .replace("refused(\"policy\")", "returns(undefined)");
    let report = run(MAIN, &early, 9, None);
    assert_eq!(report.kind.exit_code(), 0, "{report}");
}

#[test]
fn sender_reader_stranger_and_isolation() {
    let test = r#"import {test, including} from "@commonfabric/pattern-language/test";
import Tasting from "./main.tsx";
export const roles=test("roles",t=>{
  const ada=t.owner("ada");
  const reader=t.reader("reader");
  const sender=t.sender("guest");

  const s=Tasting({title:"poll"});
  return [
    t.stranger("outside").sends(s.suggest,{flavor:"pear"}).refused("not-found"),
    reader.sends(s.vote,{flavor:"pear"}).refused("policy"),
    sender.sends(s.vote,{flavor:"fig"}).refused("policy"),
    sender.sends(s.suggest,{flavor:"fig"}),
    reader.sees(s.tally,including([{name:"fig"}])),
    ada.sees(s.flavors,["fig"])
  ];
});
export const fresh=test("new space",t=>{
  const ada=t.owner("ada");
  const s=Tasting({title:"poll"});
  return [ada.sees(s.flavors,[])];
});
"#;
    let report = run(MAIN, test, 5, None);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
    assert_eq!(report.tests.len(), 2);
}

#[test]
fn caller_parameters() {
    let main = r#"import {pattern,type PatternState} from "@commonfabric/pattern-language";
export default pattern((s: PatternState<{title:string}>) => ({
  matches: (params: {name:string}) => params.name === s.title
}));"#;
    let test = r#"import {test} from "@commonfabric/pattern-language/test";
import Query from "./main.tsx";
export const q=test("query",t=>{
  const ada=t.owner("ada");
  const s=Query({title:"poll"});
  return [ada.sees(s.matches,true).given({name:"poll"}), ada.sees(s.matches,false).given({name:"post"})];
});"#;
    let report = run(main, test, 5, None);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
    let report = run(main, &test.replace("name:\"post\"", "name:0"), 5, None);
    assert_eq!(report.kind, ResultKind::CompileFailed);
    assert!(report.to_string().contains("main.test.ts:6:"), "{report}");
}

#[test]
fn event_row_from_previous_step() {
    let main = r#"import {pattern,handler,type PatternState,type Default} from "@commonfabric/pattern-language";
interface Item {name:string}
type State={items:Default<Item[],[]>};
const add=handler<{name:string},State>(({name},s)=>{s.items.push({name});});
const remove=handler<{item:Item},State>(({item},s)=>{
  const row=s.items.find(r=>r===item);
  if(row!==undefined)s.items.remove(row);
});
export default pattern((s: PatternState<State>)=>({
  names:s.items.map(x=>x.name),items:s.items,count:s.items.length,add:add(s),remove:remove(s)
}));"#;
    let test = r#"import {test} from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const remove=test("remove the first row",t=>{
  const ada=t.owner("ada");
  const s=List({});
  return [ada.sends(s.add,{name:"fig"}),ada.sees(s.names,["fig"]),
    ada.sends(s.remove,({read})=>({item:read(s.items)[0]})),ada.sees(s.count,0)];
});"#;
    let report = run(main, test, 5, None);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
    let invalid = run(
        main,
        &test.replace("read(s.items)[0]", r#"{name:"fig"}"#),
        5,
        None,
    );
    assert_eq!(invalid.kind, ResultKind::CompileFailed, "{invalid}");
}

#[test]
fn fault_keeps_the_vm_cause() {
    let main = MAIN.replace("found.votes += 1;", "s.title = s.title.repeat(-1);");
    let report = run(&main, TEST, 10, None);
    assert_eq!(report.kind, ResultKind::TestFailed, "{report}");
    assert!(report.to_string().contains("fault: Range"), "{report}");
}

#[test]
fn named_instances_and_session_fields() {
    let test = r#"import {test,control,button} from "@commonfabric/pattern-language/test";
import Tasting, {type Vote} from "./main.tsx";
export const separate=test("instances",function(t){
  const a=t.owner("ada");
  const b=t.writer("ben");
  const left=Tasting({title:"left"});
  const right=Tasting({title:"right"});
  return [
    a.fills(control("textbox","New flavor",left),({read})=>read(right.title)),
    b.fills(control("textbox","New flavor",left),"other"),
    a.presses(button("Add flavor",left)),
    b.sees(left.flavors,({read})=>[read(right.title)]),
    a.sees(right.flavors,[]),
    a.sees(left.tally,rows=>rows.length===1 && rows.every(row=>row.votes===0))
  ];
});"#;
    let report = run(MAIN, test, 6, None);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn membership_and_delivery_exclude_unreadable_data() {
    let test = r#"import {test} from "@commonfabric/pattern-language/test";
import Vault from "./main.tsx";
export const visibility=test("delivery",t=>{
  const owner=t.owner("ada");
  const p=Vault({secret:7343});
  return [owner.sees(p.amount,1)];
});"#;
    let main = r#"import {pattern,type PatternState,type Confidential} from "@commonfabric/pattern-language";
type Team=readonly [{type:'https://commonfabric.org/cfc/atom/User';subject:'alice'}];
type State={secret:Confidential<number,Team>};
export default pattern((s: PatternState<State>):{amount:Confidential<number,Team>}=>({amount:s.secret}));"#;
    for actor in ["owner", "t.stranger(\"eve\")", "t.sender(\"sam\")"] {
        let report = run(
            main,
            &test.replace("owner.sees", &format!("{actor}.sees")),
            9,
            None,
        );
        assert_eq!(report.kind, ResultKind::TestFailed, "{report}");
        let failure = report.tests[0].failure.as_ref().unwrap();
        assert_eq!(failure.line, 6, "{report}");
        assert!(failure.detail.contains("refused"), "{report}");
        assert!(!report.json().unwrap().contains("7343"));
    }
}
