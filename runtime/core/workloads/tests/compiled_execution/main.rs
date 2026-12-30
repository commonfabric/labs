//! Runs a compiled event, policy admission and the first frame through core exec.
//! The compiler does not depend on the evaluator, so its execution tests are here.
#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_compiler::{CompileRequest, CompileResponse, LockMode, compile_in_process};
use commonfabric_core_exec::{
    Datum, Refusal, Row, RowKey, Value, World,
    cfc::Session,
    client::{BrowserSession, BrowserSubscription, First, PlanBytes, views},
    eval::{EvalCounters, Evaluator, EventOrigin, OutputRow, QueryBindings, QueryOutput},
    render,
    runtime::{Change, Destination, RunFault, WritePolicy},
};
use commonfabric_core_ir::{
    identity::{Id, SpaceIdentity},
    plan::*,
};
use commonfabric_core_kernel::{
    Atom, Clearance, IntegrityPattern, Label, LabelDictionary, MemoPosition, make_principal,
};
use commonfabric_core_verify::{InstalledPlan, verify_plan, verify_plan_with_imports};
use std::collections::BTreeSet;

#[path = "../../../compiler/tests/fixtures/composites.rs"]
mod composites;
mod dates;
mod row_positions;
mod shared_rows;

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
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    };
    let response = compile_in_process(&req);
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
        Clearance::new(&make_principal(0, &[]), &[], MemoPosition::default(), None),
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
    assert!(matches!(
        eval.handler(add, args(private), 1, &mut labels, 100000),
        Err(Refusal::Denied(_))
    ));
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

use commonfabric_core_compiler::PlanLock;
use commonfabric_core_exec::{Reference, runtime::apply_rows};
use commonfabric_core_kernel::{IntegrityAtom, TimedLabel};

/// Owns only authenticated inputs and the admitted snapshot. All mutations and
/// projections run through the executable decoded from the compiler response.
struct Survey {
    children: PlanTable<Id, World>,
    library: Vec<(InstalledPlan, ViewId)>,
    plan: ExecutablePlan,
    lock: PlanLock,
    world: World,
    labels: LabelDictionary,
    root: String,
    ingress: u64,
    viewer: &'static str,
}

fn text(s: &str) -> Value {
    Value::Text(s.into())
}
fn number(n: f64) -> Value {
    Value::Number(Number::new(n))
}

impl Survey {
    fn new(dir: &str, entry: &str) -> Self {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../base/pattern-language/survey")
            .join(dir);
        let modules = commonfabric_core_compiler::collect_modules(entry, |name| {
            let path = root.join(name);
            if path.is_file() {
                std::fs::read_to_string(path).map(Some)
            } else {
                Ok(None)
            }
        })
        .unwrap();
        let req = CompileRequest {
            entry: entry.into(),
            modules,
            lock: None,
            edits: Default::default(),
            lock_mode: LockMode::Init,
            limits: Default::default(),
        };
        Self::compile(req)
    }

    fn compile(req: CompileRequest) -> Self {
        let response = compile_in_process(&req);
        let CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } = response
        else {
            panic!("{response:?}")
        };
        let mut library = Vec::<(InstalledPlan, ViewId)>::new();
        let lock = compiled.updated_lock;
        for child in compiled.links {
            let imports = library.iter().map(|(plan, _)| plan).collect::<Vec<_>>();
            let installed = InstalledPlan::install_with_imports(
                &child.plan_bytes,
                PlanHash(child.plan_hash),
                &imports,
            )
            .unwrap();
            let view = ViewId(lock.views.active[&format!("{}.[UI]", child.root)]);
            library.push((installed, view));
        }
        let (plan, hash) = decode_hashed_executable(&compiled.plan_bytes).unwrap();
        let imports = library.iter().map(|(plan, _)| plan).collect::<Vec<_>>();
        assert_eq!(
            verify_plan_with_imports(&plan, &imports).unwrap().hash(),
            hash
        );
        let root = compiled.root;
        let mut world = World::default();
        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let private = labels
            .intern(Label {
                confidentiality: vec![vec![Atom::User("alice".into())]],
                integrity: vec![],
            })
            .unwrap();
        for (root, plan) in std::iter::once((root.as_str(), &plan)).chain(library.iter().map(
            |(installed, view)| {
                let path = lock
                    .views
                    .active
                    .iter()
                    .find(|(_, id)| **id == view.0)
                    .unwrap()
                    .0;
                (
                    path.strip_suffix(".[UI]").unwrap(),
                    installed.verified().executable(),
                )
            },
        )) {
            for (&id, policy) in &plan.policies {
                let label = if policy.confidentiality.clauses.is_empty() {
                    &public
                } else {
                    &private
                };
                world.policies.insert(id, label.clone());
                let terms = match &policy.integrity {
                    IntegrityExpr::None => continue,
                    atom @ IntegrityExpr::Atom { .. } => std::slice::from_ref(atom),
                    IntegrityExpr::All { terms } => terms.as_slice(),
                    IntegrityExpr::Any { .. } => panic!("unexpected disjunction"),
                };
                let required = terms
                    .iter()
                    .map(|term| {
                        let IntegrityExpr::Atom { atom } = term else {
                            panic!()
                        };
                        match (atom.kind, atom.parameters.as_slice()) {
                            (
                                commonfabric_core_compiler::POLICY_CERTIFIED,
                                [AtomParameter::Text { value }],
                            ) => IntegrityPattern::PolicyCertified {
                                policy_id: Some(String::from_utf16(&value.to_utf16()).unwrap()),
                                enforcer: None,
                            },
                            (atom_kind::REPRESENTS_PRINCIPAL, _) => {
                                IntegrityPattern::RepresentsPrincipal {
                                    subject: "alice".into(),
                                }
                            }
                            (atom_kind::AUTHORED_BY, _) => IntegrityPattern::AuthoredBy {
                                sender: Some("alice".into()),
                                message_id: None,
                            },
                            _ => panic!("unknown integrity requirement {atom:?}"),
                        }
                    })
                    .collect::<Vec<_>>();
                world.integrity.insert(
                    id,
                    Clearance::new(
                        &make_principal(0, &[Atom::User("alice".into())]),
                        &required,
                        MemoPosition::default(),
                        None,
                    ),
                );
            }
            for (path, &id) in &lock.relations.active {
                let relation = RelationId(id);
                let Some(def) = plan.relations.get(&relation) else {
                    continue;
                };
                world.existence.insert(relation, public.clone());
                world.destinations.insert(
                    Destination::Membership(relation),
                    WritePolicy {
                        ceiling: def
                            .policies
                            .write_ceiling
                            .map(|id| world.policies[&id].clone())
                            .unwrap_or_else(|| public.clone()),
                        integrity: None,
                    },
                );
                let key = RowKey {
                    relation,
                    id: Id::from_bytes([1; 32]),
                };
                let mut row = Row {
                    existence: public.clone(),
                    fields: Default::default(),
                };
                for (name, &col) in &lock.fields[&id].active {
                    let field = FieldId(col);
                    let column = &def.fields[&field];
                    let label = column.floor.map(|p| &world.policies[&p]).unwrap_or(&public);
                    world.field_labels.insert((relation, field), label.clone());
                    world.destinations.insert(
                        Destination::Field(relation, field),
                        WritePolicy {
                            ceiling: column
                                .write_ceiling
                                .or(def.policies.write_ceiling)
                                .map(|id| world.policies[&id].clone())
                                .unwrap_or_else(|| label.clone()),
                            integrity: column
                                .ty
                                .requires_integrity
                                .map(|id| world.integrity[&id].clone()),
                        },
                    );
                    if !path.starts_with(&format!("{root}/")) {
                        continue;
                    }
                    if let Some(default) = column.default {
                        let Constant::Value { value, .. } = &plan.constants[default.0 as usize]
                        else {
                            panic!()
                        };
                        row.fields.insert(
                            field,
                            commonfabric_core_exec::eval::constant_datum(value, label),
                        );
                    }
                    for prefix in ["state", "input"] {
                        let input =
                            InputId(lock.exports.active[&format!("{prefix}:{root}.{name}")]);
                        world.inputs.insert(input, (key.clone(), field));
                    }
                }
                if path.starts_with(&format!("{root}/")) {
                    world.partitions.insert(key.clone(), vec![1]);
                    world.rows.insert(key, row);
                }
            }
        }
        Self {
            children: Default::default(),
            library,
            plan,
            lock,
            world,
            labels,
            root,
            ingress: 0,
            viewer: "alice",
        }
    }

    fn session(&self) -> Session {
        Session::authenticated(
            self.viewer.into(),
            self.labels.public(),
            Clearance::new(
                &make_principal(0, &[Atom::User(self.viewer.into())]),
                &[],
                MemoPosition::default(),
                None,
            ),
            vec![1],
            vec![],
            172800,
        )
    }

    fn relation(&self, name: &str) -> RelationId {
        RelationId(self.lock.relations.active[&format!("{}.{name}", self.root)])
    }

    fn field(&self, rel: RelationId, name: &str) -> FieldId {
        FieldId(self.lock.fields[&rel.0].active[name])
    }

    fn input(&self, name: &str) -> (RowKey, FieldId) {
        self.world.inputs
            [&InputId(self.lock.exports.active[&format!("input:{}.{name}", self.root)])]
            .clone()
    }

    fn value(&self, v: Value) -> Datum {
        Datum::new(v, self.labels.public())
    }

    // Structural records use lexicographic field order. Stored rows instead
    // use the field IDs from the reconciled lock.
    fn record(&self, values: Vec<Value>) -> Value {
        Value::Record(
            values
                .into_iter()
                .enumerate()
                .map(|(i, v)| (i as u32, self.value(v)))
                .collect(),
        )
    }

    fn invoke(&mut self, name: &str, event: Value, label: TimedLabel) -> Result<(), RunFault> {
        let handler = HandlerId(self.lock.handlers.active[&format!("entry#{name}")]);
        self.dispatch(None, handler, event, label)
    }

    fn dispatch(
        &mut self,
        child: Option<PlanHash>,
        handler: HandlerId,
        event: Value,
        label: TimedLabel,
    ) -> Result<(), RunFault> {
        self.dispatch_writes(child, handler, event, label)
            .map(|_| ())
    }

    fn dispatch_writes(
        &mut self,
        child: Option<PlanHash>,
        handler: HandlerId,
        event: Value,
        label: TimedLabel,
    ) -> Result<Vec<commonfabric_core_exec::runtime::Staged>, RunFault> {
        self.ingress += 1;
        let imports = self.library.iter().map(|(p, _)| p).collect::<Vec<_>>();
        let verified = match child {
            Some(hash) => imports
                .iter()
                .find(|p| p.verified().hash() == hash)
                .unwrap()
                .verified(),
            None => verify_plan_with_imports(&self.plan, &imports).unwrap(),
        };
        let session = self.session();
        let identity = SpaceIdentity::new(&[8; 32]);
        let bindings = Default::default();
        let authority = Default::default();
        let mut eval = Evaluator::new(
            &verified,
            &self.world,
            &session,
            &identity,
            &bindings,
            &authority,
        );
        // Only an event that a session sent makes its sender the author of what it writes.
        eval.origin = EventOrigin::Session;
        let mut args = vec![Datum::new(event, label)];
        for input in verified.executable().handlers[&handler].state.values() {
            args.push(eval.input(*input, &mut self.labels).unwrap());
        }
        let changes = match eval.handler(
            handler,
            args.clone(),
            self.ingress,
            &mut self.labels,
            1_000_000,
        ) {
            Ok(changes) => changes,
            Err(
                Refusal::Handler
                | Refusal::Denied(_)
                | Refusal::Unavailable
                | Refusal::Evidence
                | Refusal::Observed(_),
            ) => {
                let trace = eval
                    .trace_handler(handler, args, self.ingress, &mut self.labels, 1_000_000)
                    .unwrap();
                return Err(trace.result.unwrap_err().fault);
            }
            Err(e) => panic!("{handler:?} refused before execution: {e:?}"),
        };
        apply_rows(&mut self.world, &changes, &[1]);
        Ok(changes)
    }

    fn send(&mut self, name: &str, values: Vec<Value>) {
        self.invoke(name, self.record(values), self.labels.public())
            .unwrap()
    }

    fn query(&mut self, id: QueryId) -> Vec<Datum> {
        self.measured_query(id, &mut EvalCounters::default())
    }

    fn measured_query(&mut self, id: QueryId, counts: &mut EvalCounters) -> Vec<Datum> {
        self.query_output(id, counts)
            .rows
            .into_iter()
            .map(|row| row.record)
            .collect()
    }

    fn query_output(&mut self, id: QueryId, counts: &mut EvalCounters) -> QueryOutput {
        self.query_with_budget(id, counts, 1_000_000)
            .unwrap_or_else(|e| panic!("{id:?} {e:?}"))
    }

    fn query_with_budget(
        &mut self,
        id: QueryId,
        counts: &mut EvalCounters,
        budget: u64,
    ) -> Result<QueryOutput, Refusal> {
        let imports = self.library.iter().map(|(p, _)| p).collect::<Vec<_>>();
        let verified = verify_plan_with_imports(&self.plan, &imports).unwrap();
        let session = self.session();
        let identity = SpaceIdentity::new(&[8; 32]);
        let bindings = Default::default();
        let authority = Default::default();
        let eval = Evaluator::new(
            &verified,
            &self.world,
            &session,
            &identity,
            &bindings,
            &authority,
        );
        eval.query(id, &[], &mut self.labels, budget, counts)
    }

    fn output(&mut self, name: &str) -> Value {
        let mut rows = self.outputs(name);
        assert_eq!(rows.len(), 1);
        rows.pop().unwrap()
    }

    fn outputs(&mut self, name: &str) -> Vec<Value> {
        let (id, out) = self
            .plan
            .interface
            .outputs
            .iter()
            .find(|(_, v)| v.name.current == Text::from(name))
            .unwrap();
        let field = out.fields.values().next().unwrap().field.0;
        let rows = self.query(self.plan.views[id].query);
        rows.iter()
            .map(|row| {
                let Value::Record(record) = &*row.value else {
                    panic!()
                };
                (*record[&field].value).clone()
            })
            .collect()
    }

    fn projected_text(&mut self) -> Vec<Text> {
        let mut values = vec![];
        for id in self.plan.queries.keys().copied().collect::<Vec<_>>() {
            for row in self.query(id) {
                let Value::Record(record) = &*row.value else {
                    panic!()
                };
                for v in record.values() {
                    if let Value::Text(t) = &*v.value {
                        values.push(t.clone())
                    }
                }
            }
        }
        values
    }

    fn bind_profile(&mut self, name_field: &str, verified: bool) {
        let public = self.labels.public();
        let (binding, field) = self.input("profile");
        let ty = self.plan.relations[&binding.relation].fields[&field].ty.ty;
        let TypeDef::Reference {
            kind: RefKind::RowRef { row_type },
        } = self.plan.types[ty.0 as usize]
        else {
            panic!()
        };
        let relation = *self
            .plan
            .relations
            .iter()
            .find(|(_, def)| def.row_type == row_type)
            .unwrap()
            .0;
        let key = RowKey {
            relation,
            id: Id::from_bytes([2; 32]),
        };
        self.world.rows.insert(
            key.clone(),
            Row {
                existence: public.clone(),
                fields: [
                    (
                        self.field(relation, "principal"),
                        self.value(Value::Principal("alice".into())),
                    ),
                    (self.field(relation, name_field), self.value(text("Alice"))),
                ]
                .into(),
            },
        );
        self.world.partitions.insert(key.clone(), vec![1]);
        let profile = Value::Reference(Reference::Row(key));
        self.world
            .rows
            .get_mut(&binding)
            .unwrap()
            .fields
            .insert(field, Datum::new(profile.clone(), public.clone()));
        if !verified {
            return;
        }
        let proof = self
            .labels
            .intern(Label {
                confidentiality: vec![],
                integrity: vec![IntegrityAtom::RepresentsPrincipal {
                    subject: "alice".into(),
                }],
            })
            .unwrap();
        self.world
            .rows
            .get_mut(&binding)
            .unwrap()
            .fields
            .insert(field, Datum::new(profile, proof));
    }

    fn only_row(&self, collection: &str) -> RowKey {
        let rows = self
            .world
            .rows
            .keys()
            .filter(|k| k.relation == self.relation(collection))
            .collect::<Vec<_>>();
        assert_eq!(rows.len(), 1);
        rows[0].clone()
    }
}

#[test]
fn lunch_poll_requires_a_verified_profile_and_admits_only_public_host_edits() {
    let mut app = Survey::new("lunch-poll", "main.tsx");
    let public = app.labels.public();
    app.bind_profile("name", false);
    assert_eq!(
        app.invoke("join", app.record(vec![]), public.clone()),
        Err(RunFault::ReadRefused)
    );
    app.bind_profile("name", true);
    let event = app.record(vec![app.record(vec![text("Noodles")])]);
    assert_eq!(
        app.invoke("addOption", event.clone(), public.clone()),
        Err(RunFault::FailedAssertion(
            "Only the host can change the poll.".into()
        ))
    );
    app.send("join", vec![]);
    assert_eq!(app.output("joined"), Value::Bool(true));
    let private = app
        .labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("alice".into())]],
            integrity: vec![],
        })
        .unwrap();
    assert!(matches!(
        app.invoke("addOption", event.clone(), private),
        Err(RunFault::WriteRefused(_))
    ));
    app.invoke("addOption", event, public).unwrap();
    let option = app.only_row("options");
    let ballot = vec![Value::Enum(0), Value::Reference(Reference::Row(option))];
    app.send("cast", ballot.clone());
    let vote = app.only_row("votes");
    let mark = &app.world.rows[&vote].fields[&app.field(vote.relation, "mark")];
    assert!(
        app.labels
            .resolve(&mark.label)
            .unwrap()
            .integrity()
            .iter()
            .any(|atom| matches!(atom,IntegrityAtom::AuthoredBy{sender,..} if sender=="alice"))
    );
    assert!(matches!(app.output("winner"), Value::Record(_)));
    let Value::Array(tallies) = app.output("tallies") else {
        panic!()
    };
    let Value::Record(result) = &*tallies[0].value else {
        panic!()
    };
    assert_eq!(*result[&0].value, number(1.));
    assert!(app.projected_text().contains(&"Noodles".into()));
    app.send("logVisit", vec![ballot[1].clone(), Value::Undefined]);
    let visit = app.only_row("visits");
    assert_eq!(
        *app.world.rows[&visit].fields[&app.field(visit.relation, "title")].value,
        text("Noodles")
    );
    app.send("cast", ballot.clone());
    assert_eq!(app.output("winner"), Value::Undefined);
    app.send("cast", ballot);
    app.send("reset", vec![]);
    assert_eq!(app.output("winner"), Value::Undefined);
}

#[test]
fn topics_files_selects_and_posts_through_the_compiled_ui() {
    let mut app = Survey::new("topics", "ui.tsx");
    let filing = app.record(vec![
        text("Alice"),
        text("Details"),
        Value::Array(vec![]),
        text("Agenda"),
    ]);
    let other = app.record(vec![
        text("Alice"),
        text("Later"),
        Value::Array(vec![]),
        text("Minutes"),
    ]);
    app.send(
        "file",
        vec![Value::Array(vec![app.value(filing), app.value(other)])],
    );
    let relation = app.relation("topics");
    let field = app.field(relation, "number");
    let topics = app
        .world
        .rows
        .iter()
        .filter(|(k, _)| k.relation == relation)
        .map(|(k, r)| {
            let Value::Number(n) = &*r.fields[&field].value else {
                panic!()
            };
            (*n, k.clone())
        })
        .collect::<Vec<_>>();
    assert_eq!(topics.len(), 2);
    let topic = topics
        .iter()
        .find(|(n, _)| *n == Number::new(1.))
        .unwrap()
        .1
        .clone();
    assert!(topics.iter().any(|(n, _)| *n == Number::new(2.)));
    app.send("selectTopic", vec![number(1.)]);
    assert!(app.projected_text().contains(&"Details".into()));
    let reply = app.record(vec![
        text("Alice"),
        Value::Array(vec![]),
        Value::Bool(false),
        text("First reply"),
        Value::Reference(Reference::Row(topic.clone())),
    ]);
    app.send("comment", vec![Value::Array(vec![app.value(reply)])]);
    assert_eq!(
        *app.world.rows[&topic].fields[&app.field(topic.relation, "commentCount")].value,
        number(1.)
    );
    assert!(app.projected_text().contains(&"First reply".into()));
    app.send("setQuery", vec![app.record(vec![text("agen")])]);
    app.send("setMode", vec![Value::Enum(1)]);
    let results = app.projected_text();
    assert!(results.contains(&"Agenda".into()));
    assert!(!results.contains(&"Minutes".into()));
}

