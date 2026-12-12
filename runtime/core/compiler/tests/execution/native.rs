//! Runs a compiled event, policy admission and the first frame through core exec.
use commonfabric_core_compiler::{CompileRequest, CompileResponse, LockMode, compile_in_process};
use commonfabric_core_exec::{
    Datum, Refusal, Row, RowKey, Value, World,
    cfc::Session,
    client::{BrowserSession, BrowserSubscription, First, PlanBytes, views},
    eval::{EvalCounters, Evaluator},
    render,
    runtime::{Change, Destination, RunFault, WritePolicy},
};
use commonfabric_core_ir::{
    identity::{Id, SpaceIdentity},
    plan::*,
};
use commonfabric_core_kernel::{
    Atom, Clearance, Label, LabelDictionary, MemoPosition, make_principal,
};
use commonfabric_core_verify::verify_plan;

#[test]
fn counter_writes_render_and_confidential_events_cannot_write_public_state() {
    let source = r#"
        import {handler,pattern,type PatternState,UI,type Default,type MaxConfidentiality} from '@commonfabric/pattern-language';
        type State={step:Default<number,1>;count:MaxConfidentiality<Default<number,0>,readonly []>};
        const add=handler<{delta:number},State>(({delta},s)=>{s.count+=delta*s.step;});
        const reset=handler<void,State>((_,s)=>{s.count=0;});
        export const Counter=pattern((s:PatternState<State>)=>({
          add:add(s),reset:reset(s),doubled:s.count*2,
          [UI]:<div>{s.count>0 ? <button onClick={reset(s)}>{s.count}</button> : <span>Empty</span>}</div>
        }));
    "#;
    let req = CompileRequest {
        entry: "counter.tsx".into(),
        modules: [("counter.tsx".into(), source.into())].into(),
        lock: None,
        lock_mode: LockMode::Init,
        limits: Default::default(),
    };
    let local = compile_in_process(&req);
    let worker =
        commonfabric_core_compiler::SubprocessCompiler::new("target/debug/commonfabric-compiler");
    let response = worker
        .compile_isolated(&req, std::time::Duration::from_secs(10), 256 << 20)
        .unwrap();
    assert_eq!(local.encode().unwrap(), response.encode().unwrap());
    let CompileResponse::Analyzed {
        executable: Some(a),
        ..
    } = response
    else {
        panic!("{response:?}")
    };
    let (plan, hash) = decode_hashed_executable(&a.plan_bytes).unwrap();
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let session = Session::authenticated(
        "reader".into(),
        public.clone(),
        Clearance::new(&make_principal(0, &[]), &[], MemoPosition::default()),
        vec![],
        vec![],
        0,
    );
    let identity = SpaceIdentity::new(&[8; 32]);
    let mut world = World::default();
    let (&relation, rel) = plan.relations.first_key_value().unwrap();
    let key = RowKey {
        relation,
        id: Id::from_bytes([7; 32]),
    };
    let mut row = Row {
        existence: public.clone(),
        fields: Default::default(),
    };
    for (name, &id) in &a.updated_lock.fields[&relation.0].active {
        let field = FieldId(id);
        let def = &rel.fields[&field];
        let Constant::Value { value, .. } = &plan.constants[def.default.unwrap().0 as usize] else {
            panic!()
        };
        row.fields.insert(
            field,
            commonfabric_core_exec::eval::constant_datum(value, &public),
        );
        world.field_labels.insert((relation, field), public.clone());
        world.destinations.insert(
            Destination::Field(relation, field),
            WritePolicy {
                ceiling: public.clone(),
                integrity: None,
            },
        );
        if let Some(id) = def.write_ceiling {
            world.policies.insert(id, public.clone());
        }
        for kind in ["input", "state"] {
            let input =
                InputId(a.updated_lock.exports.active[&format!("{kind}:entry#Counter.{name}")]);
            world.inputs.insert(input, (key.clone(), field));
        }
    }
    world.rows.insert(key.clone(), row);
    world.existence.insert(relation, public.clone());
    let add = plan
        .interface
        .verbs
        .values()
        .find(|v| v.name.current == Text::from("add"))
        .unwrap()
        .handler;
    let h = &plan.handlers[&add];
    let bindings = Default::default();
    let authority = Default::default();
    let eval = Evaluator::new(
        &verified, &world, &session, &identity, &bindings, &authority,
    );
    let refs = h
        .state
        .values()
        .map(|id| eval.input(*id, &mut labels).unwrap())
        .collect::<Vec<_>>();
    let args = |label| {
        std::iter::once(Datum::new(
            Value::Record([(0, Datum::new(Value::Number(Number::new(3.)), label))].into()),
            public.clone(),
        ))
        .chain(refs.iter().cloned())
        .collect()
    };
    let private = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("alice".into())]],
            integrity: vec![],
        })
        .unwrap();
    let trace = eval
        .trace_handler(add, args(private.clone()), 1, &mut labels, 100000)
        .unwrap();
    assert!(
        matches!(trace.result,Err(ref e) if matches!(e.fault,RunFault::WriteRefused(_))),
        "{:?}",
        trace.result
    );
    assert_eq!(
        eval.handler(add, args(private), 1, &mut labels, 100000),
        Err(Refusal::Refused)
    );
    let changes = eval
        .handler(add, args(public.clone()), 2, &mut labels, 100000)
        .unwrap();
    let [staged] = changes.as_slice() else {
        panic!()
    };
    let Change::Set(row, col, value) = &staged.change else {
        panic!()
    };
    assert_eq!(*value.value, Value::Number(Number::new(3.)));
    world
        .rows
        .get_mut(row)
        .unwrap()
        .fields
        .insert(*col, value.clone());
    let eval = Evaluator::new(
        &verified, &world, &session, &identity, &bindings, &authority,
    );
    let query = |id, labels: &mut LabelDictionary| {
        eval.query(id, &[], labels, 100000, &mut EvalCounters::default())
            .unwrap()
    };
    let (&id, output) = plan.interface.outputs.first_key_value().unwrap();
    let doubled = query(plan.views[&id].query, &mut labels);
    let Value::Record(record) = &*doubled.rows[0].record.value else {
        panic!()
    };
    assert_eq!(
        *record[&output.fields.values().next().unwrap().field.0].value,
        Value::Number(Number::new(6.))
    );
    let view = plan.templates.values().next().unwrap().view;
    let frame = query(plan.views[&view].query, &mut labels);
    let packed = views::pack(&eval, session.clearance(), view, &frame, &mut labels).unwrap();
    let first = First {
        request_id: 1,
        sequence: 1,
        policy: Default::default(),
        session: BrowserSession {
            id: vec![1],
            principal: "reader".into(),
        },
        subscription: BrowserSubscription {
            id: 1,
            space: vec![1],
            instance: vec![2],
            plan: hash,
            view,
            params: vec![],
            window: Default::default(),
        },
        space_position: 1,
        user_position: None,
        rows: vec![],
        plans: vec![PlanBytes {
            hash,
            bytes: a.plan_bytes,
        }],
    };
    let render = first
        .initial_render_with_views(
            &[],
            &[],
            views::diff(&Default::default(), &[((view, 0), packed)].into()),
        )
        .unwrap();
    assert!(render.changes.iter().any(|c| matches!(
        c,
        render::Change::SetHole{value,..} if *value.value==Value::Number(Number::new(3.))
    )));
}
