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

#[test]
fn reviewed_chain_checks_each_copy_before_publication() {
    let main = r#"import {pattern, handler, type PatternState, type Default, type TrustedActionWrite, type TrustedActionWriteWithIntegrity, type TrustedActionUiContract, type RequiresIntegrity, type Cfc, type CurrentPrincipal} from "@commonfabric/pattern-language";
    type State = {
        saved: Cfc<TrustedActionWrite<Default<string,"">,typeof save,"Save","SaveSurface">,{ownerPrincipal:CurrentPrincipal}>;
        receipt: TrustedActionUiContract<Default<string,"">,"Save","SaveSurface">;
        reviewed: TrustedActionWriteWithIntegrity<RequiresIntegrity<Default<string,"">,["SaveSurface"]>,typeof review,"Review","ReviewSurface",["ReviewSurface","Rendered"]>;
        published: TrustedActionWrite<RequiresIntegrity<Default<string,"">,["ReviewSurface","Rendered"]>,typeof publish,"Publish","PublishSurface">;
        attempts: Default<number,0>;
    };
    const save = handler<{title:string},State>((e,s)=>{s.attempts+=1;s.receipt=e.title;s.saved=e.title;});
    const review = handler<{},State>((_,s)=>{s.reviewed=s.saved;});
    const publish = handler<{},State>((_,s)=>{s.published=s.reviewed;});
    export default pattern((s:PatternState<State>)=>({save:save(s),review:review(s),publish:publish(s),published:s.published,attempts:s.attempts,receipt:s.receipt}));"#;
    let test = r#"import {test} from "@commonfabric/pattern-language/test";
    import App from "./main.tsx";
    export const chain=test("reviewed edits", t=>{
      const a=t.owner("a");
      const b=t.writer("b");
      const s=App({});
      return [
        b.reviews(s.save,{title:"not mine"},"Save","SaveSurface",["SaveSurface"]).refused("policy"),
        a.sends(s.save,{title:"unsigned"}).refused("policy"),
        a.reviews(s.save,{title:"wrong action"},"Other","SaveSurface",["SaveSurface"]).refused("evidence"),
        a.reviews(s.save,{title:"wrong surface"},"Save","Other",["SaveSurface"]).refused("evidence"),
        a.sees(s.attempts,0),
        a.sees(s.receipt,""),
        a.reviews(s.save,{title:"draft"},"Save","SaveSurface",["SaveSurface"]),
        a.sees(s.attempts,1),
        a.sees(s.receipt,"draft"),
        a.reviews(s.publish,{},"Publish","PublishSurface",["PublishSurface"]).refused("not-found"),
        a.reviews(s.review,{},"Review","ReviewSurface",["ReviewSurface"]).refused("evidence"),
        a.reviews(s.review,{},"Review","ReviewSurface",["Rendered","ReviewSurface"]).refused("evidence"),
        a.reviews(s.review,{},"Review","ReviewSurface",["ReviewSurface","Rendered"]),
        a.reviews(s.publish,{},"Publish","PublishSurface",["PublishSurface"]),
        a.sees(s.published,"draft")
      ];
    });"#;
    let report = run(main, test, 42, None);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn owner_and_certified_writer_are_independent() {
    let main = r#"import {pattern, handler, type PatternState, type Default, type Cfc, type CurrentPrincipal, type AddIntegrity, type WriteAuthorizedBy, type RequiresIntegrity} from "@commonfabric/pattern-language";
    type State = {
        role: Cfc<WriteAuthorizedBy<AddIntegrity<Default<string,"">,"project-admin">,typeof grant>,{ownerPrincipal:CurrentPrincipal}>;
        used: RequiresIntegrity<Default<string,"">,["project-admin"]>;
        fixed: Cfc<Default<string,"">,{ownerPrincipal:"another-owner"}>;
    };
    const grant=handler<{},State>((_,s)=>{s.role="admin"});
    const other=handler<{},State>((_,s)=>{s.role="other"});
    const use=handler<{},State>((_,s)=>{s.used=s.role});
    const mix=handler<{suffix:string},State>((e,s)=>{s.used=s.role+e.suffix});
    const fixed=handler<{},State>((_,s)=>{s.fixed="fixed"});
    export default pattern((s:PatternState<State>)=>({grant:grant(s),other:other(s),use:use(s),mix:mix(s),fixed:fixed(s),role:s.role,used:s.used}));"#;
    let test = r#"import {test} from "@commonfabric/pattern-language/test";
    import App from "./main.tsx";
    export const permissions=test("owner",t=>{
        const a=t.owner("a");
        const b=t.writer("b");
        const c=t.owner("c");
        const s=App({});
        return [
            b.sends(s.grant,{}).refused("policy"),
            c.sends(s.grant,{}).refused("policy"),
            a.sends(s.other,{}).refused("policy"),
            a.sees(s.role,""),
            a.sends(s.use,{}).refused("policy"),
            a.sends(s.grant,{}),
            a.sends(s.fixed,{}).refused("policy"),
            b.sends(s.mix,{suffix:"!"}).refused("policy"),
            b.sends(s.use,{}),
            a.sees(s.used,"admin")
        ];
    });"#;
    let report = run(main, test, 42, None);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn active_admin_role_certifies_only_the_authorized_assignment() {
    let admin = include_str!("../../../../../patterns/system/cfc/admin/mod.ts");
    let begin = admin.find("export interface AdminRoleAssignment").unwrap();
    let end = admin
        .find("export interface AdminRegistryStoredValue")
        .unwrap();
    let main = [
        r#"import {pattern,handler,type Writable,type PatternState,type AddIntegrity,type WriteAuthorizedBy,type RequiresIntegrity} from "@commonfabric/pattern-language";
        type Profile={name:string};
        type AdminSubject=Profile;"#,
        &admin[begin..end],
        r#"type State = {
            input:Writable<AdminRoleAssignment<Profile>>;
            role:Writable<WriteAuthorizedBy<ActiveAdminRole<Profile,"project-admin">,typeof grant>>;
            used:Writable<RequiresIntegrity<AdminRoleAssignment<Profile>,["project-admin"]>>;
        };
        const grant=handler<{},State>((_,s)=>{s.role.set(s.input.get())});
        const fake=handler<{},State>((_,s)=>{s.role.set(s.input.get())});
        const use=handler<{},State>((_,s)=>{s.used.set(s.role.get())});
        export default pattern((s:PatternState<State>)=>({grant:grant(s),fake:fake(s),use:use(s),display:s.used.get().displayName}));"#,
    ].concat();
    let test = r#"import {test} from "@commonfabric/pattern-language/test";
    import App from "./main.tsx";
    export const roles=test("admin role",t=>{
        const a=t.owner("a");
        const s=App({
            input:{subject:{name:"Alice"},displayName:"Admin"},
            role:{subject:{name:""},displayName:""},
            used:{subject:{name:""},displayName:""}
        });
        return [
            a.sends(s.fake,{}).refused("policy"),
            a.sends(s.use,{}).refused("policy"),
            a.sends(s.grant,{}),
            a.sends(s.use,{}),
            a.sees(s.display,"Admin")
        ];
    });"#;
    let report = run(&main, test, 42, None);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn native_model() {
    let report = run(
        r#"import {pattern,generateText,type PatternState} from "@commonfabric/pattern-language";
 export default pattern((s:PatternState<{title:string}>)=>{
 const a=generateText({prompt:s.title});
 return {pending:a.pending,answer:a.result ?? ""};
 });"#,
        r#"import {test, mock, wait} from "@commonfabric/pattern-language/test";
 import P from "./main.tsx";
 export const model=test("generation",t=>{
 const a=t.owner("ada");
 const p=P({title:"hello"});
 return [mock("model",{ok:"world"}),a.sees(p.pending,true),wait({seconds:1}),a.sees(p.pending,false),a.sees(p.answer,"world"),a.sees(p.answer,"world")];
 });"#,
        1,
        None,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn native_dialog() {
    let report = run(
        r#"import {pattern,llmDialog,type PatternState} from "@commonfabric/pattern-language";
export default pattern((s:PatternState<{title:string}>)=>{
 const d=llmDialog({system:s.title,budget:{turns:2}});
 return {addMessage:d.addMessage,stop:d.stop,pending:d.pending,history:d.messages};
});"#,
        r#"import {test, mock, wait} from "@commonfabric/pattern-language/test";
import P from "./main.tsx";
export const chat=test("dialog",t=>{
 const a=t.owner("ada");
 const p=P({title:"hello"});
 return [mock("model",{ok:"world"}),a.sends(p.addMessage,{text:"hi"}),a.sees(p.pending,true),wait(1),a.sees(p.pending,false),
 a.sees(p.history,[{role:"user",state:"settled",text:"hi"},{role:"assistant",state:"settled",text:"world"}]),
 a.sends(p.addMessage,{text:"again"}),a.sends(p.stop,{}),a.sees(p.pending,false),a.sends(p.addMessage,{text:"third"}),a.sees(p.pending,false),
 a.sees(p.history,rows=>rows[5].text==="Budget exhausted")];
});"#,
        1,
        None,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn native_structured_replies() {
    for (raw, want, error) in [
        (r#"{"name":"Ada","active":true}"#, "Ada", ""),
        ("{", "", "Decode"),
        (r#"{"name":null,"active":true}"#, "", "Decode"),
        (r#"{"name":"A"}"#, "", "Decode"),
        (r#"{"name":"A","active":4}"#, "", "Decode"),
    ] {
        let report = run(
            r#"import {pattern,generateObject,type PatternState} from "@commonfabric/pattern-language";
 export default pattern((s:PatternState<{title:string}>)=>{
 const a=generateObject<{name:string;active:boolean}>({prompt:s.title,sink:"writer"});
 return {answer:a.result?.name ?? "",error:a.error ?? ""};
 });"#,
            &format!(
                r#"import {{test, mock, wait}} from "@commonfabric/pattern-language/test";
 import P from "./main.tsx";
 export const model=test("generation",t=>{{
 const a=t.owner("ada");
 const p=P({{title:"hello"}});
 return [mock("writer",{{ok:{raw:?}}}),a.sees(p.answer,""),wait(1),a.sees(p.answer,"{want}"),a.sees(p.error,"{error}")];
 }});"#
            ),
            1,
            None,
        );
        assert_eq!(report.kind, ResultKind::Passed, "{report}");
    }
}

#[test]
fn native_http() {
    let report = run(
        r#"import {pattern,fetchText,fetch,type PatternState,handler} from "@commonfabric/pattern-language";
 type State={path:string};
 const update=handler<{value:string},State>(({value},s)=>{fetch({method:"POST",url:s.path,body:value,sink:"write"});});
 export default pattern((s:PatternState<State>)=>{
 const a=fetchText({url:s.path});
 const b=fetch({url:"/missing",sink:"other"});
 const c=fetchText({url:"/unmocked",sink:"missing"});
 const d=fetchText({url:"/budget",maxRequests:0});
 return {answer:a.result ?? "",error:b.error ?? "",unmocked:c.error ?? "",budget:d.error ?? "",update:update(s)};
 });"#,
        r#"import {test, mock, wait} from "@commonfabric/pattern-language/test";
 import P from "./main.tsx";
 export const web=test("http",t=>{
 const a=t.owner("ada");
 const p=P({path:"/hello"});
 return [mock("http",{ok:"HTML"}),mock("other",{error:"Timeout"}),mock("write",{ok:"done"}),a.sends(p.update,{value:"test"}),
 a.sees(p.answer,""),a.sees(p.error,""),a.sees(p.unmocked,""),a.sees(p.budget,"Budget"),wait(1),
 a.sees(p.answer,"HTML"),a.sees(p.error,"Timeout"),a.sees(p.unmocked,"Connector")];
 });"#,
        1,
        None,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn native_dialog_tool() {
    let report = run(
        r#"import {pattern,handler,llmDialog,type PatternState} from "@commonfabric/pattern-language";
type State={title:string};
const rename=handler<{input:string},State>(({input},s)=>{s.title=input;});
export default pattern((s:PatternState<State>)=>{
 const update=rename(s);
 const d=llmDialog({system:"help",tools:{rename:update}});
 return {addMessage:d.addMessage,update,pending:d.pending,history:d.messages,title:s.title};
});"#,
        r#"import {test, mock, wait} from "@commonfabric/pattern-language/test";
import P from "./main.tsx";
export const chat=test("dialog",t=>{
 const a=t.owner("ada");
 const p=P({title:"hello"});
 return [mock("model",{ok:'{"text":"go","calls":[{"name":"rename","input":"new"}]}'}),mock("model",{ok:"done"}),a.sends(p.addMessage,{text:"hi"}),wait(1),a.sees(p.pending,false),a.sees(p.history,rows=>rows[4].text==="done"),a.sees(p.title,"new")];
});"#,
        1,
        None,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn native_private_prompt_does_not_send() {
    let report = run(
        r#"import {pattern,generateText,type PatternState,type Confidential,type CurrentPrincipal} from "@commonfabric/pattern-language";
type Private<T>=Confidential<T,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}]>;
type State={secret:Private<string>};
export default pattern((s:PatternState<State>):{error:Private<string>}=>{
    const a=generateText({prompt:s.secret});
    return {error:a.error ?? ""};
});"#,
        r#"import {test,mock,wait} from "@commonfabric/pattern-language/test";
import P from "./main.tsx";
export const check=test("private",t=>{
 const a=t.owner("ada");
 const p=P({secret:"private"});
 return [mock("model",{ok:"never sent"}),a.sees(p.error,"Denied"),wait(1),a.sees(p.error,"Denied")];
});"#,
        1,
        None,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn native_demand_cache_uses_payload_and_bucket() {
    let report = run(
        r#"import {pattern,generateText,handler,type PatternState} from "@commonfabric/pattern-language";
type State={prompt:string};
const edit=handler<{value:string},State>(({value},s)=>{s.prompt=value;});
export default pattern((s:PatternState<State>)=>{
 const unused=generateText({prompt:"nobody asked"});
 const a=generateText({prompt:s.prompt,freshness_interval_ms:1000});
 return {answer:a.result ?? "",edit:edit(s)};
});"#,
        r#"import {test,mock,wait} from "@commonfabric/pattern-language/test";
import P from "./main.tsx";
export const check=test("digest",t=>{
 const a=t.owner("ada");
 const p=P({prompt:"one"});
 return [mock("model",{ok:"A"}),mock("model",{ok:"B"}),mock("model",{ok:"C"}),
 a.sees(p.answer,""),wait(1),a.sees(p.answer,"A"),a.sees(p.answer,"A"),
 a.sends(p.edit,{value:"two"}),a.sees(p.answer,""),wait(1),a.sees(p.answer,"B"),
 a.sends(p.edit,{value:"one"}),a.sees(p.answer,"A"),wait(1000),a.sees(p.answer,""),wait(1),a.sees(p.answer,"C")];
});"#,
        1,
        None,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn dialog_tool_cannot_supply_a_persons_review() {
    let report = run(
        r#"import {pattern,handler,llmDialog,type PatternState,type Default,type TrustedActionWrite} from "@commonfabric/pattern-language";
type State={title:TrustedActionWrite<Default<string,"draft">,typeof rename,"Rename","Review">};
const rename=handler<{input:string},State>(({input},s)=>{s.title=input;});
export default pattern((s:PatternState<State>)=>{
 const update=rename(s);
 const d=llmDialog({tools:{rename:update}});
 return {addMessage:d.addMessage,update,pending:d.pending,title:s.title};
});"#,
        r#"import {test,mock,wait} from "@commonfabric/pattern-language/test";
import P from "./main.tsx";
export const chat=test("review required",t=>{
 const a=t.owner("ada");
 const p=P({});
 return [
   mock("model",{ok:'{"text":"go","calls":[{"name":"rename","input":"published"}]}'}),
   a.sends(p.addMessage,{text:"hi"}),wait(1),a.sees(p.pending,false),a.sees(p.title,"draft"),
   a.reviews(p.update,{input:"approved"},"Rename","Review",["Review"]),a.sees(p.title,"approved")
 ];
});"#,
        1,
        None,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn demand_budget_counts_misses_and_reopens_in_the_next_interval() {
    let report = run(
        r#"import {pattern,generateText,handler,type PatternState} from "@commonfabric/pattern-language";
type State={prompt:string};
const edit=handler<{value:string},State>(({value},s)=>{s.prompt=value;});
export default pattern((s:PatternState<State>)=>{
 const a=generateText({prompt:s.prompt,maxRequests:1});
 return {error:a.error ?? "",answer:a.result ?? "",edit:edit(s)};
});"#,
        r#"import {test,mock,wait} from "@commonfabric/pattern-language/test";
import P from "./main.tsx";
export const check=test("budget",t=>{
 const a=t.owner("ada");
 const p=P({prompt:"one"});
 return [
   mock("model",{error:"Unknown"}),mock("model",{ok:"second"}),
   a.sees(p.error,""),wait(1),a.sees(p.error,"Unknown"),
   a.sends(p.edit,{value:"two"}),a.sees(p.error,"Budget"),wait(1000),
   a.sees(p.error,""),wait(1),a.sees(p.answer,"second")
 ];
});"#,
        1,
        None,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}