#[test]
fn topics_dispatches_tagged_actions_and_projects_activity() {
    let mut app = Survey::new("topics", "main.ts");
    app.bind_profile("displayName", true);
    let signature = Value::Union {
        tag: 0,
        payload: app.value(app.record(vec![text("agent"), text("Alice")])),
    };
    app.send(
        "file",
        vec![text("Details"), signature.clone(), text("Agenda")],
    );
    assert_eq!(app.output("filedCount"), number(1.));
    let topic = Value::Reference(Reference::Row(app.only_row("topics")));
    app.send("selectTopic", vec![number(1.)]);
    let action = Value::Union {
        tag: 0,
        payload: app.value(app.record(vec![text("add"), text("First reply")])),
    };
    app.send("comment", vec![action, signature, topic]);
    let Value::Array(comments) = app.output("comments") else {
        panic!()
    };
    assert_eq!(comments.len(), 1);
    let (&view, output) = app
        .plan
        .interface
        .outputs
        .iter()
        .find(|(_, out)| out.name.current == Text::from("activity"))
        .unwrap();
    let count = output
        .fields
        .values()
        .find(|field| field.name.current == Text::from("commentCount"))
        .unwrap()
        .field;
    let activity = app.plan.views[&view].query;
    let cards = app.query(activity);
    assert_eq!(cards.len(), 1);
    let Value::Record(card) = &*cards[0].value else {
        panic!()
    };
    assert_eq!(*card[&count.0].value, number(1.));
    // Atomic admission joins the previous private query label into the
    // public mode write. Exercise search on a preexisting words-mode snapshot.
    let search = app.record(vec![Value::Enum(2), text("agen")]);
    assert!(matches!(
        app.invoke("setSearch", search, app.labels.public()),
        Err(RunFault::WriteRefused(_))
    ));
    for (name, value) in [("mode", Value::Enum(2)), ("query", text("agen"))] {
        let (key, id) = app.input(name);
        let field = app
            .world
            .rows
            .get_mut(&key)
            .unwrap()
            .fields
            .get_mut(&id)
            .unwrap();
        *field = Datum::new(value, field.label.clone());
    }
    assert!(app.query(activity).is_empty());
    let Value::Array(hits) = app.output("textHits") else {
        panic!()
    };
    assert_eq!(hits.len(), 1);
}

struct Snapshot<'a> {
    children: &'a PlanTable<Id, World>,
    plan: &'a ExecutablePlan,
    library: &'a [(InstalledPlan, ViewId)],
    world: &'a World,
}

// The test host binds one provider per singleton application site.
impl QueryBindings for Snapshot<'_> {
    fn input(&self, _: InputId, _: &PlanTable<ParameterId, Datum>) -> Result<QueryOutput, Refusal> {
        Err(Refusal::Missing)
    }

    fn collection_point(&self, _: &FieldUse, _: &Datum) -> Result<QueryOutput, Refusal> {
        Err(Refusal::Missing)
    }

    fn project(&self, operator: &Operator, rows: &[OutputRow]) -> Result<QueryOutput, Refusal> {
        let (Operator::PerRow { sub_plan, .. }, [row]) = (operator, rows) else {
            return Err(Refusal::InvalidInput);
        };
        let instance = Id::from_bytes(self.plan.sub_plans[sub_plan].site.0);
        let label = row.record.label.clone();
        Ok(QueryOutput {
            rows: vec![OutputRow {
                record: Datum::new(Value::Reference(Reference::Handle(instance)), label.clone()),
                ..row.clone()
            }],
            existence: label,
            cursors: Default::default(),
        })
    }
}

impl render::Snapshot for Snapshot<'_> {
    fn child(
        &self,
        key: &render::ChildKey,
        _: &PlanTable<InputId, Datum>,
        _: &mut commonfabric_core_kernel::LabelDictionary,
    ) -> Result<render::ChildSnapshot<'_>, Refusal> {
        let (target, instance) = match key {
            render::ChildKey::Member { instance, .. } => {
                let site = self
                    .plan
                    .sub_plans
                    .values()
                    .find(|sub| sub.site.0 == *instance.as_bytes())
                    .ok_or(Refusal::Missing)?;
                (&site.target, instance.as_bytes().to_vec())
            }
            render::ChildKey::Application {
                target,
                site,
                owner,
                ..
            } => {
                let mut instance = site.0.to_vec();
                if let Some(row) = owner {
                    instance.extend(row.as_bytes());
                }
                (target, instance)
            }
        };
        let SubPlanTarget::Plan { hash } = target else {
            return Err(Refusal::Missing);
        };
        let (installed, view) = self
            .library
            .iter()
            .find(|(p, _)| p.verified().hash() == *hash)
            .ok_or(Refusal::Missing)?;
        Ok(render::ChildSnapshot {
            confirmed: None,
            installed,
            view: *view,
            world: match key {
                render::ChildKey::Application {
                    owner: Some(owner), ..
                } => self.children.get(owner).unwrap_or(self.world),
                _ => self.world,
            },
            instance,
            provider: None,
        })
    }

    fn reference(
        &self,
        _: &commonfabric_core_exec::subs::Subscription,
        _: Option<&commonfabric_core_exec::eval::OutputRow>,
        _: InputId,
        binding: &Binding,
    ) -> Result<Datum, Refusal> {
        let Binding::Collection { relation } = binding else {
            return Err(Refusal::Missing);
        };
        let label = self.world.existence.get(relation).ok_or(Refusal::Missing)?;
        let mut handle = [0; 32];
        handle[..4].copy_from_slice(&relation.0.to_le_bytes());
        Ok(Datum::new(
            Value::Reference(Reference::Handle(Id::from_bytes(handle))),
            label.clone(),
        ))
    }

    fn minimum(&self, _: InterfaceId, _: Id) -> Result<(ExportFieldId, Datum), Refusal> {
        Err(Refusal::Missing)
    }
}

impl Survey {
    fn paint(&mut self, tree: &mut render::Composition) -> Vec<render::Command> {
        self.try_paint(tree).unwrap()
    }

    fn try_paint(
        &mut self,
        tree: &mut render::Composition,
    ) -> Result<Vec<render::Command>, Refusal> {
        self.paint_with_budget(tree, &mut EvalCounters::default(), 1_000_000)
    }

    fn paint_with_budget(
        &mut self,
        tree: &mut render::Composition,
        counters: &mut EvalCounters,
        fuel: u64,
    ) -> Result<Vec<render::Command>, Refusal> {
        let imports = self.library.iter().map(|(p, _)| p).collect::<Vec<_>>();
        let plan = verify_plan_with_imports(&self.plan, &imports).unwrap();
        let session = self.session();
        let request = commonfabric_core_exec::subs::Subscription {
            space: vec![1],
            instance: vec![2],
            plan: plan.hash(),
            view: ViewId(self.lock.views.active[&format!("{}.[UI]", self.root)]),
            display: session.clearance().clone(),
            session: session.clone(),
            parameters: vec![],
            window: Default::default(),
        };
        let identity = SpaceIdentity::new(&[8; 32]);
        let bindings = Default::default();
        let authority = Default::default();
        let mut eval = Evaluator::new(
            &plan,
            &self.world,
            &session,
            &identity,
            &bindings,
            &authority,
        );
        let snapshot = Snapshot {
            children: &self.children,
            plan: &self.plan,
            library: &self.library,
            world: &self.world,
        };
        eval.query_bindings = Some(&snapshot);
        tree.refresh(&eval, &request, &snapshot, &mut self.labels, counters, fuel)
            .map(|batch| batch.commands)
    }
}

fn rendered(commands: &[render::Command], expected: Value) -> &Datum {
    commands
        .iter()
        .find_map(|cmd| match cmd {
            render::Command::Render(render::Change::SetHole { value, .. })
                if *value.value == expected =>
            {
                Some(value)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing {expected:?} in {commands:?}"))
}

#[test]
fn home_mounts_removes_and_readds_an_item_with_a_fresh_owner() {
    let mut app = Survey::compile(composites::home());
    let mut tree = render::Composition::default();
    let first = app.paint(&mut tree);
    rendered(&first, number(0.));
    assert!(first.iter().any(|cmd| matches!(
        cmd,
        render::Command::MountSlot {
            key: render::ChildKey::Application { owner: None, .. },
            ..
        }
    )));
    let mut prior = None;
    for _ in 0..2 {
        app.send("add", vec![text("Notes")]);
        app.send("add", vec![text("Notes")]);
        let item = app.only_row("favorites");
        assert_ne!(prior, Some(item.id));
        prior = Some(item.id);
        let added = app.paint(&mut tree);
        rendered(&added, text("Notes"));
        rendered(&added, number(1.));
        assert!(added.iter().any(|cmd|matches!(cmd,render::Command::MountSlot{key:render::ChildKey::Application{owner:Some(owner),..},..} if *owner==item.id)));
        app.send("remove", vec![Value::Reference(Reference::Row(item))]);
        assert_eq!(app.output("count"), number(0.));
        let removed = app.paint(&mut tree);
        rendered(&removed, number(0.));
        assert!(removed.iter().any(|cmd| matches!(
            cmd,
            render::Command::Render(render::Change::SetRegion { .. })
        )));
    }
}

#[test]
fn fabrichat_routes_thread_input_and_keeps_both_drafts_private() {
    let mut app = Survey::compile(composites::fabrichat());
    let mut tree = render::Composition::default();
    app.send("edit", vec![app.record(vec![text("room draft")])]);
    app.send("post", vec![text("Lunch?")]);
    let message = app.only_row("messages");
    let first = app.paint(&mut tree);
    rendered(&first, text("Lunch?"));
    let room = rendered(&first, text("room draft"));
    let (plan, view) = app
        .library
        .iter()
        .find(|(p, _)| !p.verified().executable().handlers.is_empty())
        .unwrap();
    let editor = plan.verified();
    let hash = editor.hash();
    assert!(editor.executable().views.contains_key(view));
    let instance = first
        .iter()
        .find_map(|cmd| match cmd {
            render::Command::MountSlot {
                instance,
                plan,
                key:
                    render::ChildKey::Application {
                        owner: Some(owner), ..
                    },
                ..
            } if *plan == hash && *owner == message.id => Some(*instance),
            _ => None,
        })
        .unwrap();
    let (_, mounted, template, _) = tree
        .mounted(&render::InstanceRef::Explicit(instance))
        .unwrap();
    assert_eq!(mounted, hash);
    let template = &editor.executable().templates[&template];
    let (name, binding) = render::event_binding(&template.root, &mut 0).unwrap();
    assert_eq!(*name, "cf-input".into());
    let EventBindingTarget::Handler { handler } = binding.target else {
        panic!()
    };
    assert!(
        matches!(&binding.arguments[&FieldId(0)],EventArgument::Payload{name} if *name==Text::from("detail"))
    );
    app.dispatch(
        Some(hash),
        handler,
        app.record(vec![app.record(vec![text("thread draft")])]),
        app.labels.public(),
    )
    .unwrap();
    app.send(
        "reply",
        vec![Value::Reference(Reference::Row(message)), text("Noon!")],
    );
    let next = app.paint(&mut tree);
    rendered(&next, text("Noon!"));
    rendered(&next, number(1.));
    let thread = rendered(&next, text("thread draft"));
    let bob = Clearance::new(
        &make_principal(0, &[Atom::User("bob".into())]),
        &[],
        MemoPosition::default(),
        None,
    );
    for draft in [room, thread] {
        assert!(
            commonfabric_core_exec::cfc::readable(
                draft,
                app.session().clearance(),
                &mut app.labels
            )
            .unwrap()
        );
        assert!(!commonfabric_core_exec::cfc::readable(draft, &bob, &mut app.labels).unwrap());
    }
    let (row, field) = app.input("draft");
    assert_eq!(
        *app.world.rows[&row].fields[&field].value,
        text("room draft")
    );
    assert_eq!(app.output("replyCount"), number(1.));
}

impl Survey {
    /// Supplies a provider's existing data under its locked relation and field IDs.
    fn supply(&mut self, collection: &str, id: u8, fields: &[(&str, Datum)]) -> RowKey {
        let relation = self.relation(collection);
        let key = RowKey {
            relation,
            id: Id::from_bytes([id; 32]),
        };
        let row = Row {
            existence: self.labels.public(),
            fields: fields
                .iter()
                .map(|(name, value)| (self.field(relation, name), value.clone()))
                .collect(),
        };
        self.world.partitions.insert(key.clone(), vec![1]);
        assert!(self.world.rows.insert(key.clone(), row).is_none());
        key
    }
}

fn reference(key: &RowKey) -> Value {
    Value::Reference(Reference::Row(key.clone()))
}

fn owners(commands: &[render::Command]) -> Vec<Id> {
    commands
        .iter()
        .filter_map(|cmd| match cmd {
            render::Command::MountSlot {
                key:
                    render::ChildKey::Application {
                        owner: Some(id), ..
                    },
                ..
            } => Some(*id),
            _ => None,
        })
        .collect()
}

#[test]
fn mixed_list_requires_certified_titles_and_filters_edited_rows_in_order() {
    let mut app = Survey::compile(composites::mixed_list());
    let proof = app
        .labels
        .intern(Label {
            integrity: vec![IntegrityAtom::PolicyCertified {
                policy_id: "title-review".into(),
                enforcer: None,
            }],
            ..Default::default()
        })
        .unwrap();
    let note = app.supply(
        "items",
        2,
        &[
            ("title", app.value(text("Memo"))),
            (
                "body",
                app.value(Value::Union {
                    tag: 0,
                    payload: app.value(app.record(vec![text("note"), text("Hello")])),
                }),
            ),
            ("order", app.value(number(20.))),
            ("seen", app.value(Value::Bool(false))),
        ],
    );
    let task = app.supply(
        "items",
        3,
        &[
            ("title", Datum::new(text("Review"), proof.clone())),
            (
                "body",
                app.value(Value::Union {
                    tag: 1,
                    payload: app.value(app.record(vec![text("task"), number(7.)])),
                }),
            ),
            ("order", app.value(number(10.))),
            ("seen", app.value(Value::Bool(false))),
        ],
    );
    // The row of a note without that proof is not drawn. The other one is.
    let only_task = |app: &mut Survey| {
        let page = app.paint(&mut Default::default());
        assert_eq!(owners(&page), [task.id]);
        rendered(&page, number(7.));
        let failed = page.iter().filter(|c| {
            matches!(c, render::Command::Minimum { text: Some(shown), .. }
                if *shown.value == text("This page does not exist, or you cannot open it."))
        });
        assert_eq!(failed.count(), 1);
    };
    only_task(&mut app);
    let title = app.field(note.relation, "title");
    let unrelated = app
        .labels
        .intern(Label {
            integrity: vec![IntegrityAtom::PolicyCertified {
                policy_id: "other-review".into(),
                enforcer: None,
            }],
            ..Default::default()
        })
        .unwrap();
    app.world
        .rows
        .get_mut(&note)
        .unwrap()
        .fields
        .insert(title, Datum::new(text("Memo"), unrelated));
    only_task(&mut app);
    app.world
        .rows
        .get_mut(&note)
        .unwrap()
        .fields
        .insert(title, Datum::new(text("Memo"), proof));
    let mut tree = render::Composition::default();
    let first = app.paint(&mut tree);
    assert_eq!(app.outputs("unread"), [text("Review"), text("Memo")]);
    assert_eq!(owners(&first), [task.id, note.id]);
    rendered(&first, text("Hello"));
    rendered(&first, number(7.));
    app.send("mark", vec![reference(&task), Value::Bool(true)]);
    assert_eq!(app.outputs("unread"), [text("Memo")]);
    let removed = app.paint(&mut tree);
    assert!(removed.iter().any(
        |c| matches!(c,render::Command::Render(render::Change::ListRemove{key,..}) if *key==task.id)
    ));
    app.send("mark", vec![reference(&task), Value::Bool(false)]);
    assert_eq!(owners(&app.paint(&mut tree)), [task.id]);
    assert_eq!(app.outputs("unread"), [text("Review"), text("Memo")]);
}

#[test]
fn mixed_board_creates_orders_and_moves_cards_through_shared_status_fields() {
    let mut app = Survey::compile(composites::mixed_board());
    let mut tree = render::Composition::default();
    let counts =
        |app: &mut Survey| ["openCount", "doingCount", "doneCount"].map(|name| app.output(name));
    assert_eq!(counts(&mut app), [number(0.), number(0.), number(0.)]);
    let open = Value::Enum(2);
    let doing = Value::Enum(0);
    let done = Value::Enum(1);
    let a = app.supply("providers", 2, &[("status", app.value(open.clone()))]);
    let b = app.supply("providers", 3, &[("status", app.value(open.clone()))]);
    app.send("create", vec![number(20.), reference(&a), text("Ship")]);
    let ship = app.only_row("cards");
    app.send("create", vec![number(10.), reference(&b), text("Test")]);
    let test = app
        .world
        .rows
        .keys()
        .find(|k| k.relation == ship.relation && **k != ship)
        .unwrap()
        .clone();
    assert_eq!(counts(&mut app), [number(2.), number(0.), number(0.)]);
    let first = app.paint(&mut tree);
    assert_eq!(owners(&first), [test.id, ship.id]);
    let private = app
        .labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("alice".into())]],
            ..Default::default()
        })
        .unwrap();
    let event = app.record(vec![reference(&ship), number(5.), done.clone()]);
    assert!(matches!(
        app.invoke("move", event, private),
        Err(RunFault::WriteRefused(_))
    ));
    assert_eq!(counts(&mut app), [number(2.), number(0.), number(0.)]);
    assert!(app.paint(&mut tree).is_empty());
    rendered(&first, text("Ship"));
    rendered(&first, text("Test"));
    for (status, expected, badge) in [
        (doing, [1., 1., 0.], "Active"),
        (done, [1., 0., 1.], "Completed"),
        (open, [2., 0., 0.], "Active"),
    ] {
        app.send("move", vec![reference(&ship), number(5.), status.clone()]);
        assert_eq!(counts(&mut app), expected.map(number));
        assert_eq!(
            *app.world.rows[&a].fields[&app.field(a.relation, "status")].value,
            status
        );
        let moved = app.paint(&mut tree);
        assert_eq!(owners(&moved), [ship.id]);
        rendered(&moved, text(badge));
    }
    assert_eq!(
        owners(&app.paint(&mut Default::default())),
        [ship.id, test.id]
    );
}

#[test]
#[ignore = "a view that selects a row by a stored field reads every row; see Lookups in docs/plans/language-and-runtime-features.md"]
fn selected_discussion_reads_only_matching_rows_beyond_one_array() {
    let mut app = Survey::new("topics", "main.ts");
    app.bind_profile("displayName", true);
    let signature = Value::Union {
        tag: 0,
        payload: app.value(app.record(vec![text("agent"), text("Alice")])),
    };
    app.send(
        "file",
        vec![text("Details"), signature.clone(), text("Agenda")],
    );
    let first = app.only_row("topics");
    let field = app.field(first.relation, "number");
    let mut last = first.clone();
    for n in 2..=4222u32 {
        let mut id = [2; 32];
        id[..4].copy_from_slice(&n.to_le_bytes());
        last.id = Id::from_bytes(id);
        let mut row = app.world.rows[&first].clone();
        row.fields
            .insert(field, app.value(Value::Some(app.value(number(n as f64)))));
        app.world.rows.insert(last.clone(), row);
    }
    let action = Value::Union {
        tag: 0,
        payload: app.value(app.record(vec![text("add"), text("A reply")])),
    };
    let target = Value::Reference(Reference::Row(last));
    app.send("comment", vec![action, signature, target.clone()]);
    let reply = app.only_row("comments");
    let parent = app.field(reply.relation, "topic");
    for n in 2..=4222u32 {
        let mut id = [3; 32];
        id[..4].copy_from_slice(&n.to_le_bytes());
        let mut row = app.world.rows[&reply].clone();
        row.fields.insert(
            parent,
            app.value(Value::Reference(Reference::Row(first.clone()))),
        );
        app.world.rows.insert(
            RowKey {
                relation: reply.relation,
                id: Id::from_bytes(id),
            },
            row,
        );
    }
    app.send("selectTopic", vec![number(4222.)]);
    let Value::Some(selected) = app.output("selected") else {
        panic!()
    };
    assert_eq!(*selected.value, target);
    let Value::Array(replies) = app.output("comments") else {
        panic!()
    };
    assert_eq!(replies.len(), 1);
    assert_eq!(*replies[0].value, Value::Reference(Reference::Row(reply)));
    app.send("selectTopic", vec![number(2.)]);
    assert_eq!(app.output("comments"), Value::Array(vec![]));
}

impl Survey {
    fn source(source: &str) -> Self {
        Self::compile(CompileRequest {
            entry: "entry.tsx".into(),
            modules: [("entry.tsx".into(), source.into())].into(),
            lock: None,
            edits: Default::default(),
            lock_mode: LockMode::Init,
            limits: Default::default(),
        })
    }

    fn set_input(&mut self, name: &str, value: Value) {
        let (row, field) = self.input(name);
        let datum = if self.plan.relations[&row.relation].fields[&field]
            .ty
            .optional
            && value != Value::Undefined
        {
            self.value(Value::Some(self.value(value)))
        } else {
            self.value(value)
        };
        self.world
            .rows
            .get_mut(&row)
            .unwrap()
            .fields
            .insert(field, datum);
    }
}

fn unwrap_present(v: Value) -> Value {
    match v {
        Value::Some(inner) => (*inner.value).clone(),
        other => other,
    }
}

