#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_compiler::{CompileRequest, LockMode, compile_test_bundle};
use commonfabric_core_workloads::pattern_test::{ResultKind, run_test_plan};

#[test]
fn control_steps_use_the_web_presentation() {
    let page = r#"import {pattern, handler, UI, type PatternState} from "@commonfabric/pattern-language";
type State = {count:number};
const add = handler<void,State>((_,s)=>{s.count++;});
export const Page = pattern((s:PatternState<State>)=>({
    count:s.count,
    [UI]: <div>Default</div>,
    [UI.web]: <button onClick={add(s)}>Add</button>
}));"#;
    let test = r#"import {button,test} from "@commonfabric/pattern-language/test";
import {Page} from "./page.tsx";
export const web = test("presses the web button",t=>{
    const ada=t.owner("Ada");
    const page=Page({count:0});
    return [ada.presses(button("Add",page)),ada.sees(page.count,1)];
});"#;
    for source in [
        page.to_owned(),
        page.replace("[UI]: <div>Default</div>,", ""),
    ] {
        let plan = compile_test_bundle(&CompileRequest {
            entry: "main.test.ts".into(),
            modules: [
                ("main.test.ts".into(), test.into()),
                ("page.tsx".into(), source),
            ]
            .into(),
            lock: None,
            lock_mode: LockMode::Init,
            edits: Default::default(),
            limits: Default::default(),
        })
        .unwrap();
        let report = run_test_plan(&plan, 0, None);
        assert_eq!(report.kind, ResultKind::Passed, "{report}");
    }
}

#[test]
fn nested_instance_arguments_check_the_contract_even_when_the_handler_ignores_them() {
    let book = r#"import {handler, pattern, type InstanceRef, type PatternState, type Default} from "@commonfabric/pattern-language";
type Card = { title:string };
type State = {count:Default<number,0>};
const append = handler<{items:{piece:InstanceRef<Card>}[]}, State>((_,s)=>{s.count++;});
export const Book = pattern((s:PatternState<State>)=>({append:append(s),count:s.count}));"#;
    let test = r#"import {test} from "@commonfabric/pattern-language/test";
import {Book} from "./book.tsx";
import {Note} from "./note.tsx";
export const nested = test("nested providers", t=>{
    const ada = t.owner("Ada");
    const note = Note({title:"A"});
    const book = Book({});
    return [
        ada.sends(book.append, {items:[{piece:note},{piece:book}]}).refused("not-found"),
        ada.sends(book.append, {items:[{piece:note}]}),
        ada.sees(book.count, 1)
    ];
});"#;
    let plan = compile_test_bundle(&CompileRequest {
        entry: "main.test.ts".into(),
        modules: [
            ("main.test.ts".into(), test.into()),
            ("book.tsx".into(), book.into()),
            (
                "note.tsx".into(),
                include_str!("../../../../patterns/system/loom/note.tsx").into(),
            ),
        ]
        .into(),
        lock: None,
        lock_mode: LockMode::Init,
        edits: Default::default(),
        limits: Default::default(),
    })
    .unwrap();
    let report = run_test_plan(&plan, 0, None);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn handles_in_map_keys_and_nested_union_payloads_keep_their_enclosing_labels() {
    use commonfabric_core_exec::{Datum, Reference, Value, instances::visit_handles};
    use commonfabric_core_ir::{
        identity::Id,
        plan::{InterfaceId, LineageId, RefKind, TypeDef},
    };
    use commonfabric_core_kernel::{Atom, Label, LabelDictionary};
    use commonfabric_core_workloads::PlanBuilder;
    let mut builder = PlanBuilder::new(LineageId([1; 32]));
    let interface = InterfaceId(4);
    let handle = builder.ty(TypeDef::Reference {
        kind: RefKind::Instance { interface },
    });
    let set = builder.ty(TypeDef::Set { element: handle });
    let union = builder.ty(TypeDef::Union {
        cases: [(7, set)].into(),
    });
    let optional = builder.ty(TypeDef::Optional { value: union });
    let map = builder.ty(TypeDef::Map {
        key: handle,
        value: optional,
    });
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let private = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("Ada".into())]],
            ..Default::default()
        })
        .unwrap();
    let key = Id::from_bytes([1; 32]);
    let value = Id::from_bytes([2; 32]);
    let reference = |id| Datum::new(Value::Reference(Reference::Handle(id)), public.clone());
    let payload = Datum::new(Value::Set(vec![reference(value)]), public.clone());
    let case = Datum::new(Value::Union { tag: 7, payload }, private.clone());
    let items = Datum::new(
        Value::Map(vec![(
            reference(key),
            Datum::new(Value::Some(case), public.clone()),
        )]),
        public.clone(),
    );
    let mut seen = vec![];
    visit_handles(
        &builder.finish(),
        map,
        &items,
        &public,
        &mut labels,
        &mut |id, slot, label| seen.push((id, slot, label)),
    )
    .unwrap();
    assert_eq!(
        seen,
        [(key, interface, public), (value, interface, private)]
    );
}
