//! T-LIFE-24 links the native compiler and runner exactly as a CLI does.

use commonfabric_core_compiler::{CompileRequest, LockMode, compile_test_bundle};
use commonfabric_core_workloads::pattern_test::{Report, ResultKind, run_tests};
const MAIN: &str = include_str!("../../../compiler/tests/fixtures/pattern-test/main.tsx");
const TEST: &str = include_str!("../../../compiler/tests/fixtures/pattern-test/main.test.ts");

fn run(main: &str, test: &str, seed: u64, dir: Option<&std::path::Path>) -> Report {
    let req = CompileRequest {
        entry: "main.test.ts".into(),
        modules: [
            ("main.test.ts".into(), test.into()),
            ("main.tsx".into(), main.into()),
        ]
        .into(),
        lock: None,
        edits: Default::default(),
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
    let dir = tempfile::tempdir().unwrap();
    let report = run(MAIN, TEST, 42, Some(dir.path()));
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
        .replace("refused(\"label\")", "returns(undefined)");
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
    reader.sends(s.vote,{flavor:"pear"}).refused("handler"),
    sender.sends(s.vote,{flavor:"fig"}).refused("not-found"),
    sender.sends(s.suggest,{flavor:"fig"}),
    reader.sends(s.vote,{flavor:"fig"}).refused("role"),
    reader.sees(s.tally,including([{name:"fig",votes:0}])),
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
    let expected = TEST
        .replace("})),", r#"})).refused("handler"),"#)
        .replace("votes: 1", "votes: 0");
    let report = run(&main, &expected, 10, None);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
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
    let main = r#"import {pattern, handler, type PatternState, type Default, type TrustedActionWriteWithIntegrity, type TrustedActionUiContract, type RequiresIntegrity, type Cfc, type CurrentPrincipal} from "@commonfabric/pattern-language";
    type State = {
        saved: Cfc<TrustedActionWriteWithIntegrity<Default<string,"">,typeof save,"Save","SaveSurface",["SaveSurface"]>,{ownerPrincipal:CurrentPrincipal}>;
        receipt: TrustedActionUiContract<Default<string,"">,"Save","SaveSurface">;
        repeated: TrustedActionUiContract<RequiresIntegrity<Default<string,"">,["SaveSurface"]>,"Save","SaveSurface">;
        reviewed: TrustedActionWriteWithIntegrity<RequiresIntegrity<Default<string,"">,["SaveSurface"]>,typeof review,"Review","ReviewSurface",["ReviewSurface","Rendered"]>;
        published: TrustedActionWriteWithIntegrity<RequiresIntegrity<Default<string,"">,["ReviewSurface","Rendered"]>,typeof publish,"Publish","PublishSurface",["PublishSurface"]>;
        attempts: Default<number,0>;
    };
    const save = handler<{title:string},State>((e,s)=>{s.attempts+=1;s.receipt=e.title;s.saved=e.title;});
    const repeat = handler<{},State>((_,s)=>{s.repeated=s.saved;});
    const review = handler<{},State>((_,s)=>{s.reviewed=s.saved;});
    const publish = handler<{},State>((_,s)=>{s.published=s.reviewed;});
    export default pattern((s:PatternState<State>)=>({save:save(s),repeat:repeat(s),review:review(s),publish:publish(s),published:s.published,repeated:s.repeated,attempts:s.attempts,receipt:s.receipt}));"#;
    let test = r#"import {test} from "@commonfabric/pattern-language/test";
    import App from "./main.tsx";
    export const chain=test("reviewed edits", t=>{
      const a=t.owner("a");
      const b=t.writer("b");
      const s=App({});
      return [
        b.reviews(s.save,{title:"not mine"},"Save","SaveSurface",["SaveSurface"]).refused("evidence"),
        a.sends(s.save,{title:"unsigned"}).refused("evidence"),
        a.reviews(s.save,{title:"wrong action"},"Other","SaveSurface",["SaveSurface"]).refused("evidence"),
        a.reviews(s.save,{title:"wrong surface"},"Save","Other",["SaveSurface"]).refused("evidence"),
        a.sees(s.attempts,0),
        a.sees(s.receipt,""),
        a.reviews(s.save,{title:"draft"},"Save","SaveSurface",["SaveSurface"]),
        a.sees(s.attempts,1),
        a.sees(s.receipt,"draft"),
        // `saved` already has the certificate that a press gives `repeated`.
        a.sends(s.repeat,{}).refused("evidence"),
        a.reviews(s.repeat,{},"Save","SaveSurface",["SaveSurface"]),
        a.sees(s.repeated,"draft"),
        a.reviews(s.publish,{},"Publish","PublishSurface",["PublishSurface"]).refused("evidence"),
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
            b.sends(s.grant,{}).refused("evidence"),
            c.sends(s.grant,{}).refused("evidence"),
            a.sends(s.other,{}).refused("label"),
            a.sees(s.role,""),
            a.sends(s.use,{}).refused("evidence"),
            a.sends(s.grant,{}),
            a.sends(s.fixed,{}).refused("evidence"),
            b.sends(s.mix,{suffix:"!"}).refused("evidence"),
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
    let begin = admin.find("export type AdminRoleAssignment").unwrap();
    let end = admin.find("export type AdminRegistryStoredValue").unwrap();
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
            a.sends(s.fake,{}).refused("label"),
            a.sends(s.use,{}).refused("evidence"),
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
fn a_response_gives_its_status_and_the_headers_that_the_request_lists() {
    let report = run(
        r#"import {pattern,fetch,type PatternState} from "@commonfabric/pattern-language";
type State={path:string};
export default pattern((s:PatternState<State>)=>{
 const page=fetch({url:s.path,responseHeaders:["Link","Retry-After"]});
 const plain=fetch({url:"/plain",sink:"plain"});
 const slow=page.result?.headers.get("Retry-After");
 return {
  text:page.result?.text ?? "none",
  status:page.result?.status ?? 0,
  ok:page.result?.ok ?? false,
  next:page.result?.headers.get("Link") ?? "absent",
  wait:slow===undefined?"now":slow,
  plain:plain.result===undefined?(plain.error ?? "none"):`${plain.result.status}${plain.result.text}`,
 };
});"#,
        r#"import {test, mock, wait} from "@commonfabric/pattern-language/test";
import P from "./main.tsx";
export const pages=test("pages",t=>{
 const a=t.owner("ada");
 const p=P({path:"/1"});
 return [
  mock("http",{ok:"one",headers:{"link":"</2>; rel=next","ETag":"unlisted"}}),
  mock("plain",{ok:"",status:304,headers:{"Link":"unasked"}}),
  a.sees(p.text,"none"),a.sees(p.plain,"none"),wait(1),
  a.sees(p.text,"one"),a.sees(p.status,200),a.sees(p.ok,true),
  a.sees(p.next,"</2>; rel=next"),a.sees(p.wait,"now"),a.sees(p.plain,"304"),
 ];
});
export const busy=test("busy",t=>{
 const a=t.owner("ada");
 const p=P({path:"/1"});
 return [
  mock("http",{ok:"later",status:429,headers:{"Retry-After":"30"}}),
  a.sees(p.status,0),wait(1),
  a.sees(p.status,429),a.sees(p.ok,false),a.sees(p.text,"later"),
  a.sees(p.next,"absent"),a.sees(p.wait,"30"),
 ];
});"#,
        2,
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
fn native_private_prompt_is_sent_for_its_reader() {
    let report = run(
        r#"import {pattern,generateText,type PatternState,type Confidential,type CurrentPrincipal} from "@commonfabric/pattern-language";
type Private<T>=Confidential<T,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}]>;
type State={secret:Private<string>};
export default pattern((s:PatternState<State>):{answer:Private<string>}=>{
    const a=generateText({prompt:s.secret});
    return {answer:a.result ?? ""};
});"#,
        r#"import {test,mock,wait} from "@commonfabric/pattern-language/test";
import P from "./main.tsx";
export const check=test("private",t=>{
 const a=t.owner("ada");
 const p=P({secret:"private"});
 return [mock("model",{ok:"answered"}),a.sees(p.answer,""),wait(1),a.sees(p.answer,"answered")];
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
 const a=generateText({prompt:s.prompt,freshness_interval_ms:60000});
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
 a.sends(p.edit,{value:"one"}),a.sees(p.answer,"A"),wait(60000),a.sees(p.answer,""),wait(1),a.sees(p.answer,"C")];
});"#,
        1,
        None,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn a_changed_key_asks_the_model_again() {
    let report = run(
        r#"import {pattern,generateObject,handler,type PatternState} from "@commonfabric/pattern-language";
type State={prompt:string;attempt:number};
const edit=handler<{value:string},State>(({value},s)=>{s.prompt=value;});
const retry=handler<{value:number},State>(({value},s)=>{s.attempt=value;});
export default pattern((s:PatternState<State>)=>{
 const a=generateObject<{topic:string}>({prompt:s.prompt,context:{all:true},key:s.attempt});
 return {answer:a.result?.topic ?? "",edit:edit(s),retry:retry(s)};
});"#,
        r#"import {test,mock,wait} from "@commonfabric/pattern-language/test";
import P from "./main.tsx";
export const check=test("key",t=>{
 const a=t.owner("ada");
 const p=P({prompt:"one",attempt:1});
 return [mock("model",{ok:'{"topic":"A"}'}),mock("model",{ok:'{"topic":"B"}'}),mock("model",{ok:'{"topic":"C"}'}),
 a.sees(p.answer,""),wait(1),a.sees(p.answer,"A"),a.sees(p.answer,"A"),
 a.sends(p.retry,{value:2}),a.sees(p.answer,""),wait(1),a.sees(p.answer,"B"),
 a.sends(p.retry,{value:1}),a.sees(p.answer,"A"),
 a.sends(p.edit,{value:"two"}),a.sees(p.answer,""),wait(1),a.sees(p.answer,"C")];
});"#,
        1,
        None,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
    let report = run(
        r#"import {pattern,generateText,type PatternState,type Confidential,type CurrentPrincipal} from "@commonfabric/pattern-language";
type Private<T>=Confidential<T,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}]>;
type State={secret:Private<string>};
export default pattern((s:PatternState<State>):{answer:Private<string>}=>{
    const a=generateText({prompt:"run",key:s.secret});
    return {answer:a.result ?? ""};
});"#,
        r#"import {test,mock,wait} from "@commonfabric/pattern-language/test";
import P from "./main.tsx";
export const check=test("private key",t=>{
 const a=t.owner("ada");
 const p=P({secret:"private"});
 return [mock("model",{ok:"answered"}),a.sees(p.answer,""),wait(1),a.sees(p.answer,"answered")];
});"#,
        1,
        None,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn a_view_reads_the_start_of_the_current_period() {
    let report = run(
        r#"import {pattern,handler,type PatternState,type Default} from "@commonfabric/pattern-language";
type State={at:Default<number,0>};
const mark=handler<void,State>((_,s,{time})=>{s.at=time;});
export default pattern((s:PatternState<State>,{time})=>{
 const now=time({minutes:15});
 return {
  mark:mark(s), whole:now%900===0, begun:now<=s.at, ended:now>s.at,
  nextHour:time({hours:1})>s.at,
  hour:Temporal.Instant.fromEpochMilliseconds(now*1000).toZonedDateTimeISO("UTC").hour===Math.floor(now/3600)%24,
 };
});"#,
        r#"import {test,wait} from "@commonfabric/pattern-language/test";
import P from "./main.tsx";
export const check=test("clock",t=>{
 const a=t.owner("ada");
 const p=P({});
 return [
  a.sends(p.mark,undefined),a.sees(p.whole,true),a.sees(p.begun,true),a.sees(p.ended,false),
  a.sees(p.hour,true),
  wait(900000),a.sees(p.whole,true),a.sees(p.begun,false),a.sees(p.ended,true),
  a.sees(p.nextHour,false),
  wait(2700000),a.sees(p.nextHour,true),
 ];
});"#,
        1,
        None,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn a_dialog_tool_cannot_store_a_reference_to_a_row_of_a_tab() {
    let report = run(
        r#"import {pattern,handler,llmDialog,type PatternState,type Default,type PerSession} from "@commonfabric/pattern-language";
interface Draft {title:string}
interface State {drafts:PerSession<Default<Draft[],[]>>;current?:Draft}
const add=handler<{title:string},State>(({title},s)=>{s.drafts.push({title});});
const keep=handler<{input:string},State>((_,s)=>{
 const draft=s.drafts.at(-1);
 if(draft!==undefined)s.current=draft;
});
export default pattern((s:PatternState<State>)=>{
 const update=keep(s);
 const d=llmDialog({system:"help",tools:{keep:update}});
 return {add:add(s),addMessage:d.addMessage,update,history:d.messages,drafts:s.drafts.length,kept:s.current!==undefined};
});"#,
        r#"import {test, mock, wait} from "@commonfabric/pattern-language/test";
import P from "./main.tsx";
export const chat=test("dialog",t=>{
 const a=t.owner("ada");
 const p=P({});
 return [a.sends(p.add,{title:"Bread"}),a.sees(p.drafts,1),
 mock("model",{ok:'{"text":"go","calls":[{"name":"keep","input":"new"}]}'}),mock("model",{ok:"done"}),
 a.sends(p.addMessage,{text:"hi"}),wait(1),a.sees(p.history,rows=>rows[3].text==="Tool refused"),a.sees(p.kept,false)];
});"#,
        1,
        None,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn dialog_tool_cannot_supply_a_persons_review() {
    let report = run(
        r#"import {pattern,handler,llmDialog,type PatternState,type Default,type TrustedActionWriteWithIntegrity} from "@commonfabric/pattern-language";
type State={title:TrustedActionWriteWithIntegrity<Default<string,"draft">,typeof rename,"Rename","Review",["Review"]>};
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
fn a_dialog_tool_can_return_a_value_that_is_missing() {
    let one = r#"return input==="known" ? "Known" : undefined;"#;
    let several = r#"if(input==="known")return "Known";"#;
    for (body, input) in [one, several]
        .iter()
        .flat_map(|body| ["known", "other"].map(|input| (body, input)))
    {
        let report = run(
            &r#"import {pattern,handler,llmDialog,type PatternState,type Default} from "@commonfabric/pattern-language";
type State={title:Default<string,"draft">};
const rename=handler<{input:string},State>(({input},s)=>{s.title=input;BODY});
export default pattern((s:PatternState<State>)=>{
 const update=rename(s);
 const d=llmDialog({tools:{rename:update}});
 return {addMessage:d.addMessage,update,pending:d.pending,title:s.title};
});"#
                .replace("BODY", body),
            &r#"import {test,mock,wait} from "@commonfabric/pattern-language/test";
import P from "./main.tsx";
export const chat=test("missing result",t=>{
 const a=t.owner("ada");
 const p=P({});
 return [
   mock("model",{ok:'{"text":"go","calls":[{"name":"rename","input":"INPUT"}]}'}),
   mock("model",{ok:'{"text":"done"}'}),
   a.sends(p.addMessage,{text:"hi"}),wait(1),a.sees(p.title,"TITLE")
 ];
});"#
                .replace("INPUT", input)
                .replace("TITLE", input),
            1,
            None,
        );
        assert_eq!(report.kind, ResultKind::Passed, "{body} {input}: {report}");
    }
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

#[test]
fn native_idle_demand_keeps_the_first_reply() {
    for source in [
        "generateText({prompt:s.question})",
        "generateText({prompt:s.active ? s.question : undefined})",
        "fetchText({url:s.active ? s.question : undefined})",
        "fetchJson<{value:string}>({url:s.active ? s.question : undefined})",
        "generateObject<{value:string}>({prompt:s.active ? s.question : undefined})",
    ] {
        let (response, answer) = if source.contains('<') {
            (r#"'{"value":"first"}'"#, r#"{value:"first"}"#)
        } else {
            (r#""first""#, r#""first""#)
        };
        let sink = if source.starts_with("fetch") {
            "http"
        } else {
            "model"
        };
        let report=run(
            &r#"import {pattern,handler,generateText,fetchText,fetchJson,generateObject,type PatternState} from "@commonfabric/pattern-language";
            type S={question:string;active:boolean};
            const ask=handler<{text:string},S>((e,s)=>{s.question=e.text;s.active=true;});
            export default pattern((s:PatternState<S>)=>{
              const r=REQUEST;
              return {pending:r.pending,answer:r.result,error:r.error,ask:ask(s)};
            });"#.replace("REQUEST",source),
            &r#"import {test,mock,wait} from "@commonfabric/pattern-language/test";
            import P from "./main.tsx";
            export const idle=test("idle",t=>{
                const a=t.owner("ada");
                const p=P({question:"",active:false});
                return [mock("SINK",{ok:RESPONSE}),a.sees(p.pending,false),a.sees(p.answer,undefined),a.sees(p.error,undefined),wait(1),
                  a.sends(p.ask,{text:"  "}),a.sees(p.pending,false),wait(1),
                  a.sends(p.ask,{text:"/ask"}),a.sees(p.pending,true),wait(1),a.sees(p.answer,ANSWER),
                  a.sends(p.ask,{text:""}),a.sees(p.pending,false),a.sees(p.answer,undefined)];
            });"#.replace("SINK",sink).replace("RESPONSE",response).replace("ANSWER",answer),42,None);
        assert_eq!(report.kind, ResultKind::Passed, "{source} {report}");
    }
}

#[test]
fn native_guarded_demand() {
    for (fallback, answer) in [("undefined", "r?.result"), ("{pending:false}", "r.result")] {
        let report=run(
        &r#"import {pattern,handler,generateText,type PatternState} from "@commonfabric/pattern-language";
        type S={prompt:string};
        const start=handler<{},S>((_,s)=>{s.prompt="run";});
        export default pattern((s:PatternState<S>)=>{
            const r=s.prompt ? generateText({prompt:s.prompt}) : FALLBACK;
            return {start:start(s),answer:ANSWER ?? ""};
        });"#.replace("FALLBACK",fallback).replace("ANSWER",answer),
        r#"import {test,mock,wait} from "@commonfabric/pattern-language/test";
        import P from "./main.tsx";
        export const guard=test("guard",t=>{
          const a=t.owner("ada");const p=P({prompt:""});
          return [mock("model",{ok:"first"}),a.sees(p.answer,""),wait(1),a.sends(p.start,{}),a.sees(p.answer,""),wait(1),a.sees(p.answer,"first")];
        });"#,0,None);
        assert_eq!(report.kind, ResultKind::Passed, "{fallback} {report}");
    }
}

#[test]
fn native_json_enforces_declared_members() {
    for (call, sink) in [
        ("fetchJson<Data>({url:s.path})", "http"),
        (
            "generateObject<Data>({prompt:s.path,context:{path:s.path}})",
            "model",
        ),
    ] {
        for (response, expected, error) in [
            (
                r#"ok:'{"confidence":"low","values":[1,2]}'"#,
                r#"{confidence:"low",values:[1,2]}"#,
                "undefined",
            ),
            (
                r#"ok:'{"confidence":"high","values":[],"score":2}'"#,
                r#"{confidence:"high",values:[],score:2}"#,
                "undefined",
            ),
            (
                r#"ok:'{"confidence":"high","values":[],"score":"none"}'"#,
                r#"{confidence:"high",values:[],score:"none"}"#,
                "undefined",
            ),
            (
                r#"ok:'{"confidence":"high","values":[],"score":3}'"#,
                "undefined",
                r#""Decode""#,
            ),
            (
                r#"ok:'{"confidence":"wrong","values":[]}'"#,
                "undefined",
                r#""Decode""#,
            ),
            (
                r#"ok:'{"confidence":"high","values":[null]}'"#,
                "undefined",
                r#""Decode""#,
            ),
            (
                r#"ok:'{"confidence":"high","values":[],"name":null}'"#,
                "undefined",
                r#""Decode""#,
            ),
            (r#"ok:'{'"#, "undefined", r#""Decode""#),
            (r#"error:"Timeout""#, "undefined", r#""Timeout""#),
        ] {
            let report=run(
                &r#"import {pattern,generateObject,fetchJson,type PatternState} from "@commonfabric/pattern-language";
                type Data={confidence:"low"|"medium"|"high";name?:string;values:number[];score?:1|2|"none"};
                export default pattern((s:PatternState<{path:string}>)=>{
                  const r=REQUEST;
                  return {pending:r.pending,answer:r.result,error:r.error};
                });"#.replace("REQUEST",call),
                &format!(r#"import {{test,mock,wait}} from "@commonfabric/pattern-language/test";
                import P from "./main.tsx";
                export const decode=test("decode",t=>{{
                  const a=t.owner("ada");const p=P({{path:"/ask"}});
                  return [mock("{sink}",{{{response}}}),a.sees(p.pending,true),wait(1),a.sees(p.pending,false),a.sees(p.answer,{expected}),a.sees(p.error,{error})];
                }});"#),0,None);
            assert_eq!(
                report.kind,
                ResultKind::Passed,
                "{call} {response} {report}"
            );
        }
    }
}

#[test]
fn native_dialog_structured_verb_and_read_tools() {
    let main = r#"import {pattern,handler,llmDialog,type PatternState} from "@commonfabric/pattern-language";
type State={title:string};
const rename=handler<{title:string;labels?:string[];active:boolean},State>((e,s)=>{
  if(e.active) s.title=e.title;
  return {saved:e.title};
});
export default pattern((s:PatternState<State>)=>{
 const update=rename(s);
 const lookup=(q:{prefix:string})=>q.prefix+s.title;
 const d=llmDialog({model:"small",tools:{rename:update,lookup:{kind:"view",view:lookup},read:{kind:"view",view:"title"}}});
 return {add:d.addMessage,clear:d.clear,update,lookup,history:d.messages,title:s.title,pending:d.pending};
});"#;
    let test = r#"import {test,mock,wait} from "@commonfabric/pattern-language/test";
import P from "./main.tsx";
export const tools=test("tools",t=>{
 const a=t.owner("ada");
 const p=P({title:"before"});
 return [mock("model",{ok:'{"text":"go","calls":[{"name":"rename","input":{"active":true,"title":"after","labels":["one"]}},{"name":"lookup","input":{"prefix":"found "}},{"name":"read","input":{}}]}'}),
 mock("model",{ok:"done"}),a.sends(p.add,{text:"change"}),wait(1),a.sees(p.pending,false),
 a.sees(p.title,"after"),a.sees(p.lookup,"found after").given({prefix:"found "}),
 a.sees(p.history,rows=>rows[5].text==='{"saved":"after"}'),
 a.sees(p.history,rows=>rows[6].text==='"found after"'),
 a.sees(p.history,rows=>rows[7].text==='"after"'),
 a.sees(p.history,rows=>rows[8].text==="done"),
 a.sends(p.clear,{}),a.sees(p.history,[]),a.sends(p.clear,{}),
 a.sends(p.add,{text:"canceled"}),a.sends(p.clear,{}),wait(1),a.sees(p.history,[]),
 mock("model",{ok:"fresh"}),a.sends(p.add,{text:"restart"}),wait(1),a.sees(p.history,[{text:"restart"},{text:"fresh"}])];
});"#;
    let report = run(main, test, 42, None);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
    for input in [
        r#"{"active":true,"title":"after","labels":null}"#,
        r#"{"active":"yes","title":"after"}"#,
        r#"{"active":true,"title":"after","extra":1}"#,
    ] {
        let report = run(
            main,
            &format!(
                r#"import {{test,mock,wait}} from "@commonfabric/pattern-language/test";
import P from "./main.tsx";
export const invalid=test("invalid",t=>{{
 const a=t.owner("ada");const p=P({{title:"before"}});
 return [mock("model",{{ok:'{{"text":"go","calls":[{{"name":"rename","input":{input}}}]}}'}}),
 a.sends(p.add,{{text:"change"}}),wait(1),a.sees(p.title,"before"),a.sees(p.history,rows=>rows[3].state==="error")];
}});"#
            ),
            0,
            None,
        );
        assert_eq!(report.kind, ResultKind::Passed, "{report}");
    }
}

#[test]
fn native_context_participates_in_identity_and_clearance() {
    let report = run(
        r#"import {pattern,handler,generateText,type PatternState} from "@commonfabric/pattern-language";
        type S={title:string};
        const rename=handler<{title:string},S>((e,s)=>{s.title=e.title;});
        export default pattern((s:PatternState<S>)=>{
            const r=generateText({prompt:"run",model:"small",context:{items:[{name:s.title}]}});
            return {rename:rename(s),answer:r.result};
        });"#,
        r#"import {test,mock,wait} from "@commonfabric/pattern-language/test";
        import P from "./main.tsx";
        export const context=test("context",t=>{
          const a=t.owner("ada");const p=P({title:"one"});
          return [mock("model",{ok:"first"}),mock("model",{ok:"second"}),a.sees(p.answer,undefined),wait(1),a.sees(p.answer,"first"),
            a.sends(p.rename,{title:"two"}),a.sees(p.answer,undefined),wait(1),a.sees(p.answer,"second"),
            a.sends(p.rename,{title:"one"}),a.sees(p.answer,"first")];
        });"#,
        42,
        None,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
    let report = run(
        r#"import {pattern,generateText,type PatternState,type Confidential,type CurrentPrincipal} from "@commonfabric/pattern-language";
type Private<T>=Confidential<T,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}]>;
type State={secret:Private<string>};
export default pattern((s:PatternState<State>):{answer:Private<string>}=>{
    const a=generateText({prompt:"run",context:{nested:[{title:s.secret}]}});
    return {answer:a.result ?? ""};
});"#,
        r#"import {test,mock,wait} from "@commonfabric/pattern-language/test";
import P from "./main.tsx";
export const check=test("private context",t=>{
 const a=t.owner("ada");
 const p=P({secret:"private"});
 return [mock("model",{ok:"answered"}),a.sees(p.answer,""),wait(1),a.sees(p.answer,"answered")];
});"#,
        1,
        None,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn native_dialog_refuses_a_private_read() {
    let report = run(
        r#"import {pattern,llmDialog,type PatternState,type Confidential,type CurrentPrincipal} from "@commonfabric/pattern-language";
type Private<T>=Confidential<T,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}]>;
type S={secret:Private<string>};
export default pattern((s:PatternState<S>)=>{
 const d=llmDialog({tools:{read:{kind:"view",view:"secret"}}});
 return {add:d.addMessage,history:d.messages,secret:s.secret};
});"#,
        r#"import {test,mock,wait} from "@commonfabric/pattern-language/test";
import P from "./main.tsx";
export const testRead=test("private read",t=>{
 const a=t.owner("ada");const p=P({secret:"private"});
 return [mock("model",{ok:'{"text":"read","calls":[{"name":"read","input":{}}]}'}),
 a.sends(p.add,{text:"read"}),wait(1),a.sees(p.history,rows=>rows[3].text==="Tool refused")];
});"#,
        0,
        None,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn once_sends_an_event_with_optional_fields() {
    let report = run(
        r#"import {pattern,handler,once,type PatternState} from "@commonfabric/pattern-language";
type State={title:string;got:string};
const take=handler<{note?:string;from:{tag?:string}},State>(({note,from},s)=>{
 s.got=`${note??"none"} ${from.tag??"none"}`;
});
const edit=handler<{title:string},State>(({title},s)=>{s.title=title;});
export default pattern((s:PatternState<State>)=>{
 const send=take(s);
 const note=s.title==="a"?undefined:s.title;
 const sent=once(send,{note,from:{tag:note}},s.title);
 return {send,edit:edit(s),got:s.got,pending:sent.pending};
});"#,
        r#"import {test} from "@commonfabric/pattern-language/test";
import P from "./main.tsx";
export const events=test("events",t=>{
 const a=t.owner("ada");
 const p=P({title:"",got:""});
 return [
  a.sends(p.edit,{title:"a"}),
  a.sees(p.got,"none none"),
  a.sends(p.edit,{title:"b"}),
  a.sees(p.got,"b b"),
 ];
});"#,
        1,
        None,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn once_on_a_page_reads_a_whole_list() {
    let report = run(
        r#"import {pattern,handler,once,UI,type PatternState,type Default} from "@commonfabric/pattern-language";
type State={orders:Default<{text:string}[],[]>;shop:Default<string,"North">;got:Default<string,"">};
const take=handler<{text:string},State>(({text},s)=>{s.got=`${s.got}${text};`;});
const add=handler<{text:string},State>(({text},s)=>{s.orders.push({text});});
export default pattern((s:PatternState<State>)=>{
 const send=take(s);
 const first=s.orders.at(0);
 const sent=once(send,first===undefined?undefined:{text:`${first.text} ${s.shop} ${s.orders.length}`},s.orders.length);
 return {send,add:add(s),got:s.got,[UI]:<div>{s.shop}{sent.pending}</div>};
});"#,
        r#"import {test} from "@commonfabric/pattern-language/test";
import P from "./main.tsx";
export const events=test("events",t=>{
 const a=t.owner("ada");
 const p=P({});
 return [
  a.sees(p.got,""),
  a.sends(p.add,{text:"rye"}),
  a.sees(p.got,"rye North 1;"),
  a.sends(p.add,{text:"bun"}),
  a.sees(p.got,"rye North 1;rye North 2;"),
 ];
});"#,
        1,
        None,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn once_on_a_page_reads_a_wished_text() {
    let report = run(
        r#"import {pattern,handler,isReady,once,UI,type PatternState,type Default,type Wish} from "@commonfabric/pattern-language";
type State={text:Wish<string,"space","text">;n:Default<number,0>;got:Default<string,"">};
const take=handler<{text:string},State>(({text},s)=>{s.got=`${s.got}${text};`;});
const count=handler<{by:number},State>(({by},s)=>{s.n+=by;});
export default pattern((s:PatternState<State>)=>{
 const send=take(s);
 const sent=once(send,isReady(s.text)?{text:`${s.text} ${s.n}`}:undefined,s.n);
 return {send,count:count(s),got:s.got,[UI]:<div>{sent.pending}</div>};
});"#,
        r#"import {test} from "@commonfabric/pattern-language/test";
import P from "./main.tsx";
export const events=test("events",t=>{
 const a=t.owner("ada");
 const p=P({text:"rye"});
 return [
  a.sends(p.count,{by:1}),
  a.sees(p.got,"rye 1;"),
  a.sends(p.count,{by:1}),
  a.sees(p.got,"rye 1;rye 2;"),
 ];
});"#,
        1,
        None,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn a_page_goes_on_without_a_wish_that_nothing_answers() {
    for (wished, shown, used) in [
        ("string", "s.wished", "s.wished"),
        ("string[]", "s.wished.join()", "`${s.wished.length}`"),
        (
            "Entry[]",
            "s.wished.map((e) => e.name).join()",
            "`${s.wished.length}`",
        ),
    ] {
        let source = r#"import {pattern,handler,isReady,UI,type PatternState,type Default,type Wish} from "@commonfabric/pattern-language";
interface Entry {name:string}
type State={wished:Wish<WISHED,"space","none">;text:Wish<string,"space","none">;maybe?:Wish<string,"space","none">;home?:Wish<string,"home","none">;got:Default<string,"">};
const keep=handler<{},State>((_,s)=>{s.got=s.maybe ?? s.home ?? "nothing";});
const take=handler<{},State>((_,s)=>{s.got=s.text;});
const count=handler<{},State>((_,s)=>{s.got=USED;});
export default pattern((s:PatternState<State>)=>({
 keep:keep(s),take:take(s),count:count(s),got:s.got,
 [UI]:<main><p role="status">{isReady(s.wished) ? SHOWN : "none"}</p><b>{s.maybe ?? "no"}</b></main>
}));"#;
        let source = source
            .replace("WISHED", wished)
            .replace("SHOWN", shown)
            .replace("USED", used);
        let report = run(
            &source,
            r#"import {control,test} from "@commonfabric/pattern-language/test";
import P from "./main.tsx";
export const wishes=test("wishes",t=>{
 const a=t.owner("ada");
 const p=P({});
 return [
  a.fills(control("status","none"),""),
  a.sends(p.keep,{}),
  a.sends(p.take,{}).refused("handler"),
  a.sends(p.count,{}).refused("handler"),
  a.sees(p.got,"nothing"),
 ];
});"#,
            1,
            None,
        );
        assert_eq!(report.kind, ResultKind::Passed, "{wished}: {report}");
    }
}

/// The rule of `once` runs without arguments, whether or not an export other
/// than `area` reads the event.
#[test]
fn once_is_sent_beside_an_export_with_arguments() {
    let source = r#"import {pattern,handler,once,type PatternState,type Default} from "@commonfabric/pattern-language";
type State={shop:Default<string,"">;got:Default<string,"">};
const take=handler<{text:string},State>(({text},s)=>{s.got=`${s.got}${text};`;});
const open=handler<{text:string},State>(({text},s)=>{s.shop=text;});
export default pattern((s:PatternState<State>)=>{
 const send=take(s);
 const sent=once(send,s.shop===""?undefined:{text:s.shop});
 return {send,open:open(s),got:s.got,OTHERS
  area:(q:{text:string})=>`${q.text}${sent.pending}`};
});"#;
    let test = r#"import {test} from "@commonfabric/pattern-language/test";
import P from "./main.tsx";
export const events=test("events",t=>{
 const a=t.owner("ada");
 const p=P({});
 return [a.sends(p.open,{text:"North"}),a.sees(p.got,"North;")];
});"#;
    for others in ["waits:sent.pending,", ""] {
        let report = run(&source.replace("OTHERS", others), test, 1, None);
        assert_eq!(report.kind, ResultKind::Passed, "{report}");
    }
}

/// The body has a list of requests, one for each row.
#[test]
fn once_for_each_row_is_sent_where_only_an_export_with_arguments_reads_it() {
    let report = run(
        r#"import {pattern,handler,once,type PatternState,type Default} from "@commonfabric/pattern-language";
type State={orders:Default<{text:string}[],[]>;got:Default<string,"">};
const take=handler<{text:string},State>(({text},s)=>{s.got=`${s.got}${text};`;});
const add=handler<{text:string},State>(({text},s)=>{s.orders.push({text});});
export default pattern((s:PatternState<State>)=>{
 const send=take(s);
 const sent=s.orders.map(order=>once(send,{text:order.text},order.text));
 return {send,add:add(s),got:s.got,
  area:(q:{text:string})=>`${q.text}${sent.some(one=>one.pending)}`};
});"#,
        r#"import {test} from "@commonfabric/pattern-language/test";
import P from "./main.tsx";
export const events=test("events",t=>{
 const a=t.owner("ada");
 const p=P({});
 return [
  a.sends(p.add,{text:"rye"}),
  a.sees(p.got,"rye;"),
  a.sends(p.add,{text:"oat"}),
  a.sees(p.got,"rye;oat;"),
 ];
});"#,
        1,
        None,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

// `cf test` predicts an event in the browser's executor before the server runs
// it, so each view here also reads the record that a prediction wrote.
#[test]
fn a_record_keeps_the_optional_fields_that_a_pattern_computes() {
    let report = run(
        r#"import {pattern,handler,type PatternState,type Default,type PerSession,type Verb} from "@commonfabric/pattern-language";
type Room={name:string;size?:number;door?:{width?:number};tags:{mark?:string}[]};
type State={room:Room;draft?:PerSession<Room>;rooms:Default<{room:Room}[],[]>};
const set=handler<{size?:number},State>(({size},s)=>{
 s.room={name:"set",size:size===undefined?undefined:size+1,tags:[]};
});
const nested=handler<void,State>((_,s)=>{
 const room:Room={name:"nested",door:{width:3},tags:[{mark:"a"},{}]};
 s.room=room;
});
const push=handler<void,State>((_,s)=>{s.rooms.push({room:{name:"pushed",size:4,tags:[]}});});
const sketch=handler<void,State>((_,s)=>{s.draft={name:"draft",size:(s.room.size??0)+5,tags:[]};});
const keep=handler<void,State>((_,s)=>{if (s.draft!==undefined) s.room=s.draft;});
export default pattern((s:PatternState<State>):{
    set:Verb<{size?:number}>;nested:Verb<void>;push:Verb<void>;sketch:Verb<void>;keep:Verb<void>;
    room:Room;sizes:number[];marks:string;grown:Room;draft?:Room;
}=>({
    set:set(s),nested:nested(s),push:push(s),sketch:sketch(s),keep:keep(s),
    room:s.room,
    sizes:s.rooms.map(row=>row.room.size??0),
    marks:s.room.tags.map(tag=>tag.mark??"none").join(", "),
    grown:{name:s.room.name,size:(s.room.size??0)+1,door:{width:s.room.door?.width??1},tags:[{mark:s.room.name}]},
    draft:s.draft,
}));"#,
        r#"import {test} from "@commonfabric/pattern-language/test";
import P from "./main.tsx";
export const records=test("records",t=>{
 const a=t.owner("ada");
 const p=P({room:{name:"start",tags:[]}});
 return [
  a.sees(p.room,{name:"start",tags:[]}),
  a.sends(p.set,{size:8}),
  a.sees(p.room,{name:"set",size:9,tags:[]}),
  a.sees(p.grown,{name:"set",size:10,door:{width:1},tags:[{mark:"set"}]}),
  a.sends(p.set,{}),
  a.sees(p.room,{name:"set",tags:[]}),
  a.sends(p.nested,undefined),
  a.sees(p.room,{name:"nested",door:{width:3},tags:[{mark:"a"},{}]}),
  a.sees(p.marks,"a, none"),
  a.sends(p.push,undefined),
  a.sees(p.sizes,[4]),
  a.sends(p.sketch,undefined),
  a.sees(p.draft,{name:"draft",size:5,tags:[]}),
  a.sends(p.keep,undefined),
  a.sees(p.room,{name:"draft",size:5,tags:[]}),
 ];
});"#,
        42,
        None,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn a_handler_creates_one_pattern_in_several_places() {
    let report = run(
        r#"import {pattern,handler,type PatternState,type Default,type InstanceRef,type Verb,UI} from "@commonfabric/pattern-language";
type Shown={name:string;goods:string[]};
type Shelf={name:string;stock:Default<{good:string}[],[]>};
export const Shop=pattern((s:PatternState<Shelf>)=>({
    name:s.name,goods:s.stock.map(row=>row.good),[UI]:<p>{s.name}</p>,
}));
type State={shops:Default<{shop:InstanceRef<Shown>}[],[]>};
const open=handler<{name:string},State>(({name},s)=>{
 const small=()=>{
  const shop:InstanceRef<Shown>=Shop({name:`${name}, small`,stock:[{good:"tea"}]});
  s.shops.push({shop});
 };
 if (name==="bakery") {
  const shop:InstanceRef<Shown>=Shop({name,stock:[{good:"bread"},{good:"rolls"}]});
  s.shops.push({shop});
 } else if (name==="kiosk") {
  small();
 } else {
  const shop:InstanceRef<Shown>=Shop({name});
  s.shops.push({shop});
 }
});
export default pattern((s:PatternState<State>):{open:Verb<{name:string}>;shops:{name:string;goods:string[]}[]}=>({
    open:open(s),shops:s.shops.map(row=>({name:row.shop.name,goods:row.shop.goods})),
}));"#,
        r#"import {test} from "@commonfabric/pattern-language/test";
import P from "./main.tsx";
export const shops=test("shops",t=>{
 const a=t.owner("ada");
 const p=P({});
 return [
  a.sends(p.open,{name:"bakery"}),
  a.sees(p.shops,[{name:"bakery",goods:["bread","rolls"]}]),
  a.sends(p.open,{name:"kiosk"}),
  a.sends(p.open,{name:"bank"}),
  a.sees(p.shops,[
   {name:"bakery",goods:["bread","rolls"]},{name:"kiosk, small",goods:["tea"]},{name:"bank",goods:[]},
  ]),
 ];
});"#,
        42,
        None,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn a_handler_uses_one_value_library_in_several_places() {
    let report = run(
        r#"import {pattern,handler,type PatternState,type Default,type Verb} from "@commonfabric/pattern-language";
const Scale=pattern((s:PatternState<{by:number}>)=>({result:s.by-3}));
type State={ns:Default<number[],[]>;ends:Default<number[],[]>};
const sort=handler<void,State>((_,s)=>{
 const least=(ns:readonly number[])=>ns.toSorted((a,b)=>(a-b)*Scale({by:4}).result).at(0)??0;
 const most=s.ns.toSorted((a,b)=>(a-b)*Scale({by:2}).result).at(0)??0;
 s.ends=[least(s.ns),least(s.ns.filter(n=>n>2)),most];
});
export default pattern((s:PatternState<State>):{sort:Verb<void>;ends:number[]}=>({sort:sort(s),ends:s.ends}));"#,
        r#"import {test} from "@commonfabric/pattern-language/test";
import P from "./main.tsx";
export const ends=test("ends",t=>{
 const a=t.owner("ada");
 const p=P({ns:[5,9,2]});
 return [a.sends(p.sort,undefined),a.sees(p.ends,[2,5,9])];
});"#,
        42,
        None,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn a_page_with_a_computed_instance_keeps_its_button() {
    let report = run(
        r#"import {pattern,handler,UI,type Default,type InstanceRef,type JSX,type PatternState} from "@commonfabric/pattern-language";
const Greeting=pattern((s:PatternState<{name:string}>)=>({result:"Hello "+s.name}));
type Greets=InstanceRef<{result:string;[UI]?:JSX.Element}>;
const Shown=pattern((s:PatternState<{greeting:Greets}>)=>({[UI]:<p>{s.greeting.result}</p>}));
type State={name:Default<string,"Ada">};
const rename=handler<void,State>((_,s)=>{s.name="Eve";});
export default pattern((s:PatternState<State>)=>{
 const greeting=Greeting({name:s.name});
 return {name:s.name,[UI]:<main><Shown greeting={greeting}/><button onClick={rename(s)}>Rename</button></main>};
});"#,
        r#"import {test,button} from "@commonfabric/pattern-language/test";
import Page from "./main.tsx";
export const rename=test("rename",t=>{
 const ada=t.owner("ada");
 const page=Page({});
 return [ada.sees(page.name,"Ada"),ada.presses(button("Rename",page)),ada.sees(page.name,"Eve")];
});"#,
        42,
        None,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}