#[test]
fn membership_and_lookup_observe_the_probe_label_even_for_equal_zeros() {
    let mut app = Survey::source(
        r#"
        import {handler, pattern, type Default, type PatternState} from '@commonfabric/pattern-language';
        type State = { found: Default<boolean, false> };
        type Probe = { key: number };
        const contains = handler<Probe, State>((e, s) => {
            const seen = new Set([0]);
            s.found = seen.has(e.key);
        });
        const lookup = handler<Probe, State>((e, s) => {
            const entries = new Map<number, boolean>();
            entries.set(0, true);
            s.found = entries.get(e.key) ?? false;
        });
        export default pattern((s: PatternState<State>) => ({
            contains: contains(s), lookup: lookup(s), found: s.found
        }));
        "#,
    );
    let private = app
        .labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("alice".into())]],
            ..Label::default()
        })
        .unwrap();
    for handler in ["contains", "lookup"] {
        let probe = Datum::new(number(-0.0), private.clone());
        let event = Value::Record([(0, probe)].into());
        assert!(matches!(
            app.invoke(handler, event, app.labels.public()),
            Err(RunFault::WriteRefused(_))
        ));
        app.send(handler, vec![number(1.0)]);
        assert_eq!(app.output("found"), Value::Bool(false));
        app.send(handler, vec![number(-0.0)]);
        assert_eq!(app.output("found"), Value::Bool(true));
    }
}

#[test]
fn sender_event_fields_reach_the_handler_unchanged() {
    let mut app = Survey::source(
        r#"
        import {handler, pattern, type AdmitsSender, type Default, type PatternState} from '@commonfabric/pattern-language';
        type State = { flavor: Default<string, "">; note: Default<string, ""> };
        const leaveNote = handler<AdmitsSender<{ flavor: string; note: string }>, State>(
            ({ flavor, note }, s) => { s.flavor = flavor; s.note = note; }
        );
        export const Tasting = pattern((s: PatternState<State>) => ({
            leaveNote: leaveNote(s), flavor: s.flavor, note: s.note
        }));
    "#,
    );
    let interface = &app.plan.interface;
    let verb = interface.verbs.values().next().unwrap();
    assert!(interface.sender_handlers.contains(&verb.handler));
    app.send("leaveNote", vec![text("lemon"), text("tart")]);
    assert_eq!(app.output("flavor"), text("lemon"));
    assert_eq!(app.output("note"), text("tart"));
}

#[test]
fn logical_operators_return_the_selected_operand_for_present_and_absent_values() {
    let mut app = Survey::source(
        r#"
        import {pattern, type PatternState} from '@commonfabric/pattern-language';
        interface Item { n:number }
        interface State {
            a?:boolean; b:boolean; n?:number; t?:string; items:Item[]; ref?:Item; other:Item;
        }
        export const Logic = pattern((s:PatternState<State>) => ({
            andBool:s.a && s.b, orBool:s.a || s.b, nullBool:s.a ?? s.b,
            andNum:s.n && 42, orNum:s.n || 42, nullNum:s.n ?? 42,
            andText:s.t && "other", orText:s.t || "other", nullText:s.t ?? "other",
            required:s.other && s.other.n, field:s.ref && s.ref.n, andRef:s.ref && s.other, orRef:s.ref || s.other, nullRef:s.ref ?? s.other,
            directAnd:s.items.find(r => (r && r) === r), directOr:s.items.find(r => (r || r) === r),
            nan:(0/0) || 42, zero:-0 && 1, negative:-3 && 2,
            empty:"" || "fallback", nonempty:"x" && "y", keep:false ?? true,
            missing:undefined && 7, absent:undefined ?? 7, explicitNull:(null ?? 8) === null, orMissing:undefined || 9, orNull:null || 10
        }));
    "#,
    );
    let first = app.supply("items", 1, &[("n", app.value(number(1.)))]);
    let second = app.supply("items", 2, &[("n", app.value(number(2.)))]);
    app.set_input("other", reference(&second));
    for (kind, field, right, cases) in [
        (
            "Bool",
            "a",
            Value::Bool(false),
            vec![(Value::Bool(true), true), (Value::Bool(false), false)],
        ),
        (
            "Bool",
            "a",
            Value::Bool(true),
            vec![(Value::Bool(true), true), (Value::Bool(false), false)],
        ),
        (
            "Num",
            "n",
            number(42.),
            vec![
                (number(0.), false),
                (number(-0.), false),
                (number(f64::NAN), false),
                (number(1.), true),
                (number(-5.), true),
                (number(f64::INFINITY), true),
            ],
        ),
        (
            "Text",
            "t",
            text("other"),
            vec![(text(""), false), (text("0"), true), (text(" "), true)],
        ),
        (
            "Ref",
            "ref",
            reference(&second),
            vec![(reference(&first), true)],
        ),
    ] {
        if kind == "Bool" {
            app.set_input("b", right.clone());
        }
        for (left, truthy) in std::iter::once((Value::Undefined, false)).chain(cases) {
            app.set_input(field, left.clone());
            for (op, select_right) in [
                ("and", truthy),
                ("or", !truthy),
                ("null", left == Value::Undefined),
            ] {
                let name = format!("{op}{kind}");
                let expected = if select_right { &right } else { &left };
                assert_eq!(
                    &unwrap_present(app.output(&name)),
                    expected,
                    "{name} with {left:?}"
                );
            }
        }
    }
    for (name, expected) in [
        ("directAnd", reference(&first)),
        ("directOr", reference(&first)),
        ("nan", number(42.)),
        ("zero", number(-0.)),
        ("negative", number(2.)),
        ("empty", text("fallback")),
        ("nonempty", text("y")),
        ("keep", Value::Bool(false)),
        ("field", number(1.)),
        ("orMissing", number(9.)),
        ("orNull", number(10.)),
        ("required", number(2.)),
        ("missing", Value::Undefined),
        ("absent", number(7.)),
        ("explicitNull", Value::Bool(true)),
    ] {
        assert_eq!(unwrap_present(app.output(name)), expected, "{name}");
    }
}

#[test]
fn short_circuit_avoids_reading_a_missing_reference() {
    let mut app = Survey::source(
        r#"
        import {pattern, type PatternState} from '@commonfabric/pattern-language';
        interface Row { n:number }
        export const Lazy = pattern((s:PatternState<{rows:Row[]; bad?:Row; n?:number}>) => ({
            and:0 && (s.bad?.n ?? 5), or:1 || (s.bad?.n ?? 5), coalesce:s.n ?? (s.bad?.n ?? 5)
        }));
    "#,
    );
    app.set_input(
        "bad",
        reference(&RowKey {
            relation: app.relation("rows"),
            id: Id::from_bytes([7; 32]),
        }),
    );
    app.set_input("n", number(0.));
    assert_eq!(app.output("and"), number(0.));
    assert_eq!(app.output("or"), number(1.));
    assert_eq!(app.output("coalesce"), number(0.));
}

#[test]
fn array_at_and_includes_use_relative_positions_and_same_value_zero() {
    let mut app = Survey::source(
        r#"
        import {pattern, type PatternState} from '@commonfabric/pattern-language';
        export const Arrays = pattern((s:PatternState<{n:number}>) => ({
            last:[1,2].at(-1), first:[1,2].at(-2), before:[1,2].at(-3), after:[1,2].at(2),
            fractional:[1,2].at(-1.9), dynamic:[1,2].at(s.n), nearly:[1,2].at(-0.5),
            unclear:[1,2].at(0/0), large:[1,2].at(1e300), endless:[1,2].at(-1/0),
            skipped:[1,2].includes(1,1), found:[1,2].includes(2,-1), early:[1,2].includes(1,-4),
            beyond:[1,2].includes(2,2), nan:[0/0].includes(0/0), zero:[-0].includes(0),
            words:["a","b"].includes("a",1), bools:[true,false].at(-1)
        }));
    "#,
    );
    app.set_input("n", number(-1.));
    for (name, expected) in [
        ("last", number(2.)),
        ("first", number(1.)),
        ("before", Value::Undefined),
        ("after", Value::Undefined),
        ("fractional", number(2.)),
        ("dynamic", number(2.)),
        ("nearly", number(1.)),
        ("unclear", number(1.)),
        ("large", Value::Undefined),
        ("endless", Value::Undefined),
        ("skipped", Value::Bool(false)),
        ("found", Value::Bool(true)),
        ("early", Value::Bool(true)),
        ("beyond", Value::Bool(false)),
        ("nan", Value::Bool(true)),
        ("zero", Value::Bool(true)),
        ("words", Value::Bool(false)),
        ("bools", Value::Bool(false)),
    ] {
        assert_eq!(unwrap_present(app.output(name)), expected, "{name}");
    }
}

#[test]
fn literal_code_units_survive_plan_encoding_and_execution() {
    let mut app = Survey::source(
        r#"
        import {pattern, type PatternState, type Default} from '@commonfabric/pattern-language';
        export const Strings = pattern((s:PatternState<{v:Default<string,'\uDC00'>}>) => ({
            high:'\uD800', low:s.v, replacement:'\uFFFD', mixed:'�\uD800😀\uFFFD\uDFFF',
            unequal:s.v !== '\uFFFD', length:'\uD800'.length
        }));
    "#,
    );
    for (name, units) in [
        ("high", vec![0xd800]),
        ("low", vec![0xdc00]),
        ("replacement", vec![0xfffd]),
        (
            "mixed",
            vec![0xfffd, 0xd800, 0xd83d, 0xde00, 0xfffd, 0xdfff],
        ),
    ] {
        assert_eq!(app.output(name), Value::Text(Text::from_utf16(&units)));
    }
    assert_eq!(app.output("unequal"), Value::Bool(true));
    assert_eq!(app.output("length"), number(1.));
}

#[path = "../../../compiler/tests/fixtures/vectors.rs"]
mod vectors;

fn numeric_vector(components: &[f32]) -> Value {
    Value::Vector {
        origin: VectorOrigin::Numbers,
        components: components
            .iter()
            .map(|&c| Component::new(c).unwrap())
            .collect(),
    }
}

#[test]
fn nearest_windows_rank_before_limiting_and_project_only_retained_hits() {
    let mut app = Survey::source(vectors::SOURCE);
    assert_eq!(app.output("built"), numeric_vector(&[1., 2.1]));
    app.set_input("target", numeric_vector(&[1., 0.]));
    app.set_input("limit", number(2.));
    let id = app
        .plan
        .interface
        .outputs
        .iter()
        .find(|(_, o)| o.name.current == Text::from("ranks"))
        .unwrap()
        .0;
    let query = app.plan.views[id].query;
    let mut insert = |i: u8, coords: &[f32]| {
        app.supply(
            "items",
            i,
            &[
                ("x", app.value(numeric_vector(coords))),
                ("rank", app.value(number(i.into()))),
            ],
        );
    };
    insert(1, &[1.]);
    insert(2, &[0., 0.]);
    insert(3, &[1., 1.]);
    insert(4, &[1., 0.]);
    assert_eq!(app.outputs("ranks"), [number(4.), number(2.)]);
    assert_eq!(app.output("count"), number(2.));
    let Value::Array(hits) = app.output("hits") else {
        panic!()
    };
    assert_eq!(hits.len(), 2);
    for (hit, distance) in hits.iter().zip([0., 1.]) {
        let Value::Record(fields) = &*hit.value else {
            panic!()
        };
        assert_eq!(*fields[&0].value, number(distance));
    }
    let mut small = EvalCounters::default();
    app.measured_query(query, &mut small);
    let template = app.world.rows[&RowKey {
        relation: app.relation("items"),
        id: Id::from_bytes([3; 32]),
    }]
        .clone();
    for i in 5..=4222u32 {
        let mut id = [5; 32];
        id[..4].copy_from_slice(&i.to_le_bytes());
        let key = RowKey {
            relation: app.relation("items"),
            id: Id::from_bytes(id),
        };
        app.world.rows.insert(key, template.clone());
    }
    let mut large = EvalCounters::default();
    assert_eq!(app.measured_query(query, &mut large).len(), 2);
    assert_eq!((small.rows_scanned, large.rows_scanned), (4, 4222));
    assert_eq!(small.function_steps, large.function_steps);
    assert!(large.function_steps > 0);
    assert_eq!(large.rows_returned, 2);
    app.set_input("limit", number(0.));
    assert!(app.outputs("ranks").is_empty());
    app.set_input("target", numeric_vector(&[0., 0.]));
    assert_eq!(app.output("count"), number(0.));
}

#[test]
fn relative_positions_preserve_identity_for_opaque_row_handles() {
    let mut app = Survey::source(
        r#"
        import {pattern, type PatternState} from '@commonfabric/pattern-language';
        interface Item { n:number }
        export const Positions = pattern((s:PatternState<{items:Item[];index:number}>)=>({
            selected:s.items.at(s.index),
            included:!!s.items.some(r => r.n === 1 && s.items.includes(r,s.index))
        }));
    "#,
    );
    let first = app.supply("items", 1, &[("n", app.value(number(1.)))]);
    let second = app.supply("items", 2, &[("n", app.value(number(2.)))]);
    for (index, selected, included) in [
        (-1.9, reference(&second), false),
        (-2., reference(&first), true),
        (-3., Value::Undefined, true),
        (1., reference(&second), false),
        (f64::NAN, reference(&first), true),
    ] {
        app.set_input("index", number(index));
        assert_eq!(unwrap_present(app.output("selected")), selected);
        assert_eq!(app.output("included"), Value::Bool(included));
    }
}

#[test]
fn scalar_library_calls_run_with_javascript_rounding_and_replacement() {
    let mut app = Survey::source(
        r#"
        import {pattern, type PatternState} from '@commonfabric/pattern-language';
        export const Values = pattern((s:PatternState<{n:number; t:string}>) => ({
            floor:Math.floor(s.n), ceil:Math.ceil(s.n), round:Math.round(s.n),
            trunc:Math.trunc(s.n), abs:Math.abs(s.n), max:Math.max(1,s.n,3),
            min:Math.min(1,s.n,3), str:String(s.n), method:s.n.toString(),
            repeat:s.t.repeat(2), left:s.t.padStart(6,"0"), right:s.t.padEnd(6,"!"),
            index:s.t.lastIndexOf("a"), once:s.t.replace("a","X"),
            all:s.t.replace(/a/g,"X"), trim:s.t.trim()
        }));
    "#,
    );
    app.set_input("n", number(-1.5));
    app.set_input("t", Value::Text(" aa ".into()));
    for (name, expected) in [
        ("floor", -2.),
        ("ceil", -1.),
        ("round", -1.),
        ("trunc", -1.),
        ("abs", 1.5),
        ("max", 3.),
        ("min", -1.5),
        ("index", 2.),
    ] {
        assert_eq!(app.output(name), number(expected), "{name}");
    }
    for (name, expected) in [
        ("str", "-1.5"),
        ("method", "-1.5"),
        ("repeat", " aa  aa "),
        ("left", "00 aa "),
        ("right", " aa !!"),
        ("once", " Xa "),
        ("all", " XX "),
        ("trim", "aa"),
    ] {
        assert_eq!(app.output(name), Value::Text(expected.into()), "{name}");
    }
}

impl Survey {
    /// Supplies the host snapshot with the inputs captured by each provider site.
    fn bind_providers(&mut self) {
        for site in self.plan.sub_plans.values() {
            for (input, binding) in &site.bindings {
                let datum = match binding {
                    Binding::Constant { constant } => {
                        let Constant::Value { value, .. } =
                            &self.plan.constants[constant.0 as usize]
                        else {
                            panic!()
                        };
                        commonfabric_core_exec::eval::constant_datum(value, &self.labels.public())
                    }
                    Binding::Input { input } => {
                        let (key, field) = &self.world.inputs[input];
                        self.world.rows[key].fields[field].clone()
                    }
                    _ => panic!("unexpected binding {binding:?}"),
                };
                let (key, field) = &self.world.inputs[input];
                self.world
                    .rows
                    .get_mut(key)
                    .unwrap()
                    .fields
                    .insert(*field, datum);
            }
        }
    }
}

#[test]
fn home_mounts_a_piece_with_constant_inputs_and_no_authored_state() {
    let mut app = Survey::source(
        r#"
        import {pattern, type PatternState, type InstanceRef, UI} from "@commonfabric/pattern-language";
        interface Piece {title: string; summary: string}
        export const Note = pattern((s: PatternState<{title: string}>) => ({
            title: s.title, summary: s.title, [UI]: <span>{s.title}</span>
        }));
        export const Adapter = pattern((s: PatternState<{item: InstanceRef<Piece>}>) => ({
            [UI]: <section>{s.item}</section>
        }));
        export const Home = pattern((s: PatternState<{}>) => {
            const note = Note({title: "Today"});
            return {[UI]: <Adapter item={note}/>};
        });
        export default Home;
    "#,
    );
    // Only singletons with bound inputs are seeded on first subscription.
    app.world
        .rows
        .retain(|key, _| app.world.inputs.values().any(|(row, _)| row == key));
    app.bind_providers();
    rendered(
        &app.paint(&mut render::Composition::default()),
        text("Today"),
    );
}

#[test]
fn open_member_sends_reveal_the_note_text_and_poll_votes() {
    use commonfabric_core_exec::members::Member;
    let source = include_str!("../../../../../base/pattern-language/fabrichat/open.tsx");
    let mut app = Survey::source(source);
    app.set_input("title", text("Heading"));
    app.bind_providers();
    let mut tree = render::Composition::default();
    let before = app.paint(&mut tree);
    rendered(&before, text("Heading"));
    rendered(&before, text("Which entrance?"));
    let members = before
        .iter()
        .filter_map(|command| match command {
            render::Command::MountSlot {
                plan,
                key: render::ChildKey::Member { instance, .. },
                ..
            } => Some(Member {
                instance: *instance,
                plan: *plan,
            }),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(members.len(), 3);
    for (name, expected) in [
        ("Note", text("North entrance")),
        ("Poll", number(4.)),
        ("LinkCard", text("https://example.org/")),
    ] {
        assert!(!before.iter().any(|c| matches!(c,
            render::Command::Render(render::Change::SetHole{value,..}) if *value.value==expected
        )));
        let child = |name: &str| {
            let id = ViewId(app.lock.views.active[&format!("entry#{name}.[UI]")]);
            app.library
                .iter()
                .find(|(_, v)| *v == id)
                .unwrap()
                .0
                .verified()
        };
        let reader = child("Adapter");
        let provider = child(name);
        let member = members.iter().find(|m| m.plan == provider.hash()).unwrap();
        let handle = app.value(Value::Reference(Reference::Handle(member.instance)));
        let (&id, contract) = reader
            .executable()
            .interface
            .requires
            .first_key_value()
            .unwrap();
        let verb = *contract.verbs.keys().next().unwrap();
        app.world.destinations.insert(
            Destination::Member(id, verb),
            WritePolicy {
                ceiling: app.labels.public(),
                integrity: None,
            },
        );
        let sender = HandlerId(app.lock.handlers.active["entry#reveal"]);
        let args = vec![app.value(app.record(vec![])), handle];
        let staged = Evaluator::new(
            &reader,
            &app.world,
            &app.session(),
            &SpaceIdentity::new(&[8; 32]),
            &Default::default(),
            &Default::default(),
        )
        .handler(sender, args, 1, &mut app.labels, 1_000_000)
        .unwrap();
        let (handler, argument) = member
            .resolve_send(&reader, &provider, &staged[0], &mut app.labels)
            .unwrap();
        app.dispatch(
            Some(member.plan),
            handler,
            (*argument.value).clone(),
            argument.label,
        )
        .unwrap();
        rendered(&app.paint(&mut tree), expected);
    }
}

#[test]
fn only_reviewed_writers_can_post_edit_and_obliterate_the_same_body() {
    use commonfabric_core_exec::client::{BrowserPolicy, materialize};
    let mut app = Survey::source(
        r#"
        import {
            pattern, handler, type PatternState, type AuthoredByCurrentUser,
            type WriteAuthorizedBy
        } from "@commonfabric/pattern-language";
        interface Message {
            body: AuthoredByCurrentUser<WriteAuthorizedBy<
                string, readonly [typeof post, typeof edit, typeof obliterate]
            >>;
        }
        interface State { messages: Message[] }
        const post = handler<string, State>((body, s) => { s.messages.push({body}) });
        const edit = handler<string, State>((body, s) => {
            const m = s.messages.at(0);
            if (m !== undefined) m.body = body;
        });
        const unlisted = handler<string, State>((body, s) => {
            const m = s.messages.at(0);
            if (m !== undefined) m.body = body;
        });
        const obliterate = handler<void, State>((_, s) => {
            const m = s.messages.at(0);
            if (m !== undefined) m.body = "";
        });
        export const Room = pattern((s: PatternState<State>) => ({
            post: post(s), edit: edit(s), unlisted: unlisted(s), obliterate: obliterate(s)
        }));
    "#,
    );
    let plan = verify_plan(&app.plan).unwrap();
    let relation = app.relation("messages");
    let field = app.field(relation, "body");
    let column = &app.plan.relations[&relation].fields[&field];
    let ceiling = column.write_ceiling.unwrap();
    let policy = &app.plan.policies[&ceiling];
    assert_eq!(
        policy.integrity,
        IntegrityExpr::Atom {
            atom: app.plan.policies[&column.floor.unwrap()]
                .authorship
                .clone()
                .unwrap()
        }
    );
    let identity = SpaceIdentity::new(&[8; 32]);
    let mut stored = Default::default();
    for (name, actor, value, allowed) in [
        ("post", "author", "first", true),
        ("edit", "other", "invalid", false),
        ("edit", "author", "revision", true),
        ("unlisted", "author", "invalid", false),
        ("obliterate", "other", "", false),
        ("obliterate", "owner", "", true),
    ] {
        // The host authenticates the actor and resolves the role for this
        // event. The compiled field policy independently checks the handler.
        let writer = if name == "obliterate" {
            "owner"
        } else {
            "author"
        };
        let authority = [(
            relation,
            app.labels
                .intern(Label {
                    confidentiality: vec![vec![Atom::User(writer.into())]],
                    ..Default::default()
                })
                .unwrap(),
        )]
        .into();
        let policy = BrowserPolicy {
            bindings: app.plan.policies.keys().map(|id| (*id, 0)).collect(),
            floors: [(
                ceiling,
                vec![IntegrityPattern::AuthoredBy {
                    sender: Some(actor.into()),
                    message_id: None,
                }],
            )]
            .into(),
            ..Default::default()
        };
        let mut world =
            materialize(&policy, &app.plan, [], &mut app.labels, &Default::default()).unwrap();
        world.rows = stored;
        let session = Session::authenticated(
            actor.into(),
            app.labels.public(),
            Clearance::new(
                &make_principal(0, &[Atom::User(actor.into())]),
                &[],
                MemoPosition::default(),
                None,
            ),
            vec![1],
            vec![],
            172800,
        );
        let handler = HandlerId(app.lock.handlers.active[&format!("entry#{name}")]);
        let args = if name == "obliterate" {
            vec![]
        } else {
            vec![text(value)]
        };
        let bindings = Default::default();
        let mut eval = Evaluator::new(&plan, &world, &session, &identity, &bindings, &authority);
        eval.origin = EventOrigin::Session;
        let result = eval.handler(
            handler,
            vec![app.value(app.record(args))],
            1,
            &mut app.labels,
            1_000_000,
        );
        if allowed {
            apply_rows(&mut world, &result.unwrap(), &[]);
            assert_eq!(world.rows.len(), 1);
            let body = &world.rows.values().next().unwrap().fields[&field];
            assert_eq!(*body.value, text(value));
            assert_eq!(
                app.labels.resolve(&body.label).unwrap().integrity(),
                &[IntegrityAtom::AuthoredBy {
                    sender: actor.into(),
                    message_id: None
                }]
            );
        } else {
            if name == "unlisted" {
                assert!(
                    matches!(&result, Err(Refusal::Observed(reason))
                    if reason.class() == commonfabric_core_store::schema::outcome::ReasonClass::Label),
                    "{name}: {result:?}"
                );
            } else {
                assert!(
                    matches!(result, Err(Refusal::Denied(_))),
                    "{name}: {result:?}"
                );
            }
        }
        stored = world.rows;
    }
}

fn inserted_items(changes: impl IntoIterator<Item = render::Change>) -> Vec<(Id, u32)> {
    let mut items = vec![];
    for cmd in changes {
        if let render::Change::ListInsert {
            key, before, item, ..
        } = cmd
        {
            let index = before.map_or(items.len(), |id| {
                items.iter().position(|(k, _)| *k == id).unwrap()
            });
            items.insert(index, (key, item));
        }
    }
    items
}

#[test]
fn captured_ordered_lists_keep_filtered_leaders_without_recomputing_their_totals() {
    let mut app = Survey::source(
        r#"
        import {pattern, type PatternState, UI} from '@commonfabric/pattern-language';
        interface Item { rank: number; group: number }
        interface Part { amount: number }
        export const Board = pattern((s: PatternState<{
            items: Item[]; parts: Part[]; minimum: number; offset: number;
        }>) => {
            const ranked = s.items.map(r => ({
                rank: r.rank, group: r.group,
                total: s.parts.reduce((n, p) => n + p.amount, r.rank),
            })).toSorted((a, b) => a.rank - b.rank);
            const shown = ranked.filter(r => r.rank >= s.minimum).map(r => {
                const first = ranked.find(other => other.group === r.group);
                return { result: (first?.total ?? 0) + r.rank + s.parts.length + s.offset };
            });
            return { [UI]: <ul>{shown.map(r => <li>{r.result}</li>)}</ul> };
        });
        "#,
    );
    app.set_input("minimum", number(2.));
    app.set_input("offset", number(100.));
    let private = app
        .labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("alice".into())]],
            integrity: vec![],
        })
        .unwrap();
    for id in 1..=40 {
        let rank = 40 - id;
        let label = if rank == 0 {
            private.clone()
        } else {
            app.labels.public()
        };
        app.supply(
            "items",
            id,
            &[
                ("rank", Datum::new(number(rank as f64), label)),
                ("group", app.value(number((rank % 2) as f64))),
            ],
        );
        app.supply("parts", id + 40, &[("amount", app.value(number(2.)))]);
    }
    let view = ViewId(app.lock.views.active[&format!("{}.[UI]/list/0", app.root)]);
    let query = app.plan.views[&view].query;
    let mut counts = EvalCounters::default();
    let output = app.query_output(query, &mut counts);
    assert_eq!(output.rows.len(), 38);
    for (rank, row) in (2..40).zip(output.rows) {
        assert_eq!(row.id, Id::from_bytes([40 - rank; 32]));
        assert_eq!(
            *row.fields().unwrap()[&0].value,
            number(220. + f64::from(rank + rank % 2))
        );
        assert_eq!(row.record.label, private);
    }
    assert!(matches!(
        app.query_with_budget(query, &mut EvalCounters::default(), counts.fuel_used - 1),
        Err(Refusal::Limit)
    ));
}

#[test]
fn captured_lists_with_the_same_shape_keep_their_own_order_and_argument_slots() {
    let mut app = Survey::source(
        r#"
        import {pattern, type PatternState, UI} from '@commonfabric/pattern-language';
        interface Item { n: number }
        export const Board = pattern((s: PatternState<{ items: Item[]; factor: number }>) => {
            const projected = s.items.map(r => ({ n: r.n }));
            const input = projected;
            const sorted = input.toSorted((a, b) => a.n - b.n);
            return { [UI]: <ul>{sorted.map(r =>
                <li>{r.n > 0 ? (input.at(0)?.n ?? 0) * s.factor + (sorted.at(0)?.n ?? 0) + r.n : 0}</li>
            )}</ul> };
        });
        "#,
    );
    app.set_input("factor", number(10.));
    for (id, n) in [(1, 6.), (2, 2.)] {
        app.supply("items", id, &[("n", app.value(number(n)))]);
    }
    let view = ViewId(app.lock.views.active[&format!("{}.[UI]/list/0", app.root)]);
    let query = app.plan.views[&view].query;
    let def = &app.plan.queries[&query];
    let Operator::Project { sources, .. } = &def.nodes[def.output.node.0 as usize].operator else {
        panic!("expected a list projection")
    };
    assert_eq!(sources.len(), 2);
    let rows = app.query_output(query, &mut EvalCounters::default()).rows;
    assert_eq!(rows.len(), 2);
    for (row, result) in rows.iter().zip([64., 68.]) {
        assert_eq!(*row.fields().unwrap()[&0].value, number(result));
    }
}

#[test]
fn a_later_window_keeps_the_element_limit_on_a_captured_array() {
    let mut app = Survey::source(
        r#"
        import {pattern, type PatternState, UI} from '@commonfabric/pattern-language';
        interface Item { n: number }
        export const Board = pattern((s: PatternState<{ items: Item[] }>) => {
            const rows = s.items.map(r => ({ n: r.n }));
            const page = rows.map(r => ({ n: r.n + rows.length })).slice(0, 1);
            return { [UI]: <ul>{page.map(r => <li>{r.n}</li>)}</ul> };
        });
        "#,
    );
    let first = app.supply("items", 1, &[("n", app.value(number(4.)))]);
    for i in 0..4096u32 {
        let mut id = [0; 32];
        id[..4].copy_from_slice(&i.to_be_bytes());
        let key = RowKey {
            relation: first.relation,
            id: Id::from_bytes(id),
        };
        app.world.rows.insert(key, app.world.rows[&first].clone());
    }
    let view = ViewId(app.lock.views.active[&format!("{}.[UI]/list/0", app.root)]);
    let query = app.plan.views[&view].query;
    let mut counts = EvalCounters::default();
    assert!(matches!(
        app.query_with_budget(query, &mut counts, 1_000_000),
        Err(Refusal::Limit)
    ));
    assert_eq!(
        counts.limit,
        Some((commonfabric_core_exec::runtime::Limit::Elements, 4096))
    );
}

#[test]
fn reversed_lists_keep_duplicate_keys_and_observe_each_stage_in_order() {
    for (pipeline, expected) in [
        ("toReversed()", vec![4, 3, 2, 1]),
        ("filter(r=>r.keep).toReversed()", vec![4, 3, 1]),
        ("toReversed().filter(r=>r.keep)", vec![4, 3, 1]),
        ("slice(0,2).toReversed()", vec![2, 1]),
        ("toReversed().slice(0,2)", vec![4, 3]),
        ("slice(-2).toReversed()", vec![4, 3]),
        ("toReversed().slice(-s.count)", vec![2, 1]),
        ("toReversed().toReversed()", vec![1, 2, 3, 4]),
        ("toSorted((a,b)=>a.n-b.n).toReversed()", vec![2, 3, 4, 1]),
    ] {
        let mut app = Survey::source(&format!(
            r#"
            import {{pattern, type PatternState, UI}} from '@commonfabric/pattern-language';
            interface Item {{ n:number; keep:boolean }}
            export const List=pattern((s:PatternState<{{items:Item[];count:number}}>)=>({{
                [UI]:<ul>{{s.items.{pipeline}.map(r=><li>{{r.n}}</li>)}}</ul>
            }}));
        "#
        ));
        app.set_input("count", number(2.));
        let keys = |commands: Vec<render::Command>| {
            let changes = commands.into_iter().filter_map(|cmd| match cmd {
                render::Command::Render(change) => Some(change),
                _ => None,
            });
            inserted_items(changes)
                .into_iter()
                .map(|(key, _)| key)
                .collect::<Vec<_>>()
        };
        let mut tree = render::Composition::default();
        assert!(keys(app.paint(&mut tree)).is_empty());
        let mut rows = vec![];
        for (id, n) in [(1, 1.), (2, 3.), (3, 2.), (4, 1.)] {
            rows.push(app.supply(
                "items",
                id,
                &[
                    ("n", app.value(number(n))),
                    ("keep", app.value(Value::Bool(id != 2))),
                ],
            ));
        }
        assert_eq!(
            keys(app.paint(&mut tree)),
            expected.iter().map(|i| rows[i - 1].id).collect::<Vec<_>>(),
            "{pipeline}"
        );
    }
}

#[test]
fn reversed_output_keeps_membership_and_field_labels() {
    let mut app = Survey::source(
        r#"
        import {pattern,type PatternState} from '@commonfabric/pattern-language';
        interface Item { name:string }
        export const Names=pattern((s:PatternState<{items:Item[]}>)=>({
            names:s.items.toReversed().map(r=>r.name),
            count:s.items.toReversed().length
        }));
    "#,
    );
    let relation = app.relation("items");
    let private = app
        .labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("alice".into())]],
            integrity: vec![],
        })
        .unwrap();
    let view = app
        .plan
        .interface
        .outputs
        .iter()
        .find(|(_, out)| out.name.current == Text::from("names"))
        .unwrap()
        .0;
    let query = app.plan.views[view].query;
    app.world.existence.insert(relation, private.clone());
    let empty = app.query_output(query, &mut EvalCounters::default());
    assert!(empty.rows.is_empty());
    assert_eq!(empty.existence, private);
    let a = app.supply("items", 1, &[("name", app.value(text("a")))]);
    let b = app.supply(
        "items",
        2,
        &[("name", Datum::new(text("b"), private.clone()))],
    );
    let result = app.query_output(query, &mut EvalCounters::default());
    assert_eq!(result.existence, private);
    assert_eq!(
        result.rows.iter().map(|r| r.id).collect::<Vec<_>>(),
        [b.id, a.id]
    );
    assert!(result.rows.iter().all(|r| r.record.label == private));
    assert_eq!(app.outputs("names"), [text("b"), text("a")]);
    assert_eq!(app.output("count"), number(2.));
    app.world.existence.insert(relation, app.labels.public());
    assert_eq!(app.query(query)[0].label, private);
    let field = app.field(relation, "name");
    let public = app.value(text("b"));
    app.world
        .rows
        .get_mut(&b)
        .unwrap()
        .fields
        .insert(field, public);
    assert_eq!(app.query(query)[0].label, app.labels.public());
    app.world.row_order.insert(b, (1, private.clone()));
    assert_eq!(
        app.query_output(query, &mut EvalCounters::default())
            .existence,
        private
    );
}

#[test]
fn reversing_local_values_leaves_the_original_in_place() {
    let mut app = Survey::source(
        r#"
        import {pattern,type PatternState} from '@commonfabric/pattern-language';
        export const Local=pattern((s:PatternState<{n:number}>)=>{
            const xs=[s.n,2,2,3];
            const ys=xs.toReversed();
            return {label:`${ys.join(",")}/${xs.join(",")}`};
        });
    "#,
    );
    app.set_input("n", number(1.));
    assert_eq!(app.output("label"), text("3,2,2,1/1,2,2,3"));
}

#[test]
fn ordinal_templates_render_inferred_suffixes() {
    let mut app = Survey::source(
        r#"
        import {pattern,type PatternState,UI} from '@commonfabric/pattern-language';
        export const Ordinal=pattern((s:PatternState<{n:number}>)=>{
            const n=s.n;
            const suffix=n%10===1&&n%100!==11?"st":n%10===2&&n%100!==12?"nd":n%10===3&&n%100!==13?"rd":"th";
            const label=`${n}${suffix}`;
            return {label,[UI]:<span>{label}</span>};
        });
    "#,
    );
    for (n, label) in [
        (1, "1st"),
        (2, "2nd"),
        (3, "3rd"),
        (4, "4th"),
        (-1, "-1th"),
        (11, "11th"),
        (21, "21st"),
    ] {
        app.set_input("n", number(n as f64));
        assert_eq!(app.output("label"), text(label));
        rendered(&app.paint(&mut Default::default()), text(label));
    }
}

#[test]
fn mixed_templates_print_the_selected_scalar_and_enum_name() {
    let mut app = Survey::source(
        r#"
        import {pattern,type PatternState} from '@commonfabric/pattern-language';
        export const Labels=pattern((s:PatternState<{n:number;mode:"on"|"off"}>)=>{
            const n=s.n;
            const a:string|number=n>0?"positive":n;
            const b=n===1?"yes":n===2?"no":n;
            const c:boolean|string=n===0?"zero":n>0;
            const mode=n>0?s.mode:"idle";
            return {label:`${s.mode}:${a}/${b}/${c}`,mode:`${mode}`};
        });
    "#,
    );
    for (n, tag, label) in [
        (1, 1, "on:positive/yes/true"),
        (2, 0, "off:positive/no/true"),
        (0, 0, "off:0/0/zero"),
        (-1, 1, "on:-1/-1/false"),
    ] {
        app.set_input("n", number(n as f64));
        app.set_input("mode", Value::Enum(tag));
        assert_eq!(
            app.output("mode"),
            text(if n <= 0 {
                "idle"
            } else if tag == 1 {
                "on"
            } else {
                "off"
            })
        );
        assert_eq!(app.output("label"), text(label));
    }
}

#[test]
fn clicking_the_first_reversed_item_toggles_only_the_last_occurrence() {
    use commonfabric_core_exec::client::{BrowserCore, Gesture};
    let mut app = Survey::source(
        r#"
        import {pattern,handler,type PatternState,UI} from '@commonfabric/pattern-language';
        interface Item { done:boolean }
        interface State {items:Item[]}
        const change=handler<{item:Item},State>(({item},s)=>{
            const row=s.items.find(r=>r===item);
            if(row!==undefined) row.done=!row.done;
        });
        export const Tasks=pattern((s:PatternState<State>)=>{
            const toggle=change(s);
            return {toggle,[UI]:<div>{s.items.toReversed().map(item=>
                <button onClick={()=>toggle({item})}>{item.done?"done":"open"}</button>)}</div>};
        });
    "#,
    );
    let mut keys = vec![];
    for (order, id) in [8, 2, 5].into_iter().enumerate() {
        let key = app.supply("items", id, &[("done", app.value(Value::Bool(false)))]);
        app.world
            .row_order
            .insert(key.clone(), (order as u64, app.labels.public()));
        keys.push(key);
    }
    let plan = verify_plan(&app.plan).unwrap();
    let session = app.session();
    let identity = SpaceIdentity::new(&[8; 32]);
    let bindings = Default::default();
    let authority = Default::default();
    let eval = Evaluator::new(
        &plan, &app.world, &session, &identity, &bindings, &authority,
    );
    let mut image = views::Image::new();
    for (&id, def) in &app.plan.views {
        let output = eval
            .query(
                def.query,
                &[],
                &mut app.labels,
                100000,
                &mut EvalCounters::default(),
            )
            .unwrap();
        image.insert(
            (id, 0),
            views::pack(&eval, session.clearance(), id, &output, &mut app.labels).unwrap(),
        );
    }
    let hash = plan.hash();
    let first = First {
        request_id: 1,
        sequence: 1,
        policy: Default::default(),
        session: BrowserSession {
            id: vec![1],
            principal: "alice".into(),
        },
        subscription: BrowserSubscription {
            id: 1,
            space: vec![1],
            instance: vec![2],
            plan: hash,
            view: ViewId(app.lock.views.active[&format!("{}.[UI]", app.root)]),
            params: vec![],
            window: Default::default(),
        },
        space_position: 1,
        user_position: None,
        rows: vec![],
        plans: vec![PlanBytes {
            hash,
            bytes: encode_executable(&app.plan).unwrap(),
        }],
    };
    let mut core = BrowserCore::default();
    core.first_with_views(
        first,
        vec![],
        vec![],
        views::diff(&Default::default(), &image),
    )
    .unwrap();
    let items = inserted_items(core.tick(1.).unwrap().changes);
    assert_eq!(items[0].0, keys[2].id);
    let gesture = Gesture {
        instance: render::InstanceRef::Explicit(items[0].1),
        binding: 0,
        event_type: "click".into(),
        handles: Default::default(),
        payload: Default::default(),
    };
    let event = core.submit(gesture, 2.).unwrap().event.unwrap();
    let handler = event.handler;
    // The browser and evaluator have separate label dictionaries.
    let item = (*event.arguments[&0].value).clone();
    assert_eq!(item, reference(&keys[2]));
    app.dispatch(None, handler, app.record(vec![item]), app.labels.public())
        .unwrap();
    for (index, key) in keys.iter().enumerate() {
        assert_eq!(
            *app.world.rows[key].fields[&app.field(key.relation, "done")].value,
            Value::Bool(index == 2)
        );
    }
}

#[test]
fn scalar_index_search_respects_direction_and_relative_start() {
    let mut app = Survey::source(
        r#"
        import {pattern,type PatternState} from '@commonfabric/pattern-language';
        export const Index=pattern((s:PatternState<{n:number}>)=>{
            const xs=[s.n,2,1];
            return {first:xs.indexOf(1),next:xs.indexOf(1,1),last:xs.lastIndexOf(1),previous:xs.lastIndexOf(1,-2)};
        });
    "#,
    );
    app.set_input("n", number(1.));
    for (name, n) in [("first", 0.), ("next", 2.), ("last", 2.), ("previous", 0.)] {
        assert_eq!(app.output(name), number(n));
    }
}

#[test]
fn local_reversal_composes_with_inline_maps_and_jsx() {
    let mut app = Survey::source(
        r#"
        import {pattern,type PatternState,UI} from '@commonfabric/pattern-language';
        export const Local=pattern((s:PatternState<{n:number}>)=>({
            values:[1,2].toReversed().map(n=>n*2),
            [UI]:<div>{["a","b"].toReversed().map(n=><span>{n}</span>)}</div>
        }));
    "#,
    );
    assert_eq!(
        app.output("values"),
        Value::Array(vec![app.value(number(4.)), app.value(number(2.))])
    );
    assert_eq!(app.projected_text(), [Text::from("b"), Text::from("a")]);
}

#[test]
fn scalar_array_copy_methods_compose_with_reverse() {
    let mut app = Survey::source(
        r#"
        import {pattern,type PatternState} from '@commonfabric/pattern-language';
        export const Local=pattern((s:PatternState<{n:number}>)=>{
            const xs=[2,10,1];
            return {
                sorted:xs.toSorted().join(","),
                combined:xs.concat([4],5).toReversed().join(","),
                replaced:xs.with(-1,4).join(","),
                spliced:xs.toSpliced(1,1,3).join(","),
                original:xs.values().join(","),
                indices:xs.keys().join(",")
            };
        });
    "#,
    );
    for (name, expected) in [
        ("sorted", "1,10,2"),
        ("combined", "5,4,1,10,2"),
        ("replaced", "2,10,4"),
        ("spliced", "2,3,1"),
        ("original", "2,10,1"),
        ("indices", "0,1,2"),
    ] {
        assert_eq!(app.output(name), text(expected), "{name}");
    }
}

#[test]
fn template_helpers_print_stored_unions_and_nested_alternatives() {
    let mut app = Survey::source(
        r#"
        import {pattern,type PatternState} from '@commonfabric/pattern-language';
        function show(x:string|number){return `<${x}>`;}
        export const Labels=pattern((s:PatternState<{choice:string|number; n:number}>)=>{
            const nested=s.n===0?42n:s.n===1?true:s.n===2?"ready":s.n;
            const flag:true|false=s.n===1?true:false;
            return {label:`${show(s.choice)}${nested}/${flag}`};
        });
    "#,
    );
    for (n, tag, value, label) in [
        (0, 0, text("a"), "<a>42/false"),
        (1, 1, number(7.), "<7>true/true"),
        (2, 1, number(3.), "<3>ready/false"),
        (3, 0, text("z"), "<z>3/false"),
    ] {
        app.set_input(
            "choice",
            Value::Union {
                tag,
                payload: app.value(value),
            },
        );
        app.set_input("n", number(n as f64));
        assert_eq!(app.output("label"), text(label));
    }
}

#[test]
fn flattening_entries_and_copying_keep_positions_and_duplicates() {
    let mut app = Survey::source(
        r#"
        import {pattern,type PatternState} from '@commonfabric/pattern-language';
        export const Read=pattern((s:PatternState<{count:number}>)=>{
            const xs=[4,5,4].slice(0,s.count);
            return {
                pairs:xs.entries().map(([i,x])=>i*10+x).join("|"),
                indexed:xs.entries().map(pair=>pair[0]+pair[1]).join(),
                nested:[[xs],[xs]].flat(2).join(),
                mapped:xs.flatMap((x,i)=>[x,i]).join(),
                shallow:xs.flatMap(x=>[[x,x]]).map(pair=>pair.join("")).join(),
                original:Array.from(xs).join(),
                copied:Array.from(xs,(x,i)=>x-i).join(),
                filtered:xs.filter((x,i)=>i!==1).map((x,i)=>x+i).join()
            };
        });
    "#,
    );
    for (n, expected) in [
        (0., [""; 8]),
        (1., ["4", "4", "4,4", "4,0", "44", "4", "4", "4"]),
        (
            3.,
            [
                "4|15|24",
                "4,6,6",
                "4,5,4,4,5,4",
                "4,0,5,1,4,2",
                "44,55,44",
                "4,5,4",
                "4,4,2",
                "4,5",
            ],
        ),
    ] {
        app.set_input("count", number(n));
        for (name, want) in [
            "pairs", "indexed", "nested", "mapped", "shallow", "original", "copied", "filtered",
        ]
        .into_iter()
        .zip(expected)
        {
            assert_eq!(app.output(name), text(want), "{name}, {n}");
        }
    }
}

#[test]
fn local_search_and_folds_use_original_indices_in_both_directions() {
    let mut app = Survey::source(
        r#"
        import {pattern,type PatternState} from '@commonfabric/pattern-language';
        export const Read=pattern((s:PatternState<{count:number}>)=>{
            const xs=[4,5,4].slice(0,s.count);
            return {
                first:xs.findIndex(x=>x===4),last:xs.findLastIndex(x=>x===4),
                none:xs.findLastIndex(x=>x===9),original:xs.findLastIndex((x,i)=>x===4&&i<2),
                sum:xs.reduce((a,x)=>a+x,10),reverse:xs.reduceRight((a,x,i)=>a*10+x+i,0),
                start:xs.indexOf(4),end:xs.lastIndexOf(4)
            };
        });
    "#,
    );
    for (n, expected) in [
        (0., [-1., -1., -1., -1., 10., 0., -1., -1.]),
        (1., [0., 0., -1., 0., 14., 4., 0., 0.]),
        (3., [0., 2., -1., 0., 23., 664., 0., 2.]),
    ] {
        app.set_input("count", number(n));
        for (name, want) in [
            "first", "last", "none", "original", "sum", "reverse", "start", "end",
        ]
        .into_iter()
        .zip(expected)
        {
            assert_eq!(app.output(name), number(want), "{name}, {n}");
        }
    }
}

#[test]
fn lunch_poll_counts_visits_in_order_and_preserves_private_reads() {
    let mut app = Survey::source(
        r#"
        import {pattern,type PatternState} from '@commonfabric/pattern-language';
        interface Visit {title:string}
        export const Poll=pattern((s:PatternState<{visits:Visit[]}>)=>({
            count:s.visits.reduce((n,v)=>n+(v.title==="Cafe"?1:0),0),
            titles:s.visits.flatMap(v=>[v.title,v.title]).join("|"),
            names:s.visits.map(v=>v.title).join(),
            first:s.visits.findIndex(v=>v.title==="Cafe"),
            missing:s.visits.findIndex(v=>v.title==="Bar"),
            objects:s.visits.join(),
            last:s.visits.findLastIndex(v=>v.title==="Cafe"),
            reversed:s.visits.reduceRight((a,v)=>a+v.title,""),
            entries:s.visits.entries().map(([i,v])=>v.title+i.toString()).join(),
            copy:Array.from(s.visits,(v,i)=>v.title+i.toString()).join()
        }));
    "#,
    );
    let private = app
        .labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("alice".into())]],
            integrity: vec![],
        })
        .unwrap();
    assert_eq!(app.output("count"), number(0.));
    assert_eq!(app.output("first"), number(-1.));
    assert_eq!(app.output("last"), number(-1.));
    let relation = app.relation("visits");
    app.world.existence.insert(relation, private.clone());
    for (view, output) in app.plan.interface.outputs.clone() {
        let query = app.plan.views[&view].query;
        assert_eq!(
            app.query(query)[0].label,
            private,
            "empty {:?}",
            output.name.current
        );
    }
    app.world.existence.insert(relation, app.labels.public());
    app.supply("visits", 1, &[("title", app.value(text("Deli")))]);
    app.supply(
        "visits",
        2,
        &[("title", Datum::new(text("Cafe"), private.clone()))],
    );
    for (name, want) in [
        ("count", number(1.)),
        ("titles", text("Deli|Deli|Cafe|Cafe")),
        ("names", text("Deli,Cafe")),
        ("missing", number(-1.)),
        ("first", number(1.)),
        ("last", number(1.)),
        ("reversed", text("CafeDeli")),
        ("entries", text("Deli0,Cafe1")),
        ("copy", text("Deli0,Cafe1")),
    ] {
        assert_eq!(app.output(name), want, "{name}");
        let (view, _) = app
            .plan
            .interface
            .outputs
            .iter()
            .find(|(_, out)| out.name.current == Text::from(name))
            .unwrap();
        assert_eq!(
            app.query(app.plan.views[view].query)[0].label,
            private,
            "{name}"
        );
    }
}

#[test]
fn collection_join_and_index_search_keep_opaque_rows_distinct() {
    let mut app = Survey::source(
        r#"
        import {pattern,type PatternState} from '@commonfabric/pattern-language';
        interface Item {n:number}
        export const Read=pattern((s:PatternState<{items:Item[]}>)=>({
            joined:s.items.join("|"),
            positions:Array.from(s.items).map(r=>s.items.indexOf(r)).join(),
            last:s.items.map(r=>s.items.lastIndexOf(r,-2)).join(),
            next:s.items.map(r=>s.items.indexOf(r,1)).join(),
            repeated:s.items.flatMap(r=>[r,r]).map(r=>s.items.indexOf(r)).join()
        }));
    "#,
    );
    assert_eq!(app.output("joined"), text(""));
    app.supply("items", 1, &[("n", app.value(number(1.)))]);
    assert_eq!(app.output("joined"), text("[object Object]"));
    app.supply("items", 2, &[("n", app.value(number(1.)))]);
    for (name, want) in [
        ("joined", "[object Object]|[object Object]"),
        ("positions", "0,1"),
        ("last", "0,-1"),
        ("next", "-1,1"),
        ("repeated", "0,0,1,1"),
    ] {
        assert_eq!(app.output(name), text(want), "{name}");
    }
}

#[test]
fn for_each_accumulates_into_a_local_in_a_derived_helper() {
    let mut app = Survey::source(
        r#"
        import {pattern,type PatternState} from '@commonfabric/pattern-language';
        function sum(xs:number[]):number {
            let total=0;
            xs.forEach((x,i)=>{total+=x+i;});
            return total;
        }
        export const Read=pattern((s:PatternState<{n:number}>)=>({result:sum([s.n,2,3])}));
    "#,
    );
    app.set_input("n", number(1.));
    assert_eq!(app.output("result"), number(9.));
}

#[test]
fn computed_slice_bounds_preserve_window_order_and_source_keys() {
    let mut app = Survey::source(
        r#"
        import {pattern,type PatternState,UI} from '@commonfabric/pattern-language';
        interface Item {n:number}
        export const Read=pattern((s:PatternState<{items:Item[];limit:number}>)=>({
            names:s.items.slice(s.limit-1,s.limit+1).map(r=>r.n),
            [UI]:<ul>{s.items.slice(s.limit-1,s.limit+1).map(r=><li>{r.n}</li>)}</ul>
        }));
    "#,
    );
    app.set_input("limit", number(2.));
    let keys = (1..=4)
        .map(|id| app.supply("items", id, &[("n", app.value(number(id as f64)))]))
        .collect::<Vec<_>>();
    assert_eq!(app.outputs("names"), [number(2.), number(3.)]);
    let changes = app
        .paint(&mut Default::default())
        .into_iter()
        .filter_map(|cmd| match cmd {
            render::Command::Render(change) => Some(change),
            _ => None,
        });
    assert_eq!(
        inserted_items(changes)
            .into_iter()
            .map(|(id, _)| id)
            .collect::<Vec<_>>(),
        [keys[1].id, keys[2].id]
    );
}

#[test]
fn a_bound_handler_folds_a_snapshot_and_keeps_the_seed_in_scope() {
    let mut app = Survey::source(
        r#"
        import {handler,pattern,type PatternState,type Default,UI} from '@commonfabric/pattern-language';
        interface Visit {n:number}
        interface State {visits:Visit[];total:Default<number,0>}
        const count=handler<void,State>((_,s)=>{
            const seed=s.total;
            let visits=0;
            s.visits.forEach(v=>{visits+=v.n;});
            s.total=s.visits.reduce((a,v)=>a+v.n+seed,seed)+visits;
        });
        export const Poll=pattern((s:PatternState<State>)=>({total:s.total,[UI]:<button onClick={count(s)}>Count</button>}));
    "#,
    );
    let id = HandlerId(app.lock.handlers.active["entry#count"]);
    assert!(app.plan.handlers[&id].bound);
    assert!(app.plan.handlers[&id].exported_verb.is_none());
    app.supply("visits", 1, &[("n", app.value(number(2.)))]);
    app.supply("visits", 2, &[("n", app.value(number(3.)))]);
    app.send("count", vec![]);
    assert_eq!(app.output("total"), number(10.));
    app.send("count", vec![]);
    assert_eq!(app.output("total"), number(40.));
}

#[test]
fn snapshot_callbacks_observe_their_stage_and_implicit_seeds() {
    let mut app = Survey::source(
        r#"
        import {pattern,type PatternState,UI} from '@commonfabric/pattern-language';
        interface Row {n:number}
        function project(x:number,i:number):number {return x+i;}
        export const Read=pattern((s:PatternState<{rows:Row[];start:number;end:number}>)=>({
            result:Array.from(s.rows).slice(s.start+1,s.end-1).filter((r,i)=>i!==1).map((r,i)=>r.n+i).join(),
            named:Array.from([4,4],project).join(),
            forward:[1,2,3].reduce((a,n,i)=>a*10+n+i),
            backward:[1,2,3].reduceRight((a,n,i)=>a*10+n+i),
            [UI]:<div>{Array.from(["a","b"]).map((x,i)=><span>{x+i.toString()}</span>)}</div>
        }));
    "#,
    );
    for id in 1..=5 {
        app.supply("rows", id, &[("n", app.value(number(id as f64)))]);
    }
    app.set_input("start", number(0.));
    app.set_input("end", number(5.));
    assert_eq!(app.output("result"), text("2,5"));
    assert_eq!(app.output("named"), text("4,5"));
    assert_eq!(app.output("forward"), number(135.));
    assert_eq!(app.output("backward"), number(331.));
    let commands = app.paint(&mut Default::default());
    rendered(&commands, text("a0"));
    rendered(&commands, text("b1"));
}

#[test]
fn indexed_filters_and_for_each_count_matching_rows() {
    let mut app = Survey::source(
        r#"
        import {pattern,type PatternState} from '@commonfabric/pattern-language';
        interface Item {n:number}
        export const Read=pattern((s:PatternState<{items:Item[]}>)=>{
            let total=0;
            s.items.forEach((r,i)=>{if(r.n>i){total++;}});
            return {total,filtered:s.items.filter((r,i)=>r.n>i).length};
        });
    "#,
    );
    for id in 1..=3 {
        app.supply("items", id, &[("n", app.value(number(2.)))]);
    }
    assert_eq!(app.output("total"), number(2.));
    assert_eq!(app.output("filtered"), number(2.));
}

#[test]
fn keyed_array_copies_and_computed_constant_windows_keep_row_keys() {
    for source in [
        "Array.from(s.items)",
        "Array.from(s.items,r=>r.n)",
        "s.items.flat()",
    ] {
        let expr = if source.contains("r=>") { "v" } else { "v.n" };
        let mut app = Survey::source(&format!(
            r#"
            import {{pattern,type PatternState,UI}} from '@commonfabric/pattern-language';
            interface Item {{n:number}}
            export const Read=pattern((s:PatternState<{{items:Item[]}}>)=>({{
                [UI]:<ol>{{{source}.slice(1+0,1+1).map(v=><li>{{{expr}}}</li>)}}</ol>
            }}));
        "#
        ));
        app.supply("items", 1, &[("n", app.value(number(3.)))]);
        let second = app.supply("items", 2, &[("n", app.value(number(3.)))]);
        let changes = app
            .paint(&mut Default::default())
            .into_iter()
            .filter_map(|cmd| match cmd {
                render::Command::Render(change) => Some(change),
                _ => None,
            });
        assert_eq!(
            inserted_items(changes)
                .into_iter()
                .map(|(id, _)| id)
                .collect::<Vec<_>>(),
            [second.id]
        );
    }
}

#[test]
fn nested_joins_keep_entry_pairs_and_skip_empty_flat_map_results() {
    let mut app = Survey::source(
        r#"
        import {pattern,type PatternState} from '@commonfabric/pattern-language';
        export const Read=pattern((s:PatternState<{n:number}>)=>{
            const xs=[s.n,2,3];
            return {
                pairs:xs.entries().join("|"),
                nested:[xs,xs].flat(0).join("|"),
                selected:xs.flatMap(x=>x===2?[]:[x,x]).join(),
                pairLengths:xs.entries().map(entry=>entry.length).join()
            };
        });
    "#,
    );
    app.set_input("n", number(1.));
    for (name, expected) in [
        ("pairs", "0,1|1,2|2,3"),
        ("nested", "1,2,3|1,2,3"),
        ("selected", "1,1,3,3"),
        ("pairLengths", "2,2,2"),
    ] {
        assert_eq!(app.output(name), text(expected), "{name}");
    }
}

#[test]
fn flattening_and_reducing_stop_at_the_query_budget() {
    let mut app = Survey::source(
        r#"
        import {pattern,type PatternState} from '@commonfabric/pattern-language';
        export const Read=pattern((s:PatternState<{n:number}>)=>{
            const xs=[s.n,2,3,4,5,6,7,8];
            return {total:xs.flatMap(x=>xs.map(y=>x*y)).reduce((a,n)=>a+n,0)};
        });
    "#,
    );
    app.set_input("n", number(1.));
    let view = app.plan.interface.outputs.keys().next().unwrap();
    let query = app.plan.views[view].query;
    assert!(matches!(
        app.query_with_budget(query, &mut EvalCounters::default(), 128),
        Err(Refusal::Limit)
    ));
    assert_eq!(app.output("total"), number(1296.));
}

#[path = "../../../compiler/tests/fixtures/v2.rs"]
mod v2;

#[test]
fn conditional_click_offers_an_action_only_while_allowed_and_checks_again_on_send() {
    let mut app = Survey::source(v2::CONDITIONAL);
    let id = HandlerId(app.lock.handlers.active["entry#act"]);
    assert!(app.plan.handlers[&id].bound);
    let mut tree = render::Composition::default();
    for allowed in [false, true, false] {
        app.set_input("allowed", Value::Bool(allowed));
        let commands = app.paint(&mut tree);
        let arm = commands
            .iter()
            .find_map(|command| match command {
                render::Command::Render(render::Change::SetRegion { arm, .. }) => *arm,
                _ => None,
            })
            .unwrap();
        let root = app.plan.views[&ViewId(app.lock.root_view_id().unwrap())]
            .template
            .unwrap();
        let TemplateNode::Region { arms, .. } = &app.plan.templates[&root].root else {
            panic!()
        };
        let TemplateNode::Element { events, .. } = &app.plan.templates[&arms[&arm]].root else {
            panic!()
        };
        assert_eq!(events.len(), usize::from(allowed));
        if allowed {
            assert_eq!(
                events[&Text::from("click")].target,
                EventBindingTarget::Handler { handler: id }
            );
        }
        let before = app.output("count");
        app.send("act", vec![]);
        assert_eq!(
            app.output("count"),
            if allowed { number(1.) } else { before }
        );
    }
}

#[test]
fn flattened_tagged_members_read_common_fields_and_dispatch_by_each_literal() {
    let mut app = Survey::source(v2::TAGS);
    for (tag, kind, expected) in [
        (0, "thread", 5.),
        (1, "both", 10.),
        (2, "direct", 3.),
        (3, "other", 4.),
    ] {
        let mut fields = vec![text(kind), text("title")];
        if tag < 2 {
            fields.push(number(5.));
        }
        app.set_input(
            "item",
            Value::Union {
                tag,
                payload: app.value(app.record(fields)),
            },
        );
        assert_eq!(app.output("name"), text("title"));
        assert_eq!(app.output("kind"), text(kind));
        assert_eq!(app.output("size"), number(expected));
    }
}

#[test]
fn annotated_writer_updates_the_inherited_default() {
    let mut app = Survey::source(v2::WRITER);
    assert_eq!(app.output("count"), number(0.));
    app.send("act", vec![]);
    assert_eq!(app.output("count"), number(1.));
}

#[test]
fn unbound_writable_uses_the_instances_own_scoped_default() {
    let mut app = Survey::source(
        r#"
        import {handler,pattern,type PatternState,type PerUser,type Writable,type Default} from '@commonfabric/pattern-language';
        interface State {n:PerUser<Writable<Default<number,7>>>}
        const advance=handler<void,State>((_,s)=>{s.n.set(s.n.get()+1);});
        export const App=pattern((s:PatternState<State>)=>({n:s.n.get(),advance:advance(s)}));
    "#,
    );
    assert_eq!(app.output("n"), number(7.));
    app.send("advance", vec![]);
    assert_eq!(app.output("n"), number(8.));
}

mod pattern_test;

#[test]
fn shared_text_reads_versions_and_moves_a_selection_with_handler_edits() {
    let source = r#"
import {type Text,type TextRange,type FieldAnchors,anchorsOf,type Default, type PatternState, pattern, handler, UI} from "@commonfabric/pattern-language";
interface State {body:Default<Text,"abc">;mark?:TextRange}
const select=handler<{offset:number;version:number},State>((e,s)=>{
  s.mark=s.body.range(e.offset,2,e.version);
});
const stamp=handler<void,State>((_,s)=>{
  const held:FieldAnchors=anchorsOf(s.body);
  s.body.applyChanges([{from:0,to:0,insert:"!"}]);
});
const reset=handler<void,State>((_,s)=>{s.body="";});
const combined=handler<void,State>((_,s)=>{
  const prior=s.body.version;
  s.body.applyChanges([{from:0,to:0,insert:"xyz"}]);
  s.mark=s.body.range(1,2,prior);
});
export const Note=pattern((s:PatternState<State>)=>({[UI]:<cf-code-editor $value={s.body}/>,version:s.body.version,body:s.body,select:select(s),stamp:stamp(s),reset:reset(s),combined:combined(s)}));
"#;
    let mut app = Survey::compile(CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.into())].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    });
    assert_eq!(app.output("version"), number(0.));
    app.send("stamp", vec![]);
    app.send("select", vec![number(1.), number(0.)]);
    app.send("stamp", vec![]);
    assert_eq!(app.output("body"), text("!!abc"));
    assert_eq!(app.output("version"), number(2.));
    let source = app.input("body");
    assert_eq!(
        app.world.text[&source]
            .anchors
            .keys()
            .map(|k| k.0)
            .collect::<Vec<_>>(),
        [3, 4]
    );
    app.send("combined", vec![]);
    assert_eq!(
        app.world.text[&source]
            .anchors
            .keys()
            .map(|k| k.0)
            .collect::<Vec<_>>(),
        [4, 5]
    );
    app.send("reset", vec![]);
    assert_eq!(app.output("version"), number(4.));
    assert!(app.world.text[&source].anchors.keys().all(|k| k.0 == 0));
}

#[test]
fn copying_an_overwritten_position_reads_the_latest_binding() {
    let mut app = Survey::source(
        r#"
        import {type Text,type TextRange,type Default,type PatternState,pattern,handler} from "@commonfabric/pattern-language";
        interface State {body:Default<Text,"abc">;mark?:TextRange;copy?:TextRange}
        const select=handler<void,State>((_,s)=>{s.mark=s.body.range(1,2);});
        const reselect=handler<void,State>((_,s)=>{
          s.body.applyChanges([{from:0,to:0,insert:"!"}]);
          s.mark=s.body.range(1,2);
          s.copy=s.mark;
        });
        const replace=handler<void,State>((_,s)=>{
          s.mark={from:1,to:2};
          s.copy=s.mark;
        });
        export const Note=pattern((s:PatternState<State>)=>({
          select:select(s),reselect:reselect(s),replace:replace(s)
        }));
        "#,
    );
    let mark = app.input("mark");
    let copy = app.input("copy");
    app.send("select", vec![]);
    let body = app.input("body");
    assert_eq!(app.world.positions[&mark], body);
    app.send("reselect", vec![]);
    assert_eq!(app.world.positions[&copy], body);
    assert_eq!(
        app.world.text[&body]
            .anchors
            .keys()
            .map(|k| k.0)
            .collect::<Vec<_>>(),
        [1, 1, 2, 2]
    );
    app.send("replace", vec![]);
    assert_eq!(
        app.world.rows[&copy.0].fields[&copy.1],
        app.world.rows[&mark.0].fields[&mark.1]
    );
    assert!(!app.world.positions.contains_key(&mark));
    assert!(!app.world.positions.contains_key(&copy));
}

#[test]
fn handler_and_client_edits_share_one_batch_and_restore_the_range() {
    use commonfabric_core_exec::runtime::collaborative::{Address, TextWrite, durable};
    use commonfabric_core_ir::collaborative;
    use commonfabric_core_store::{
        binding::{Row as StoredRow, RowLabels, Store},
        log::EventOutcome,
        schema::{RelationKey, Value as Stored},
        sequencer::{BatchLimits, EventOverlay, OverlayView, QueuedEvent, Sequencer, text::Field},
    };
    let source = r#"
import {type Text,type TextRange,type Default,type PatternState,pattern,handler,UI} from "@commonfabric/pattern-language";
interface State {body:Default<Text,"abc">;mark?:TextRange;notes:{range:TextRange}[]}
const stamp=handler<void,State>((_,s)=>{
  s.mark=s.body.range(1,2);
  s.notes.push({range:s.body.range(1,2)});
  const note=s.notes.at(0);
  if(note!==undefined) note.range={from:0,to:1};
  s.body.applyChanges([{from:0,to:0,insert:"!"}]);
});
export const Note=pattern((s:PatternState<State>)=>({[UI]:<cf-code-editor $value={s.body} highlights={s.mark ? [{range:s.mark,active:true}] : []}/>,version:s.body.version,stamp:stamp(s)}));
"#;
    let mut app = Survey::compile(CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.into())].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    });
    let body = app.input("body");
    let mark = app.input("mark");
    let handler = HandlerId(app.lock.handlers.active["entry#stamp"]);
    let public = app.labels.public();
    let writes = app
        .dispatch_writes(None, handler, app.record(vec![]), public.clone())
        .unwrap();
    let notes = app.relation("notes");
    let range = app.field(notes, "range");
    let holder = (app.only_row("notes"), range);
    assert!(writes.iter().any(|write| matches!(
        &write.text,
        Some(TextWrite::Created(fields)) if fields == &[(range, body.clone(), 0)]
    )));
    assert!(!app.world.positions.contains_key(&holder));
    let replacement = commonfabric_core_exec::client::encode_field(
        &app.plan,
        app.plan.relations[&notes].fields[&range].ty.ty,
        &app.world.rows[&holder.0].fields[&range],
    )
    .unwrap();
    let mut store = Store::open_in_memory().unwrap();
    store.install_plan(&app.plan).unwrap();
    let plan_hash = executable_hash(&app.plan).unwrap().0;
    let resolve = |address: &Address| {
        Ok(Field {
            relation: RelationKey {
                lineage: app.plan.header.lineage,
                relation: address.0.relation,
            },
            row: *address.0.id.as_bytes(),
            field: address.1.0,
        })
    };
    let target = resolve(&body).unwrap();
    let mut seq = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
    let events = (1..=2)
        .map(|ingress| QueuedEvent {
            ingress,
            principal: [ingress as u8; 32],
            target: vec![1],
            retry_key: None,
            plan_hash,
            arguments: vec![],
            evidence: None,
            admitted_at_ms: 0,
            random_seed: [0; 32],
            provenance: None,
        })
        .collect();
    let report = seq
        .submit(
            events,
            &mut |event: &QueuedEvent, view: &mut OverlayView<'_>| {
                let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
                if event.ingress == 1 {
                    let row = StoredRow {
                        id: target.row,
                        partition: 0,
                        owner: [1; 32],
                        issuer: None,
                        labels: RowLabels {
                            declared: 0,
                            derived: 0,
                            integrity: 0,
                            existence: 0,
                            link: 0,
                        },
                        expiry: None,
                        version: -1,
                        occurrence: None,
                        fields: [
                            (target.field, Stored::Text(b"abc".to_vec())),
                            (
                                mark.1.0,
                                Stored::Record(
                                    [(0, Stored::number(1.)), (1, Stored::number(2.))].into(),
                                ),
                            ),
                        ]
                        .into(),
                        field_labels: Default::default(),
                        reference_labels: Default::default(),
                        visibility: [(commonfabric_core_store::schema::Index::Owner, 0)].into(),
                    };
                    let note = resolve(&holder)?;
                    overlay.upserts.push((
                        note.relation,
                        StoredRow {
                            id: note.row,
                            fields: [(note.field, replacement.clone())].into(),
                            ..row.clone()
                        },
                    ));
                    overlay.upserts.push((target.relation, row));
                    for write in &writes {
                        durable::stage(view, &mut overlay, write, resolve, |_| Ok(0))?;
                    }
                } else {
                    let change = collaborative::Change {
                        from: 0,
                        to: 0,
                        insert: vec![63],
                    };
                    assert_eq!(
                        view.edit_text(&mut overlay, target, Some(0), vec![change])?,
                        Ok(2)
                    );
                }
                Ok(overlay)
            },
            Default::default(),
        )
        .unwrap();
    assert_eq!(report.physical_row_writes, 2);
    app.world.text.clear();
    app.world.positions.clear();
    store
        .reader()
        .unwrap()
        .read(|snapshot| {
            let stored = snapshot.get(target.relation, &target.row)?.unwrap();
            assert_eq!(
                stored.fields[&target.field],
                Stored::Text(b"!?abc".to_vec())
            );
            app.world
                .rows
                .get_mut(&body.0)
                .unwrap()
                .fields
                .insert(body.1, Datum::new(text("!?abc"), public.clone()));
            durable::restore(
                &mut app.world,
                snapshot,
                target,
                &mut app.labels,
                |field| {
                    Ok((
                        RowKey {
                            relation: field.relation.relation,
                            id: Id::from_bytes(field.row),
                        },
                        FieldId(field.field),
                    ))
                },
                |_| Ok(public.clone()),
            )
        })
        .unwrap();
    assert_eq!(app.output("version"), number(2.));
    assert!(!app.world.positions.contains_key(&holder));
    assert_eq!(app.world.positions[&mark], body);
    assert_eq!(
        app.world.text[&body]
            .anchors
            .keys()
            .map(|k| k.0)
            .collect::<Vec<_>>(),
        [3, 4]
    );
    let range = &app.world.rows[&mark.0].fields[&mark.1];
    let record = match &*range.value {
        Value::Some(inner) => &*inner.value,
        other => other,
    };
    let Value::Record(fields) = record else {
        panic!("missing restored range")
    };
    assert_eq!(*fields[&0].value, number(3.));
    assert_eq!(*fields[&1].value, number(4.));
    let input = *app
        .plan
        .interface
        .text_editors
        .values()
        .next()
        .unwrap()
        .values()
        .next()
        .unwrap();
    let session = app.session();
    assert!(
        app.world
            .may_receive_presence(&mut app.labels, session.clearance(), input)
    );
    let private = app
        .labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("bob".into())]],
            integrity: vec![],
        })
        .unwrap();
    app.world
        .rows
        .get_mut(&body.0)
        .unwrap()
        .fields
        .get_mut(&body.1)
        .unwrap()
        .label = private;
    assert!(
        !app.world
            .may_receive_presence(&mut app.labels, session.clearance(), input)
    );
    assert!(app.invoke("stamp", app.record(vec![]), public).is_err());
    assert_eq!(app.world.text[&body].version(), 2);
}

#[test]
fn system_utc_iso_and_string_helpers_execute_in_the_bootstrap_profile() {
    let mut app = Survey::source(
        r#"
        import {pattern,type PatternState} from "@commonfabric/pattern-language";
        function short(did:string|undefined):string {
            if (!did) return "";
            return did.replace("did:", "");
        }
        export const Dates=pattern((s:PatternState<{ms:number; iso:string; did?:string}>)=>({
            formatted:new Date(s.ms).toISOString(),parsed:Date.parse(s.iso),
            label:short(s.did),colon:s.iso.indexOf(":", 2)
        }));
    "#,
    );
    for (ms, iso) in [
        (0., "1970-01-01T00:00:00.000Z"),
        (-1., "1969-12-31T23:59:59.999Z"),
        (951782400123., "2000-02-29T00:00:00.123Z"),
        (-62167219200000., "0000-01-01T00:00:00.000Z"),
        (-8640000000000000., "-271821-04-20T00:00:00.000Z"),
        (8640000000000000., "+275760-09-13T00:00:00.000Z"),
    ] {
        app.set_input("ms", number(ms));
        app.set_input("iso", text(iso));
        assert_eq!(app.output("formatted"), text(iso));
        assert_eq!(app.output("parsed"), number(ms));
    }
    for (written, ms) in [
        ("1970-01-01T01:00:00+01:00", 0.),
        ("1970-01-01 01:00+0100", 0.),
        ("1969-12-31T24:00Z", 0.),
        ("1970", 0.),
        ("1970-02", 2678400000.),
        ("2026-12-22", 1797897600000.),
        ("Tue, 22 Dec 2026 10:00:00 +0100", 1797930000000.),
        ("22 Dec 26 10:00 GMT", 1797933600000.),
        ("Tue,  1 Dec 1998 02:00:00 -0800 (PST)", 912506400000.),
        ("Tue, 1 Dec 98 02:00:00 PST", 912506400000.),
        ("Tue, 1 Dec 98 02:00:00 EDT", 912492000000.),
    ] {
        app.set_input("iso", text(written));
        assert_eq!(app.output("parsed"), number(ms), "{written}");
    }
    for invalid in [
        "1900-02-29T00:00:00Z",
        "1970-01-01T00:00:00",
        "1970-01-01T24:01Z",
        "1970-01-01T00:00+24:00",
        "Mon, 31 Nov 2026 10:00:00 +0100",
        "Tue, 22 Anf 2026 10:00:00 +0100",
        "Tue, 22 Dec 2026 10:00:00",
        "Tue, 22 Dec 2026 10:00:00 XST",
        "",
        "not a date",
    ] {
        app.set_input("iso", text(invalid));
        assert_eq!(app.output("parsed"), number(f64::NAN), "{invalid}");
    }
    app.set_input("iso", text("😀:end"));
    assert_eq!(app.output("colon"), number(2.));
    assert_eq!(app.output("label"), text(""));
    app.set_input("did", text("did:abc"));
    assert_eq!(app.output("label"), text("abc"));
}

#[test]
fn system_wish_distinguishes_refusal_from_other_unavailable_states() {
    let mut app = Survey::source(
        r#"
        import {pattern,isReady,isRefused,isUnavailable,type PatternState,type Wish} from "@commonfabric/pattern-language";
        type State = {offer:Wish<string,"space","label">};
        export const Offers=pattern((s:PatternState<State>)=>({
            ready:isReady(s.offer),refused:isRefused(s.offer),missing:isUnavailable(s.offer)
        }));
    "#,
    );
    app.set_input("offer", text(""));
    assert_eq!(app.output("ready"), Value::Bool(true));
    assert_eq!(app.output("missing"), Value::Bool(false));
    for reason in [
        UnavailableReason::Refused,
        UnavailableReason::Pending,
        UnavailableReason::Syncing,
        UnavailableReason::Obsolete,
        UnavailableReason::Error,
    ] {
        app.world
            .reasons
            .insert(ParameterId(0), app.value(Value::Reason(reason)));
        assert_eq!(app.output("ready"), Value::Bool(false));
        assert_eq!(app.output("missing"), Value::Bool(true));
        assert_eq!(
            app.output("refused"),
            Value::Bool(reason == UnavailableReason::Refused)
        );
    }
}

#[test]
fn system_byte_events_round_trip_without_text_conversion() {
    let mut app = Survey::source(
        r#"
        import {pattern,handler,type PatternState} from "@commonfabric/pattern-language";
        interface Input { picture?:Uint8Array }
        const set=handler<{detail:{bytes:Uint8Array}},Input>((event,s)=>{s.picture=event.detail.bytes});
        export const Pictures=pattern((s:PatternState<Input>)=>({set:set(s),picture:s.picture}));
    "#,
    );
    for bytes in [vec![0, 255, 128], vec![]] {
        let value = Value::Bytes(Bytes(bytes));
        app.send("set", vec![app.record(vec![value.clone()])]);
        assert_eq!(unwrap_present(app.output("picture")), value);
    }
}

#[test]
fn byte_length_counts_event_and_stored_bytes() {
    let mut app = Survey::source(
        r#"
        import {pattern,handler,type PatternState} from "@commonfabric/pattern-language";
        interface Input { picture:Bytes; size:number }
        const set=handler<{detail:{bytes:Bytes}},Input>((event,s)=>{
            s.picture=event.detail.bytes;
            s.size=event.detail.bytes.length;
        });
        export const Pictures=pattern((s:PatternState<Input>)=>({set:set(s),size:s.size,stored:s.picture.length}));
    "#,
    );
    for bytes in [vec![0, 255, 128], vec![], vec![42; 8192]] {
        let expected = number(bytes.len() as f64);
        app.send("set", vec![app.record(vec![Value::Bytes(Bytes(bytes))])]);
        assert_eq!(app.output("size"), expected);
        assert_eq!(app.output("stored"), expected);
    }
}

#[test]
fn split_normalization_and_code_points_keep_javascript_string_semantics() {
    let mut app = Survey::source(
        r#"
        import {pattern,type PatternState} from "@commonfabric/pattern-language";
        export const Strings=pattern((s:PatternState<{body:string; sep:string; index:number}>)=>({
            lines:s.body.split("\n").join("|"), parts:s.body.split(s.sep).join("|"),
            count:s.body.split(s.sep,2).length, normal:s.body.normalize("NFC"),
            defaultForm:s.body.normalize(), point:s.body.codePointAt(s.index)
        }));
    "#,
    );
    app.set_input("body", text("a\n\nb\n"));
    app.set_input("sep", text("\n\n"));
    app.set_input("index", number(0.));
    assert_eq!(app.output("lines"), text("a||b|"));
    assert_eq!(app.output("parts"), text("a|b\n"));
    app.set_input("body", text("😀e\u{301}"));
    app.set_input("sep", text(""));
    assert_eq!(app.output("count"), number(2.));
    for key in ["normal", "defaultForm"] {
        assert_eq!(app.output(key), text("😀é"));
    }
    for (index, expected) in [
        (0., number(128512.)),
        (1., number(56832.)),
        (2., number(101.)),
        (4., Value::Undefined),
        (-1., Value::Undefined),
    ] {
        app.set_input("index", number(index));
        assert_eq!(unwrap_present(app.output("point")), expected);
    }
}

#[test]
fn structured_claims_bind_the_issuer_and_reject_an_unlisted_writer() {
    let mut app = Survey::source(
        r#"
        import {pattern,handler,type PatternState,type Principal,type CurrentPrincipal,
            type AddIntegrity,type WriteAuthorizedBy} from "@commonfabric/pattern-language";
        type Claims = readonly [{kind:"authored-by";subject:CurrentPrincipal},
            {kind:"represents-principal";subject:CurrentPrincipal}];
        type Input = {who:WriteAuthorizedBy<AddIntegrity<Principal,Claims>,typeof set>};
        const set=handler<void,Input>((_,s,ctx)=>{s.who=ctx.issuer});
        const other=handler<void,Input>((_,s,ctx)=>{s.who=ctx.issuer});
        export const ClaimsApp=pattern((s:PatternState<Input>)=>({set:set(s),other:other(s)}));
    "#,
    );
    app.send("set", vec![]);
    let (row, field) = app.input("who");
    let who = &app.world.rows[&row].fields[&field];
    assert_eq!(*who.value, Value::Principal("alice".into()));
    let label = app.labels.resolve(&who.label).unwrap();
    assert!(label.integrity().contains(&IntegrityAtom::AuthoredBy {
        sender: "alice".into(),
        message_id: None
    }));
    assert!(
        label
            .integrity()
            .contains(&IntegrityAtom::RepresentsPrincipal {
                subject: "alice".into()
            })
    );
    assert!(
        app.invoke("other", app.record(vec![]), app.labels.public())
            .is_err()
    );
}

/// A certificate says that the named writer wrote the value. Nobody wrote the
/// declared default of a new row.
#[test]
fn a_default_in_a_new_row_gives_no_evidence() {
    let mut app = Survey::source(
        r#"import {pattern,handler,type PatternState,type Default,
            type AddIntegrity,type WriteAuthorizedBy} from "@commonfabric/pattern-language";
        type Item = {title:string;seal:WriteAuthorizedBy<AddIntegrity<Default<string,"open">,"desk">,typeof settle>};
        type State = {items:Default<Item[],[]>};
        const settle=handler<void,State>((_,s)=>{for(const item of s.items)item.seal="closed";});
        const add=handler<void,State>((_,s)=>{s.items.push({title:"plain"})});
        const forge=handler<void,State>((_,s)=>{s.items.push({title:"forged",seal:"open"})});
        export const App=pattern((s:PatternState<State>)=>({
            items:s.items,settle:settle(s),add:add(s),forge:forge(s)}));"#,
    );
    let relation = app.relation("items");
    let field = app.field(relation, "seal");
    let seal = |app: &Survey| {
        let mut rows = app
            .world
            .rows
            .iter()
            .filter(|(k, _)| k.relation == relation);
        let (_, row) = rows.next().unwrap();
        assert!(rows.next().is_none());
        let value = &row.fields[&field];
        let label = app.labels.resolve(&value.label).unwrap();
        ((*value.value).clone(), label.integrity().to_vec())
    };
    assert!(
        app.invoke("forge", app.record(vec![]), app.labels.public())
            .is_err()
    );
    app.send("add", vec![]);
    assert_eq!(seal(&app), (Value::Text("open".into()), vec![]));
    app.send("settle", vec![]);
    let (value, claims) = seal(&app);
    assert_eq!(value, Value::Text("closed".into()));
    assert!(claims.contains(&IntegrityAtom::PolicyCertified {
        policy_id: "desk".into(),
        enforcer: None,
    }));
}

#[test]
fn handler_draws_advance_within_an_event_and_replay_on_retry() {
    let mut app = Survey::source(
        r#"import {handler,pattern,type PatternState} from '@commonfabric/pattern-language';
        type S={a:number;b:number};
        const draw=handler<void,S>((_,s,ctx)=>{s.a=ctx.random();s.b=ctx.random();});
        export const App=pattern((s:PatternState<S>)=>({draw:draw(s),a:s.a,b:s.b,finite:Number.isFinite(s.a)}));"#,
    );
    let draw = |app: &mut Survey| {
        app.send("draw", vec![]);
        [app.output("a"), app.output("b")]
    };
    let first = draw(&mut app);
    assert_ne!(first[0], first[1]);
    for value in &first {
        let Value::Number(n) = value else { panic!() };
        assert!((0.0..1.0).contains(&f64::from_bits(n.bits())));
    }
    assert_eq!(app.output("finite"), Value::Bool(true));
    app.ingress -= 1;
    assert_eq!(draw(&mut app), first);
    assert_ne!(draw(&mut app), first);
    for n in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        app.set_input("a", number(n));
        assert_eq!(app.output("finite"), Value::Bool(false));
    }
}

#[test]
fn fixed_precision_uses_binary64_values_and_checks_the_truncated_precision() {
    let mut app = Survey::source(
        r#"import {handler,pattern,type PatternState} from '@commonfabric/pattern-language';
        type S={n:number; digits:number; opt?:number; result:string};
        const format=handler<void,S>((_,s)=>{s.result=s.n.toFixed(s.digits);});
        export const App=pattern((s:PatternState<S>)=>({
          format:format(s),whole:s.n.toFixed(),optional:s.n.toFixed(s.opt),result:s.result
        }));"#,
    );
    app.set_input("n", number(-2.5));
    assert_eq!(app.output("whole"), Value::Text("-3".into()));
    app.set_input("opt", Value::Undefined);
    assert_eq!(app.output("optional"), Value::Text("-3".into()));
    app.set_input("opt", number(2.));
    assert_eq!(app.output("optional"), Value::Text("-2.50".into()));
    for (value, digits, expected) in [
        (0.125, 2.9, "0.13"),
        (1.005, 2., "1.00"),
        (2.5, f64::NAN, "3"),
        (-0.0, 2., "0.00"),
        (-0.001, 2., "-0.00"),
        (f64::NAN, 2., "NaN"),
        (f64::INFINITY, 1., "Infinity"),
        (f64::NEG_INFINITY, 1., "-Infinity"),
        (1e21, 2., "1e+21"),
        (
            0.1,
            100.,
            "0.1000000000000000055511151231257827021181583404541015625000000000000000000000000000000000000000000000",
        ),
    ] {
        app.set_input("n", number(value));
        app.set_input("digits", number(digits));
        app.send("format", vec![]);
        assert_eq!(app.output("result"), Value::Text(expected.into()));
    }
    for digits in [-1., 101., f64::INFINITY, f64::NEG_INFINITY] {
        app.set_input("digits", number(digits));
        assert_eq!(
            app.invoke("format", app.record(vec![]), app.labels.public()),
            Err(RunFault::Range)
        );
    }
}

#[test]
fn t_lang_3_stored_comparisons_and_computed_number_tests() {
    let mut app = Survey::source(
        r#"
        import {pattern, type PatternState} from '@commonfabric/pattern-language';
        export const App=pattern((s:PatternState<{count:bigint; n:number; maybe?:number; text:string}>)=>({
            less:s.count<10n, equal:s.count===10n, minimum:s.count>=-9223372036854775808n,
            emoji:/^\p{RGI_Emoji}$/v.test(s.text),
            stored:[Number.isFinite(s.n), Number.isInteger(s.n), Number.isNaN(s.n), Number.isSafeInteger(s.n)],
            computed:[Number.isFinite(s.n+0), Number.isInteger(s.n+0), Number.isNaN(s.n+0), Number.isSafeInteger(s.n+0)],
            optional:[Number.isFinite(s.maybe), Number.isInteger(s.maybe), Number.isNaN(s.maybe), Number.isSafeInteger(s.maybe)]
        }));
    "#,
    );
    for count in [i64::MIN, 9, 10, i64::MAX] {
        app.set_input("count", Value::Int(count));
        assert_eq!(app.output("less"), Value::Bool(count < 10));
        assert_eq!(app.output("equal"), Value::Bool(count == 10));
        assert_eq!(app.output("minimum"), Value::Bool(true));
    }
    for (s, yes) in [
        ("1️⃣", true),
        ("🇨🇭", true),
        ("👨‍👩‍👧‍👦", true),
        ("👍🏾", true),
        ("😀😀", false),
        ("🇨", false),
        ("x", false),
    ] {
        app.set_input("text", text(s));
        assert_eq!(app.output("emoji"), Value::Bool(yes));
    }
    let results = |value: Value| {
        let Value::Array(values) = value else {
            panic!()
        };
        values
            .iter()
            .map(|v| *v.value == Value::Bool(true))
            .collect::<Vec<_>>()
    };
    app.set_input("maybe", Value::Undefined);
    assert_eq!(results(app.output("optional")), [false; 4]);
    for (n, expected) in [
        (1., [true, true, false, true]),
        (1.5, [true, false, false, false]),
        (f64::NAN, [false, false, true, false]),
        (f64::INFINITY, [false; 4]),
        (f64::NEG_INFINITY, [false; 4]),
        (9007199254740992., [true, true, false, false]),
    ] {
        app.set_input("n", number(n));
        app.set_input("maybe", number(n));
        for name in ["stored", "computed", "optional"] {
            assert_eq!(results(app.output(name)), expected, "{name} {n}");
        }
    }
}

#[test]
fn t_view_25_thread_windows_keep_keyed_mounts() {
    for expression in ["older.concat(latest)", "[...older,...latest]"] {
        let mut app = Survey::source(&format!(
            r#"
            import {{pattern, type PatternState, UI}} from '@commonfabric/pattern-language';
            interface Reply {{ n:number }}
            export const List=pattern((s:PatternState<{{items:Reply[]; count:number}}>)=>{{
                const older=s.items.slice(0,s.count);
                const latest=s.items.slice(-100);
                return {{replies:{expression},numbers:{expression}.map(r=>r.n),[UI]:<ul>{{{expression}.map(r=><li>{{r.n}}</li>)}}</ul>}};
            }});
        "#
        ));
        let mut tree = render::Composition::default();
        let paint = |app: &mut Survey, tree: &mut render::Composition| {
            app.paint(tree)
                .into_iter()
                .filter_map(|cmd| match cmd {
                    render::Command::Render(change) => Some(change),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        app.set_input("count", number(2.));
        let mut rows = vec![];
        for i in 1..=101 {
            rows.push(
                app.supply("items", i, &[("n", app.value(number(i.into())))])
                    .id,
            );
        }
        let items = inserted_items(paint(&mut app, &mut tree));
        assert_eq!(items.len(), 102);
        assert_eq!(app.outputs("replies").len(), 102);
        assert_eq!(
            app.outputs("numbers"),
            (1..=2)
                .chain(2..=101)
                .map(|n| number(n as f64))
                .collect::<Vec<_>>()
        );
        assert_eq!(items[1].0, rows[1]);
        assert_ne!(items[2].0, rows[1]);
        assert_ne!(items[1].1, items[2].1);
        assert_eq!(
            items[3..].iter().map(|item| item.0).collect::<Vec<_>>(),
            rows[2..]
        );
        rows.push(
            app.supply("items", 102, &[("n", app.value(number(102.)))])
                .id,
        );
        let changes = paint(&mut app, &mut tree);
        assert!(
            changes
                .iter()
                .any(|c| matches!(c,render::Change::ListRemove{key,..} if *key==items[2].0))
        );
        rows.push(
            app.supply("items", 103, &[("n", app.value(number(103.)))])
                .id,
        );
        app.set_input("count", number(3.));
        let changes = paint(&mut app, &mut tree);
        assert!(!changes.iter().any(|c| matches!(
            c,
            render::Change::ListRemove { .. } | render::Change::ListMove { .. }
        )));
        app.set_input("count", number(4.));
        let changes = paint(&mut app, &mut tree);
        assert!(
            !changes
                .iter()
                .any(|c| matches!(c, render::Change::ListMove { .. }))
        );
    }
}

#[test]
fn t_view_25_per_session_flag_follows_the_owner() {
    let mut request = composites::home();
    request.modules.insert(
        "main.tsx".into(),
        r#"
        import {pattern, type PatternState, UI} from '@commonfabric/pattern-language';
        import {type Reply, Card} from './index';
        export const List=pattern((s:PatternState<{items:Reply[]; count:number}>)=>{
            const older=s.items.slice(0,s.count);
            const latest=s.items.slice(-100);
            return {[UI]:<ul>{older.concat(latest).map(r=><li>{r.n}<Card/></li>)}</ul>};
        });
    "#
        .into(),
    );
    request.modules.insert("library.tsx".into(),r#"
        import {pattern, handler,type PatternState,type Default,type PerSession,UI} from '@commonfabric/pattern-language';
        export interface Reply {n:number}
        interface S {flag:PerSession<Default<boolean,false>>}
        const select=handler<void,S>((_,s)=>{s.flag=true;});
        export const Card=pattern((s:PatternState<S>)=>({
            select:select(s), [UI]:<button onClick={select(s)}>{s.flag ? "set" : "clear"}</button>
        }));
    "#.into());
    let mut app = Survey::compile(request);
    app.set_input("count", number(1.));
    let mut tree = render::Composition::default();
    for i in 1..=101 {
        app.supply("items", i, &[("n", app.value(number(i.into())))]);
    }
    let owner = Id::from_bytes([2; 32]);
    let owners = |commands: &[render::Command]| {
        commands
            .iter()
            .filter_map(|cmd| match cmd {
                render::Command::MountSlot {
                    key:
                        render::ChildKey::Application {
                            owner: Some(key), ..
                        },
                    instance,
                    ..
                } => Some((*key, *instance)),
                _ => None,
            })
            .collect::<PlanTable<_, _>>()
    };
    let mounts = owners(&app.paint(&mut tree));
    let instance = mounts[&owner];
    let child = app.library[0].0.verified();
    let handler = *child.executable().handlers.keys().next().unwrap();
    let hash = child.hash();
    let original = app.world.clone();
    app.dispatch(Some(hash), handler, app.record(vec![]), app.labels.public())
        .unwrap();
    app.children
        .insert(owner, std::mem::replace(&mut app.world, original));
    rendered(&app.paint(&mut tree), text("set"));
    app.set_input("count", number(2.));
    let overlap = app.paint(&mut tree);
    let extra = owners(&overlap);
    assert_eq!(extra.len(), 1);
    assert!(!extra.contains_key(&owner));
    rendered(&overlap, text("clear"));
    app.supply("items", 102, &[("n", app.value(number(102.)))]);
    let after = app.paint(&mut tree);
    assert!(!owners(&after).contains_key(&owner));
    assert!(!after.iter().any(|cmd|matches!(cmd,render::Command::Render(render::Change::Unmount{instance:render::InstanceRef::Explicit(id)}) if *id==instance)));
    let refreshed = app.paint(&mut render::Composition::default());
    rendered(&refreshed, text("set"));
}

#[test]
fn t_view_25_distinct_collections_and_nested_windows() {
    let mut app = Survey::source(
        r#"
        import {pattern, type PatternState, UI} from '@commonfabric/pattern-language';
        interface Reply {n:number}
        export const List=pattern((s:PatternState<{left:Reply[];right:Reply[]}>)=>({
            numbers:s.left.concat(s.right).map(r=>r.n),
            [UI]:<ul>{s.left.concat(s.left).slice(0,2).concat(s.left).map(r=><li>{r.n}</li>)}</ul>
        }));
    "#,
    );
    app.supply("left", 7, &[("n", app.value(number(7.)))]);
    app.supply("right", 2, &[("n", app.value(number(2.)))]);
    assert_eq!(app.outputs("numbers"), vec![number(7.), number(2.)]);
    let commands = app.paint(&mut render::Composition::default());
    let keys = commands
        .iter()
        .filter_map(|c| match c {
            render::Command::Render(render::Change::ListInsert { key, .. }) => Some(*key),
            _ => None,
        })
        .collect::<PlanKeys<_>>();
    assert_eq!(keys.len(), 3);
}

#[test]
fn t_lang_25_and_t_label_39_profile_projection_and_guarded_admission() {
    let mut app = Survey::source(
        r#"
        import {handler,pattern,principalOf,type PatternState,type Principal} from '@commonfabric/pattern-language';
        interface Profile { principal:Principal; name:string }
        interface Message { body:string }
        type State={profile:Profile;member:Principal;messages:Message[]};
        const admit=handler<{profile:Profile;value:Principal},State>(({profile,value},s)=>{
            if(principalOf(profile,"represents-principal")!==value) throw new Error("wrong profile");
            s.member=value;
        });
        export default pattern((s:PatternState<State>)=>({
            who:principalOf(s.profile,"represents-principal"),
            authors:s.messages.map(m=>({author:principalOf(m,"authored-by")})),
            admit:admit(s)
        }));
    "#,
    );
    app.bind_profile("name", true);
    let (owner, column) = app.input("profile");
    let Value::Reference(commonfabric_core_exec::Reference::Row(key)) =
        &*app.world.rows[&owner].fields[&column].value
    else {
        panic!()
    };
    let key = key.clone();
    let message = app.supply("messages", 7, &[("body", app.value(text("same message")))]);
    let body = app.field(message.relation, "body");
    for writer in ["alice", "bob"] {
        let field = app
            .world
            .rows
            .get_mut(&message)
            .unwrap()
            .fields
            .get_mut(&body)
            .unwrap();
        field.label = app
            .labels
            .intern(Label {
                confidentiality: vec![],
                integrity: vec![IntegrityAtom::AuthoredBy {
                    sender: writer.into(),
                    message_id: None,
                }],
            })
            .unwrap();
        let Value::Record(fields) = app.output("authors") else {
            panic!("expected the projected message")
        };
        assert_eq!(
            unwrap_present((*fields[&0].value).clone()),
            Value::Principal(writer.into())
        );
    }
    let original = app.world.rows.remove(&key).unwrap();
    let (view, _) = app
        .plan
        .interface
        .outputs
        .iter()
        .find(|(_, v)| v.name.current == Text::from("who"))
        .unwrap();
    let query = app.plan.views[view].query;
    let admit = |app: &mut Survey, who: &str| {
        app.invoke(
            "admit",
            app.record(vec![reference(&key), Value::Principal(who.into())]),
            app.labels.public(),
        )
    };
    for remote in [false, true] {
        let set = |app: &mut Survey, subjects: &[&str], reader: Option<&str>| {
            let mut profile = original.clone();
            for (name, subject) in ["name", "principal"].into_iter().zip(subjects) {
                let id = app.field(key.relation, name);
                profile.fields.get_mut(&id).unwrap().label = app
                    .labels
                    .intern(Label {
                        confidentiality: reader
                            .map(|u| vec![vec![Atom::User(u.into())]])
                            .unwrap_or_default(),
                        integrity: vec![IntegrityAtom::RepresentsPrincipal {
                            subject: (*subject).into(),
                        }],
                    })
                    .unwrap();
            }
            if remote {
                app.world.references.insert(
                    key.clone(),
                    commonfabric_core_exec::runtime::ReferenceRead::new(
                        "alice".into(),
                        Ok(profile),
                    ),
                );
            } else {
                app.world.rows.insert(key.clone(), profile);
            }
        };
        set(&mut app, &[], None);
        assert_eq!(app.output("who"), Value::Undefined);
        assert!(admit(&mut app, "alice").is_err());
        set(&mut app, &["alice"], None);
        assert_eq!(
            unwrap_present(app.output("who")),
            Value::Principal("alice".into())
        );
        assert!(admit(&mut app, "bob").is_err());
        admit(&mut app, "alice").unwrap();
        set(&mut app, &["alice", "bob"], None);
        assert_eq!(app.output("who"), Value::Undefined);
        assert!(admit(&mut app, "alice").is_err());
        set(&mut app, &["alice"], Some("alice"));
        assert!(admit(&mut app, "alice").is_err());
        for subject in ["alice", "bob"] {
            set(&mut app, &[subject], Some("bob"));
            assert!(matches!(
                app.query_with_budget(query, &mut EvalCounters::default(), 1_000_000),
                Err(Refusal::Denied(_))
            ));
            assert!(admit(&mut app, "alice").is_err());
        }
        app.world.rows.remove(&key);
    }
    use commonfabric_core_exec::availability::{Reason, Unavailable};
    let fault = Unavailable {
        reason: Reason::Syncing,
        label: app.labels.public(),
    };
    app.world.references.insert(
        key.clone(),
        commonfabric_core_exec::runtime::ReferenceRead::new("alice".into(), Err(fault)),
    );
    assert!(admit(&mut app, "alice").is_err());
}

#[test]
fn t_client_25_principal_display_obeys_clearance() {
    let mut app = Survey::source(
        r#"
        import {pattern,type PatternState,type Principal,UI} from '@commonfabric/pattern-language';
        export default pattern((s:PatternState<{member:Principal}>)=>({[UI]:<cf-principal value={s.member}/>}));
    "#,
    );
    app.set_input("member", Value::Principal("bob".into()));
    app.paint(&mut render::Composition::default());
    let (key, id) = app.input("member");
    app.world
        .rows
        .get_mut(&key)
        .unwrap()
        .fields
        .get_mut(&id)
        .unwrap()
        .label = app
        .labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("bob".into())]],
            integrity: vec![],
        })
        .unwrap();
    assert!(matches!(
        app.try_paint(&mut render::Composition::default()).err(),
        Some(Refusal::Denied(_))
    ));
}

#[test]
fn t_xspace_15_per_reference_guards_strict_count_and_storing_a_link() {
    use commonfabric_core_exec::{
        availability::{Reason, Unavailable},
        runtime::ReferenceRead,
    };
    let mut app = Survey::source(
        r#"
        import {pattern,handler,isRefused,isSyncing,type PatternState} from '@commonfabric/pattern-language';
        interface Room {title:string}
        interface Entry {room:Room}
        type State={entries:Entry[];rooms:Room[];selected:Room;saved:Entry[];title:string};
        const open=handler<void,State>((_,s)=>{s.title=s.selected.title;});
        const save=handler<void,State>((_,s)=>{s.saved.push({room:s.selected});});
        export default pattern((s:PatternState<State>)=>({
            titles:s.entries.map(e=>isRefused(e.room.title)?"refused":isSyncing(e.room.title)?"syncing":e.room.title),
            count:s.entries.filter(e=>e.room.title!=="").length,
            open:open(s),save:save(s)
        }));
    "#,
    );
    let relation = app.relation("rooms");
    let title = app.field(relation, "title");
    let key = |n| RowKey {
        relation,
        id: Id::from_bytes([n; 32]),
    };
    app.set_input("selected", reference(&key(1)));
    app.set_input("title", text("original"));
    let titles: Vec<_> = (1..=10).map(|n| text(&format!("Room {n}"))).collect();
    for (n, name) in (1..=10).zip(&titles) {
        let row = Row {
            existence: app.labels.public(),
            fields: [(title, app.value(name.clone()))].into(),
        };
        app.world
            .references
            .insert(key(n), ReferenceRead::new("alice".into(), Ok(row)));
        app.supply("entries", n, &[("room", app.value(reference(&key(n))))]);
    }
    assert_eq!(app.outputs("titles"), titles);
    assert_eq!(app.output("count"), number(10.));
    for n in 1..=4 {
        let fault = Unavailable {
            reason: if n == 4 {
                Reason::Syncing
            } else {
                Reason::Refused
            },
            label: app.labels.public(),
        };
        app.world
            .references
            .insert(key(n), ReferenceRead::new("alice".into(), Err(fault)));
    }
    let mut expected = titles;
    expected[..3].fill(text("refused"));
    expected[3] = text("syncing");
    assert_eq!(app.outputs("titles"), expected);
    let (id, _) = app
        .plan
        .interface
        .outputs
        .iter()
        .find(|(_, v)| v.name.current == Text::from("count"))
        .unwrap();
    assert_eq!(
        app.query_with_budget(
            app.plan.views[id].query,
            &mut EvalCounters::default(),
            1_000_000
        )
        .err(),
        Some(Refusal::Unavailable)
    );
    assert!(
        app.invoke("open", app.record(vec![]), app.labels.public())
            .is_err()
    );
    app.send("save", vec![]);
    let saved = app.relation("saved");
    let field = app.field(saved, "room");
    assert!(
        app.world
            .rows
            .iter()
            .any(|(k, r)| k.relation == saved && *r.fields[&field].value == reference(&key(1)))
    );
}

#[test]
fn scalar_parts_share_the_fuel_of_the_page() {
    let mut host = Survey::source(
        r#"import {pattern,UI,type PatternRef,type PatternState} from "@commonfabric/pattern-language";
        type Input={editor:PatternRef<{},{title:string}>};
        export const Composer=pattern((s:PatternState<Input>)=>{
            const current=s.editor({});
            return {[UI]:<div>{current.title}{current.title}</div>};
        });"#,
    );
    let child = Survey::source(
        r#"import {pattern,UI,type PatternState} from "@commonfabric/pattern-language";
        export const Editor=pattern((_:PatternState<{}>)=>({title:"Editor",[UI]:<p>edit</p>}));"#,
    );
    let hash = executable_hash(&child.plan).unwrap();
    let installed =
        InstalledPlan::install_with_imports(&encode_executable(&child.plan).unwrap(), hash, &[])
            .unwrap();
    let view = ViewId(child.lock.views.active[&format!("{}.[UI]", child.root)]);
    host.library.push((installed, view));
    let use_id = SubPlanUseId(100);
    host.plan.sub_plans.insert(
        use_id,
        SubPlanUse {
            mode: SubPlanMode::Once,
            site: SiteId([1; 32]),
            target: SubPlanTarget::Plan { hash },
            bindings: Default::default(),
        },
    );
    host.set_input(
        "editor",
        Value::Reference(commonfabric_core_exec::Reference::Pattern {
            use_id,
            bindings: Default::default(),
        }),
    );
    let mut counters = EvalCounters::default();
    let commands = host
        .paint_with_budget(&mut Default::default(), &mut counters, 65536)
        .unwrap();
    assert_eq!(
        commands
            .iter()
            .filter(|command| matches!(command,
                render::Command::Minimum { text: Some(shown), .. } if *shown.value == text("Editor")
            ))
            .count(),
        2
    );
    assert!(matches!(
        host.paint_with_budget(
            &mut Default::default(),
            &mut Default::default(),
            counters.fuel_used - 1
        ),
        Err(Refusal::Limit)
    ));
}

#[test]
fn t_lang_24_browser_switches_the_slot_and_restores_only_its_own_session_flag() {
    use commonfabric_core_exec::{
        Reference,
        client::{BrowserCore, BrowserPolicy, Gesture},
        render::{Command, InstanceRef},
    };
    let mut host = Survey::source(
        r#"import {pattern,UI,type PatternRef,type PatternState} from "@commonfabric/pattern-language";
        type Input={editor:PatternRef<{},{title:string}>};
        export const Composer=pattern((s:PatternState<Input>)=>{
            const current=s.editor({});
            const First=s.editor;
            const Second=s.editor;
            return {[UI]:<div>before{current.title}<First/><Second/>after</div>};
        });"#,
    );
    let mut plans = vec![];
    let mut policy = BrowserPolicy::default();
    for n in 1..=3 {
        let child=Survey::source(&r#"import {pattern,UI,handler,type PatternState,type Default,type PerSession} from "@commonfabric/pattern-language";
            type State={flag:PerSession<Default<boolean,false>>};
            const toggle=handler<void,State>((_,s)=>{s.flag=!s.flag;});
            export const Editor=pattern((s:PatternState<State>)=>({title:"Editor",[UI]:<button onClick={toggle(s)}>{s.flag?"on":"off"}</button>}));"#
            .replace("Editor",&format!("Editor{n}")).replace("title:",if n==3 {"other:"}else{"title:"}));
        let hash = executable_hash(&child.plan).unwrap();
        plans.push(PlanBytes {
            hash,
            bytes: encode_executable(&child.plan).unwrap(),
        });
        let mut inputs = PlanTable::new();
        for (id, (key, field)) in &child.world.inputs {
            inputs.insert(
                *id,
                FieldUse {
                    relation: key.relation,
                    field: *field,
                },
            );
        }
        policy.children.insert(hash, inputs);
        host.plan.sub_plans.insert(
            SubPlanUseId(100 + n),
            SubPlanUse {
                mode: SubPlanMode::Once,
                site: SiteId([n as u8; 32]),
                target: SubPlanTarget::Plan { hash },
                bindings: Default::default(),
            },
        );
    }
    let installed = plans
        .iter()
        .map(|p| InstalledPlan::install_with_imports(&p.bytes, p.hash, &[]).unwrap())
        .collect::<Vec<_>>();
    let imports = installed.iter().collect::<Vec<_>>();
    let hash = executable_hash(&host.plan).unwrap();
    let view = ViewId(host.lock.views.active[&format!("{}.[UI]", host.root)]);
    plans.push(PlanBytes {
        hash,
        bytes: encode_executable(&host.plan).unwrap(),
    });
    let mut core = BrowserCore::default();
    for (index, n) in [1, 2, 3, 1].into_iter().enumerate() {
        host.set_input(
            "editor",
            Value::Reference(Reference::Pattern {
                use_id: SubPlanUseId(100 + n),
                bindings: Default::default(),
            }),
        );
        let verified = verify_plan_with_imports(&host.plan, &imports).unwrap();
        assert_eq!(verified.hash(), hash);
        let session = host.session();
        let identity = SpaceIdentity::new(&[8; 32]);
        let bindings = Default::default();
        let authority = Default::default();
        let eval = Evaluator::new(
            &verified,
            &host.world,
            &session,
            &identity,
            &bindings,
            &authority,
        );
        let output = eval
            .query(
                host.plan.views[&view].query,
                &[],
                &mut host.labels,
                100000,
                &mut EvalCounters::default(),
            )
            .unwrap();
        let image = [(
            (view, 0),
            views::pack(&eval, session.clearance(), view, &output, &mut host.labels).unwrap(),
        )]
        .into();
        let changes = views::diff(&Default::default(), &image);
        core.first_with_views(
            First {
                request_id: index as u32 + 1,
                sequence: index as u64 + 1,
                policy: policy.clone(),
                session: BrowserSession {
                    id: vec![1],
                    principal: "alice".into(),
                },
                subscription: BrowserSubscription {
                    id: 1,
                    space: vec![1],
                    instance: vec![2; 32],
                    plan: hash,
                    view,
                    params: vec![],
                    window: Default::default(),
                },
                space_position: index as u64 + 1,
                user_position: None,
                rows: vec![],
                plans: plans.clone(),
            },
            vec![],
            vec![],
            changes,
        )
        .unwrap();
        let batch = core.tick_composed(index as f64).unwrap();
        let mounts = batch
            .children
            .iter()
            .filter_map(|c| {
                if let Command::MountSlot { instance, plan, .. } = c {
                    Some((*instance, *plan))
                } else {
                    None
                }
            })
            .collect::<Vec<_>>();
        if n == 3 {
            assert!(mounts.is_empty());
            // Both views show the text. The title is a value, and one that is
            // not available shows nothing.
            let failed = text("This page does not exist, or you cannot open it.");
            let texts = batch.children.iter().filter_map(|c| match c {
                Command::Minimum { text, .. } => text.as_ref(),
                _ => None,
            });
            assert_eq!(texts.filter(|text| *text.value == failed).count(), 2);
            let titles = batch.children.iter().filter(|c| {
                matches!(c, Command::Minimum { text: Some(title), .. }
                    if (1..5).any(|n| *title.value == text(&format!("Editor{n}"))))
            });
            assert_eq!(titles.count(), 0);
            continue;
        }
        assert_eq!(mounts.len(), 2);
        let expected = text(&format!("Editor{n}"));
        assert!(batch.children.iter().any(
            |c| matches!(c, Command::Minimum { text:Some(title), .. } if *title.value==expected)
        ));
        assert!(mounts.iter().all(|m| m.1 == plans[n as usize - 1].hash));
        let texts = batch
            .children
            .iter()
            .filter_map(|c| {
                if let Command::Render(render::Change::SetHole { value, .. }) = c {
                    Some((*value.value).clone())
                } else {
                    None
                }
            })
            .collect::<Vec<_>>();
        assert_eq!(
            texts,
            [text(if index == 3 { "on" } else { "off" }), text("off")]
        );
        if index == 0 {
            let result = core
                .submit(
                    Gesture {
                        instance: InstanceRef::Explicit(mounts[0].0),
                        binding: 0,
                        event_type: "click".into(),
                        handles: Default::default(),
                        payload: Default::default(),
                    },
                    0.,
                )
                .unwrap();
            assert!(result.event.is_none());
        }
    }
}

#[test]
fn t_view_20_the_browser_repaints_a_page_and_its_child_at_the_end_of_the_day() {
    use commonfabric_core_exec::{
        client::{BrowserBatch, BrowserCore, BrowserPolicy},
        render::{Change, Command},
    };
    let page = r#"import {pattern,UI,type PatternState} from "@commonfabric/pattern-language";
        import {Day} from "./day.tsx";
        export const Page=pattern((_:PatternState<{}>,{utcDay})=>({[UI]:<p><i>{utcDay}</i><Day/></p>}));"#;
    let day = r#"import {pattern,UI,type PatternState} from "@commonfabric/pattern-language";
        export const Day=pattern((_:PatternState<{}>,{utcDay})=>({[UI]:<b>{utcDay}</b>}));"#;
    let host = Survey::compile(CompileRequest {
        entry: "entry.tsx".into(),
        modules: [
            ("entry.tsx".into(), page.into()),
            ("day.tsx".into(), day.into()),
        ]
        .into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    });
    let child = &host.library[0].0;
    let mut policy = BrowserPolicy::default();
    policy
        .children
        .insert(child.verified().hash(), Default::default());
    let plans = [&host.plan, child.verified().executable()];
    let mut core = BrowserCore::default();
    core.first(First {
        request_id: 1,
        sequence: 1,
        policy,
        session: BrowserSession {
            id: vec![1],
            principal: "alice".into(),
        },
        subscription: BrowserSubscription {
            id: 1,
            space: vec![1],
            instance: vec![2; 32],
            plan: executable_hash(&host.plan).unwrap(),
            view: ViewId(host.lock.views.active[&format!("{}.[UI]", host.root)]),
            params: vec![],
            window: Default::default(),
        },
        space_position: 1,
        user_position: None,
        rows: vec![],
        plans: plans
            .map(|plan| PlanBytes {
                hash: executable_hash(plan).unwrap(),
                bytes: encode_executable(plan).unwrap(),
            })
            .into(),
    })
    .unwrap();
    // The page's values come before those of its child.
    let shown = |batch: BrowserBatch| {
        let children = batch.children.iter().filter_map(|command| match command {
            Command::Render(change) => Some(change),
            _ => None,
        });
        batch
            .roots
            .changes
            .iter()
            .chain(children)
            .filter_map(|change| match change {
                Change::SetHole { value, .. } => Some((*value.value).clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let day = |n: f64| vec![number(n); 2];
    assert_eq!(shown(core.tick_composed(0.).unwrap()), day(0.));
    // The host wakes the browser at the time that it returns.
    assert_eq!(core.next_deadline(0.), Some(86400));
    let next_day = 86_400_000.;
    assert_eq!(shown(core.tick_composed(next_day).unwrap()), day(1.));
    assert_eq!(core.next_deadline(next_day), Some(2 * 86400));
}

#[test]
fn t_label_38_neither_writer_can_commit_without_a_reviewed_event() {
    let mut room = Survey::source(
        r#"import {pattern,handler,UI,type PatternState,type TrustedActionWrite,type WritePolicyAnyOf} from "@commonfabric/pattern-language";
        type Note={text:string};
        type State={notes:WritePolicyAnyOf<Note[],[TrustedActionWrite<unknown,typeof addNote,"AddNote","Room">,TrustedActionWrite<unknown,typeof other,"Other","Room">]>};
        const addNote=handler<void,State>((_,s)=>{s.notes.push({text:"one"});});
        const other=handler<void,State>((_,s)=>{s.notes.push({text:"two"});});
        export const Room=pattern((s:PatternState<State>)=>({[UI]:<div>
            <button data-ui-pattern="Room" data-ui-event-integrity="Room" data-ui-action="AddNote" onClick={addNote(s)}>One</button><button data-ui-pattern="Room" data-ui-event-integrity="Room" data-ui-action="Other" onClick={other(s)}>Two</button>
        </div>}));"#,
    );
    let count = room.world.rows.len();
    for name in ["addNote", "other"] {
        assert!(matches!(
            room.invoke(name, room.record(vec![]), room.labels.public()),
            Err(RunFault::WriteRefused(_))
        ));
        assert_eq!(room.world.rows.len(), count);
    }
}

/// Who may read a text that an event holds.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Readers {
    Everyone,
    /// Only Carol, by the label of the event that holds the text.
    CarolByEvent,
    /// Only Carol, by the text's own label.
    Carol,
}

/// Returns the texts that the events of a rule hold, each with its authors and
/// with who may read it. `form` writes the text to send as
/// `<<text>>`. Alice wrote the first task's text, Bob the second one's, and
/// Carol what the conditions read, which is private to Carol.
fn sent_texts(helper: &str, form: &str) -> BTreeSet<(String, String, Readers)> {
    use commonfabric_core_exec::issues::Candidates;
    let form = form
        .replace("<<", "once(send,{text:")
        .replace(">>", "}).pending");
    let mut app = Survey::source(&format!(
        r#"import {{pattern,once,handler,type PatternState}} from "@commonfabric/pattern-language";
interface Task {{ text:string; note?:string; kind:"a"|"b"; ready:boolean }}
interface State {{ tasks:Task[]; log:{{text:string}}[] }}
const keep=handler<{{text:string}},State>(({{text}},s)=>{{s.log.push({{text}});}});
{helper}
export const Work=pattern((s:PatternState<State>)=>{{
 const send=keep(s);
 return {{send,out:{form}}};
}});"#
    ));
    let (&id, rule) = app.plan.rules.iter().next().unwrap();
    let query = rule.query;
    let candidates = Candidates::new(id);
    app.world.issues = Some(candidates.clone());
    app.viewer = "carol";
    let private = vec![vec![Atom::User("carol".into())]];
    for (row, body, author) in [(1, "go", "alice"), (2, "stop", "bob")] {
        let fields = [
            ("text", text(body), author),
            ("kind", Value::Enum(0), "carol"),
            ("ready", Value::Bool(true), "carol"),
        ]
        .map(|(name, value, author)| {
            let label = Label {
                integrity: vec![IntegrityAtom::AuthoredBy {
                    sender: author.into(),
                    message_id: None,
                }],
                confidentiality: match author {
                    "carol" => private.clone(),
                    _ => vec![],
                },
            };
            (name, Datum::new(value, app.labels.intern(label).unwrap()))
        });
        app.supply("tasks", row, &fields);
    }
    app.query(query);
    let events = candidates.events.take();
    let mut pending: Vec<_> = events.values().map(|(_, event)| (event, false)).collect();
    let mut found = BTreeSet::new();
    while let Some((datum, private_outside)) = pending.pop() {
        let label = app.labels.resolve(&datum.label).unwrap();
        let own = label.confidentiality() == private;
        if let Value::Text(body) = &*datum.value {
            let readers = match (own, private_outside) {
                (true, _) => Readers::Carol,
                (false, true) => Readers::CarolByEvent,
                (false, false) => Readers::Everyone,
            };
            let authors: Vec<_> = label
                .integrity()
                .iter()
                .filter_map(|atom| match atom {
                    IntegrityAtom::AuthoredBy { sender, .. } => Some(sender.as_str()),
                    _ => None,
                })
                .collect();
            found.insert((
                String::from_utf16(&body.to_utf16()).unwrap(),
                authors.join(","),
                readers,
            ));
        }
        let inner = match &*datum.value {
            Value::Record(fields) => fields.values().collect::<Vec<_>>(),
            Value::Array(items) => items.iter().collect(),
            Value::Some(inner) | Value::Union { payload: inner, .. } => vec![inner],
            _ => vec![],
        };
        pending.extend(
            inner
                .into_iter()
                .map(|datum| (datum, own || private_outside)),
        );
    }
    found
}

#[test]
fn a_text_that_a_rule_passes_on_keeps_its_author() {
    let (first, last) = (("go", "alice"), ("stop", "bob"));
    let both = [first, last];
    let (first, last, both) = (&[first][..], &[last][..], &both[..]);
    use Readers::{Carol, Everyone};
    let texts = "const texts=(ts:Task[])=>ts.map(t=>t.text);";
    let mut wrong = vec![];
    for (helper, form, expected, readers) in [
        ("", "s.tasks.map(t=><<t.text>>)", both, Everyone),
        ("", "<<s.tasks.at(0)?.text??'none'>>", first, Everyone),
        (
            "",
            "<<s.tasks.at(s.tasks.filter(t=>t.ready).length-1)?.text??'none'>>",
            last,
            Carol,
        ),
        (
            "",
            "<<s.tasks.map(t=>t.text).at(0)??'none'>>",
            first,
            Everyone,
        ),
        (texts, "<<texts(s.tasks).at(0)??'none'>>", first, Everyone),
        (texts, "<<texts(s.tasks).at(-1)??'none'>>", last, Everyone),
        (
            texts,
            "<<texts(s.tasks).at(s.tasks.filter(t=>t.ready).length-1)??'none'>>",
            last,
            Carol,
        ),
        (
            texts,
            "<<['none'].concat(texts(s.tasks)).at(1)??'none'>>",
            first,
            Everyone,
        ),
        (
            texts,
            "<<['none'].concat(texts(s.tasks).at(1)??'none').at(1)??'none'>>",
            last,
            Everyone,
        ),
        (
            texts,
            "<<['none'].with(0,texts(s.tasks).at(0)??'none').at(0)??'none'>>",
            first,
            Everyone,
        ),
        (
            texts,
            "<<texts(s.tasks).toSpliced(0,1,'none').at(1)??'none'>>",
            last,
            Everyone,
        ),
        (
            texts,
            "<<texts(s.tasks).toSorted().at(-1)??'none'>>",
            last,
            Everyone,
        ),
        ("", "s.tasks.map(t=><<t.ready?t.text:'none'>>)", both, Carol),
        (
            "",
            "s.tasks.map(t=><<!t.ready?'none':t.text>>)",
            both,
            Carol,
        ),
        ("", "s.tasks.map(t=><<t.note??t.text>>)", both, Everyone),
        ("", "s.tasks.map(t=><<t.note||t.text>>)", both, Everyone),
        ("", "s.tasks.map(t=><<t.text&&t.text>>)", both, Everyone),
        (
            "",
            "s.tasks.filter(t=>t.ready).map(t=><<t.text>>)",
            both,
            Carol,
        ),
        (
            "",
            "<<s.tasks.find(t=>t.ready)?.text??'none'>>",
            first,
            Carol,
        ),
        (
            "",
            "<<s.tasks.reduce((a,t)=>t.ready?t.text:a,'none')>>",
            last,
            Carol,
        ),
        (
            "const pick=(t:Task)=>t.text;",
            "s.tasks.map(t=><<pick(t)>>)",
            both,
            Everyone,
        ),
        (
            "const pick=(t:Task)=>{if(t.kind==='a')return t.text;return 'none';};",
            "s.tasks.map(t=><<pick(t)>>)",
            both,
            Carol,
        ),
        (
            "const pick=(ts:Task[])=>{let last='none';for(const t of ts){if(t.ready)last=t.text;}return last;};",
            "<<pick(s.tasks)>>",
            last,
            Carol,
        ),
        (
            "const pick=(ts:Task[])=>{for(const t of ts){if(t.ready)return t.text;}return 'none';};",
            "<<pick(s.tasks)>>",
            first,
            Carol,
        ),
        (
            "const pick=(ts:Task[])=>{const m=new Map<string,string>();for(const t of ts)m.set(t.text,t.text);return m.get('go')??'none';};",
            "<<pick(s.tasks)>>",
            first,
            Everyone,
        ),
        (
            "const pick=(ts:Task[])=>{const m=new Map<string,string>();for(const t of ts)m.set(t.text,t.text);const n=ts.filter(t=>t.ready).length;return m.get(n>1?'stop':'go')??'none';};",
            "<<pick(s.tasks)>>",
            last,
            Carol,
        ),
    ] {
        let mut found = sent_texts(helper, form);
        found.retain(|(_, authors, _)| !authors.is_empty());
        let expected = expected.iter();
        let expected = expected.map(|&(text, author)| (text.into(), author.into(), readers));
        let expected: BTreeSet<_> = expected.collect();
        if found != expected {
            wrong.push(format!("{helper} {form}: {found:?}, not {expected:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_text_that_a_rule_composes_has_no_author() {
    use Readers::{Carol, Everyone};
    for (form, expected, readers) in [
        ("s.tasks.map(t=><<t.text+'!'>>)", "go!", Everyone),
        ("s.tasks.map(t=><<`${t.text} on`>>)", "go on", Everyone),
        ("s.tasks.map(t=><<t.text.toUpperCase()>>)", "GO", Everyone),
        // Carol decided it and did not write it.
        ("s.tasks.map(t=><<t.ready?'yes':'no'>>)", "yes", Carol),
    ] {
        let found = sent_texts("", form);
        assert!(
            found.contains(&(expected.into(), String::new(), readers)),
            "{form} {found:?}"
        );
        assert!(
            found.iter().all(|(_, authors, _)| authors.is_empty()),
            "{form} {found:?}"
        );
    }
}

#[test]
fn guarded_agent_preserves_only_unchanged_authored_prompt_parts() {
    use commonfabric_core_exec::issues::Candidates;
    let mut app = Survey::source(
        r#"import {pattern,agent,type PatternState} from "@commonfabric/pattern-language";
interface State { tasks:{text:string;ready:boolean}[] }
export const Work=pattern((s:PatternState<State>)=>({
 runs:s.tasks.map(task=>{
  const saved=task.text;
  const run=agent<string>(task.ready?{prompt:[saved,task.text,task.text+"!"]}:undefined);
  return run.pending;
 })
}));"#,
    );
    let (&id, rule) = app.plan.rules.iter().next().unwrap();
    let query = rule.query;
    let candidates = Candidates::new(id);
    app.world.issues = Some(candidates.clone());
    for (i, writer) in ["alice", "bob"].into_iter().enumerate() {
        let authored = IntegrityAtom::AuthoredBy {
            sender: writer.into(),
            message_id: None,
        };
        let value = app
            .labels
            .intern(Label {
                integrity: vec![authored],
                ..Default::default()
            })
            .unwrap();
        let ready = app
            .labels
            .intern(Label {
                integrity: vec![IntegrityAtom::AuthoredBy {
                    sender: "alice".into(),
                    message_id: None,
                }],
                ..Default::default()
            })
            .unwrap();
        app.supply(
            "tasks",
            1 + i as u8,
            &[
                ("text", Datum::new(text("go"), value)),
                ("ready", Datum::new(Value::Bool(true), ready)),
            ],
        );
    }
    app.query(query);
    let events = candidates.events.take();
    assert_eq!(events.len(), 2);
    for (_, (owner, event)) in events {
        let Value::Record(fields) = &*event.value else {
            panic!()
        };
        let Value::Array(parts) = &*fields[&0].value else {
            panic!()
        };
        let writer = if owner.unwrap().as_bytes()[0] == 1 {
            "alice"
        } else {
            "bob"
        };
        for part in &parts[..2] {
            assert!(
                app.labels
                    .resolve(&part.label)
                    .unwrap()
                    .integrity()
                    .iter()
                    .any(|a| matches!(a,IntegrityAtom::AuthoredBy{sender,..} if sender==writer)),
                "{writer} {part:?}"
            );
        }
        assert!(
            app.labels
                .resolve(&parts[2].label)
                .unwrap()
                .integrity()
                .is_empty()
        );
    }
}
