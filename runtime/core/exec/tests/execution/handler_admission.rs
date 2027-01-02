//! Exercise the compiler's write sites against verified handlers under
//! different live labels and control paths.

use super::*;
use Expected::*;
use commonfabric_core_compiler::{
    Diagnostic, PlanLock, Severity,
    flow::{Decision, Verdict},
};
use commonfabric_core_exec::runtime::{self, RunFault, Staged};
use commonfabric_core_ir::identity::Id;
use commonfabric_core_verify::{InstalledPlan, PlanRejection};

struct Handler {
    root: String,
    lock: PlanLock,
    flows: Vec<Verdict>,
    diagnostics: Vec<Diagnostic>,
    installed: InstalledPlan,
}

#[derive(Clone, Copy, Debug)]
enum Expected {
    PublicWrites(usize),
    ReturnAfterRead,
    WriteRefused,
    Throw,
    Computation,
}

#[derive(Clone, Copy, Debug)]
enum Observation {
    State { gate: bool, secret: f64 },
    Event,
}

const CLOSED: Observation = Observation::State {
    gate: false,
    secret: 0.,
};
const OPEN_ZERO: Observation = Observation::State {
    gate: true,
    secret: 0.,
};
const OPEN_ONE: Observation = Observation::State {
    gate: true,
    secret: 1.,
};

impl Handler {
    fn new(declaration: &str) -> Self {
        let source = r#"import { handler, pattern, type PatternState, type MaxConfidentiality, type Confidential }
  from "@commonfabric/pattern-language";
type Team = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: "alice" }];
DECLARATION
export const App = pattern((s: PatternState<State>) => ({ run: run(s) }));"#;
        let compiled = compile_pattern(&source.replace("DECLARATION", declaration));
        let installed =
            InstalledPlan::install(&compiled.plan_bytes, PlanHash(compiled.plan_hash)).unwrap();
        Self {
            root: compiled.root,
            lock: compiled.updated_lock,
            flows: compiled.flows,
            diagnostics: compiled.diagnostics,
            installed,
        }
    }

    fn guarded(body: &str) -> Self {
        Self::guarded_by("MaxConfidentiality", body)
    }

    fn guarded_by(policy: &str, body: &str) -> Self {
        let declaration = r#"
type State = { secret: POLICY<number, Team>; visible: number; gate: boolean };
function lookup(s: State): number { return s.secret; }
function read(s: State): number { return lookup(s); }
function save(s: State, value: number): void { s.visible = value; }
const run = handler<void, State>((_, s) => { BODY });"#;
        Self::new(&declaration.replace("POLICY", policy).replace("BODY", body))
    }

    /// Installs the plan as another compiler could write it, with `claim` in
    /// place of each statement about what a write depends on.
    fn claimed(&self, claim: &LabelExpr) -> Result<InstalledPlan, PlanRejection> {
        let mut plan = self.installed.verified().executable().clone();
        for (target, label) in &mut plan.labels {
            if matches!(
                target,
                LabelTarget::SinkValue { .. } | LabelTarget::SinkBranch { .. }
            ) {
                label.clone_from(claim);
            }
        }
        let hash = executable_hash(&plan).unwrap();
        InstalledPlan::from_executable(plan, hash)
    }

    #[track_caller]
    fn check_mixed(&self, closed: Expected, zero: Expected, one: Expected) {
        assert_eq!(self.diagnostics[0].rule, "D18");
        assert_eq!(self.diagnostics[0].severity, Severity::Notice);
        assert_eq!(self.flows[0].decision, Decision::DecidedAtRunTime);
        self.check(CLOSED, true, closed);
        self.check(OPEN_ZERO, true, zero);
        self.check(OPEN_ONE, true, one);
    }

    /// Runs the event twice, which must give the same, and returns its changes.
    #[track_caller]
    fn check(&self, input: Observation, private: bool, expected: Expected) -> Vec<Staged> {
        let verified = self.installed.verified();
        let plan = verified.executable();
        let (&handler, def) = plan.handlers.iter().next().unwrap();
        let relation = *plan.relations.keys().next().unwrap();
        let row = RowKey {
            relation,
            id: Id::from_bytes([11; 32]),
        };
        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let viewer = session(&labels, "alice", 0);
        let actual = if private {
            labels
                .intern(Label {
                    confidentiality: vec![vec![Atom::User("alice".into())]],
                    ..Default::default()
                })
                .unwrap()
        } else {
            public.clone()
        };
        let mut world = World::default();
        commonfabric_core_exec::cfc::resolve(
            plan,
            &Default::default(),
            &Default::default(),
            &mut labels,
            &mut world,
        )
        .unwrap();
        let lock = &self.lock;
        let mut fields = BTreeMap::new();
        for (name, &id) in &lock.fields[&relation.0].active {
            let field = FieldId(id);
            let (value, label) = match (name.as_str(), input) {
                ("gate", Observation::State { gate, .. }) => (Value::Bool(gate), public.clone()),
                ("secret", Observation::State { secret, .. }) => {
                    (Value::Number(Number::new(secret)), actual.clone())
                }
                ("reply", _) => (Value::Text("old".into()), public.clone()),
                ("visible" | "target", _) => (Value::Number(Number::new(0.)), public.clone()),
                ("list", _) => (Value::Array(Default::default()), public.clone()),
                _ => panic!("unexpected field {name} in {input:?}"),
            };
            fields.insert(field, Datum::new(value, label));
            for prefix in ["state", "input"] {
                let key = format!("{prefix}:{}.{name}", self.root);
                world
                    .inputs
                    .insert(InputId(lock.exports.active[&key]), (row.clone(), field));
            }
        }
        world.rows.insert(
            row,
            Row {
                existence: public.clone(),
                fields,
            },
        );
        let identity = SpaceIdentity::new(&[2; 32]);
        let bindings = Default::default();
        let authority = Default::default();
        let evaluator =
            Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &authority);
        let mut event = BTreeMap::new();
        if matches!(input, Observation::Event) {
            event.insert(
                0,
                Datum::new(Value::Number(Number::new(7.)), actual.clone()),
            );
        }
        let mut args = vec![Datum::new(Value::Record(event), public.clone())];
        for id in def.state.values() {
            args.push(evaluator.input(*id, &mut labels).unwrap());
        }
        let run = evaluator
            .trace_handler(handler, args.clone(), 1, &mut labels, 65_536)
            .unwrap();
        use commonfabric_core_store::schema::outcome::{Disposition, ReasonClass};
        let invoke = |name: &str, labels: &mut LabelDictionary| {
            let display = session(labels, name, 0);
            evaluator.invoke(
                handler,
                args.clone(),
                1,
                labels,
                65_536,
                display.clearance(),
            )
        };
        match expected {
            Throw | Computation => {
                assert!(
                    matches!(invoke("alice", &mut labels), Err(Disposition::Refused { reason })
                    if reason.class() == ReasonClass::Handler)
                );
                if private {
                    assert!(matches!(
                        invoke("bob", &mut labels),
                        Err(Disposition::Undisclosed)
                    ));
                }
            }
            WriteRefused => assert!(
                matches!(invoke("alice", &mut labels), Err(Disposition::Refused { reason })
                if reason.class() == ReasonClass::Label)
            ),
            _ => {}
        }
        let admitted = evaluator.run_handler(handler, args, 1, &mut labels, 65_536);
        assert_eq!(
            run.branch_label,
            if matches!(expected, PublicWrites(_)) {
                public
            } else {
                actual
            },
            "{input:?} {expected:?}"
        );
        match expected {
            PublicWrites(_) | ReturnAfterRead => {
                assert_eq!(admitted.unwrap(), run, "{input:?}");
                let count = if let PublicWrites(n) = expected { n } else { 0 };
                assert_eq!(run.changes.len(), count, "{input:?}");
            }
            Computation => {
                assert_eq!(admitted, Err(Refusal::Handler));
                assert!(run.changes.is_empty());
            }
            Throw => {
                assert_eq!(admitted, Err(Refusal::Handler), "{input:?}");
                assert_eq!(
                    run.result.unwrap_err().fault,
                    RunFault::FailedAssertion("stop".into())
                );
                assert!(run.changes.is_empty());
            }
            WriteRefused => {
                assert!(
                    matches!(admitted, Err(Refusal::Observed(reason))
                    if reason.class() == ReasonClass::Label),
                    "{input:?}"
                );
                let first = &self.flows[0];
                let site = InstructionSite {
                    function: FunctionId(first.function),
                    block_path: first.block_path.clone(),
                    instruction: first.instruction,
                };
                assert_eq!(
                    run.result.unwrap_err().fault,
                    RunFault::WriteRefused(site),
                    "{input:?}"
                );
            }
        }
        run.changes
    }
}

#[test]
fn a_mixed_notice_preserves_live_admission_on_all_three_paths() {
    let guarded = |body| Handler::guarded_by("Confidential", body);
    let write = PublicWrites(1);
    guarded("if (s.gate) { if (read(s) > 0) return; } s.visible = 1;").check_mixed(
        write,
        WriteRefused,
        ReturnAfterRead,
    );
    guarded("if (s.gate) { if (read(s) > 0) return; } save(s, 1);").check_mixed(
        write,
        WriteRefused,
        ReturnAfterRead,
    );
    guarded("const b = s.gate && s.secret > 0; s.visible = 1;").check_mixed(
        write,
        WriteRefused,
        WriteRefused,
    );
    guarded("if (s.gate) { if (s.secret > 0) throw new Error('stop'); } s.visible = 1;")
        .check_mixed(write, WriteRefused, Throw);
    guarded("s.visible = s.gate ? 1 : (s.secret > 0 ? 2 : 3);").check_mixed(
        WriteRefused,
        write,
        write,
    );
    guarded("let n = 0; if (s.gate) { n = s.secret; } s.visible = n;").check_mixed(
        write,
        WriteRefused,
        WriteRefused,
    );
}

/// The number of the elements may be stored where the element may not
/// (LABEL-117). The array as a whole has the label of every element.
#[test]
fn a_handler_stores_the_length_of_an_array_with_a_private_element() {
    let declaration = r#"
type State = { visible: number; list: number[] };
const run = handler<{ n: number }, State>(({ n }, s) => { const own: number[] = []; BODY });"#;
    for (body, stored) in [
        ("own.push(n); s.visible = own.length;", true),
        ("own.push(1, n); s.visible = own[0] ?? 0;", true),
        ("own.push(1); s.list = own;", true),
        ("if (n === 0) own.push(1); s.visible = own.length;", false),
        ("own.push(1, n); s.visible = own[1] ?? 0;", false),
        ("own.push(n); s.visible = Math.max(...own);", false),
        ("own.push(n); s.list = own;", false),
        (
            "const held = { own }; own.push(n); s.list = held.own;",
            false,
        ),
    ] {
        eprintln!("{body}");
        let handler = Handler::new(&declaration.replace("BODY", body));
        handler.check(Observation::Event, false, PublicWrites(1));
        let private = if stored {
            PublicWrites(1)
        } else {
            WriteRefused
        };
        handler.check(Observation::Event, true, private);
    }
}

/// Runs the only handler of a module in both interpreters, with the fields
/// `event`. The handler makes an instance of the module's other pattern.
fn creates(
    source: &str,
    event: Value,
    labels: &mut LabelDictionary,
) -> (commonfabric_core_exec::runtime::Run, oracle::Run) {
    let compiled = compile_pattern(source);
    let [child] = compiled.links.as_slice() else {
        panic!("expected one other pattern")
    };
    let child = InstalledPlan::install(&child.plan_bytes, PlanHash(child.plan_hash)).unwrap();
    let hash = PlanHash(compiled.plan_hash);
    let installed =
        InstalledPlan::install_with_imports(&compiled.plan_bytes, hash, &[&child]).unwrap();
    let verified = installed.verified();
    let plan = verified.executable();
    let (&handler, definition) = plan.handlers.iter().next().unwrap();
    let mut world = World::default();
    commonfabric_core_exec::cfc::resolve(
        plan,
        &Default::default(),
        &Default::default(),
        labels,
        &mut world,
    )
    .unwrap();
    // An application through a pattern reference has a site of its own.
    let mut reference = oracle_world(&world);
    let allocate = std::rc::Rc::new(|_, _| Some(Id::from_bytes([93; 32])));
    world.new_space = Some(allocate.clone());
    reference.new_space = Some(allocate);
    for &site in plan.sub_plans.keys() {
        let ceiling = labels.public();
        world.destinations.insert(
            Destination::Instance(site),
            WritePolicy {
                ceiling: ceiling.clone(),
                integrity: None,
            },
        );
        reference.destinations.insert(
            oracle::Destination::Instance(site),
            oracle::WritePolicy {
                ceiling,
                integrity: None,
            },
        );
    }
    let viewer = session(labels, "alice", 0);
    let identity = SpaceIdentity::new(&[2; 32]);
    let (bindings, authority) = Default::default();
    let evaluator = Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &authority);
    let mut args = vec![Datum::new(event, labels.public())];
    for id in definition.state.values() {
        args.push(evaluator.input(*id, labels).unwrap());
    }

    let environment = Environment {
        delegate: None,
        origin: Default::default(),
        world: &reference,
        clearance: viewer.clearance(),
        reader: None,
        library: &BTreeMap::new(),
        identity: &identity,
        ingress: 1,
    };
    let inputs = args.iter().map(oracle_value).collect();
    let expected =
        oracle::interpret_handler(plan, handler, inputs, &environment, labels, 65_536).unwrap();
    let run = evaluator
        .trace_handler(handler, args, 1, labels, 65_536)
        .unwrap();
    assert_eq!(run.fuel_used, expected.fuel_used);
    (run, expected)
}

#[test]
fn create_space_returns_the_host_address_in_both_interpreters() {
    let source = r#"
import { createSpace, type Default, handler, type InstanceRef, pattern, type PatternState }
  from "@commonfabric/pattern-language";
type State = { count: Default<number, 0> };
export const Room = pattern((s: PatternState<State>) => ({ count: s.count }));
const add = handler<{}, State>((_, _s) => {
  const room: InstanceRef<{ count: number }> = createSpace(Room);
});
export default pattern((s: PatternState<State>) => ({ add: add(s) }));"#;
    let (run, expected) = creates(
        source,
        Value::Record(Default::default()),
        &mut LabelDictionary::new(),
    );
    run.result.unwrap();
    expected.result.unwrap();
    let runtime::Change::CreateInstance { instance, .. } = &run.changes[0].change else {
        panic!("Expected a space creation");
    };
    assert_eq!(instance.instance(), Some(Id::from_bytes([93; 32])));
    let oracle::Change::CreateInstance {
        instance: other, ..
    } = &expected.changes[0].change
    else {
        panic!("Expected a space creation");
    };
    assert_eq!(
        &*other.value,
        &oracle::Value::Reference(oracle::Reference::Handle(Id::from_bytes([93; 32])))
    );
    assert_eq!(instance.label, other.label);
}

fn private_label(labels: &mut LabelDictionary) -> commonfabric_core_kernel::TimedLabel {
    labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("alice".into())]],
            ..Default::default()
        })
        .unwrap()
}

/// A pattern reference carries the labels of its bound arguments even
/// after the handler removes a private item from one of them (DATA-76).
#[test]
fn a_pattern_reference_keeps_the_label_of_a_list_at_binding() {
    let source = r#"
import { type Default, handler, type InstanceRef, pattern, type PatternRef, type PatternState, UI }
  from "@commonfabric/pattern-language";
type Info = { grid: string[][] };
export const Card = pattern((s: PatternState<{ info: Info }>) => ({
  count: s.info.grid.length,
  [UI]: <p>{s.info.grid.length}</p>,
}));
type CardRef = InstanceRef<{ count: number }>;
type State = { made: Default<number, 0> };
const add = handler<{ text: string }, State>(({ text }, _s) => {
  const list = [text];
  const held: { maker: PatternRef<{}, { count: number }> } = {
    maker: Card.bind({ info: { grid: [list] } }),
  };
  list.pop();
  const card: CardRef = held.maker({});
});
export default pattern((s: PatternState<State>) => ({ add: add(s), made: s.made }));
"#;
    let mut labels = LabelDictionary::new();
    let public = Datum::new(Value::Text("hello".into()), labels.public());
    let (run, expected) = creates(source, Value::Record([(0, public)].into()), &mut labels);
    run.result.unwrap();
    expected.result.unwrap();
    assert_eq!(run.changes.len(), 1);
    assert_eq!(expected.changes.len(), 1);
    assert!(matches!(
        run.changes[0].change,
        runtime::Change::CreateInstance { .. }
    ));
    assert!(matches!(
        expected.changes[0].change,
        oracle::Change::CreateInstance { .. }
    ));

    let text = Datum::new(Value::Text("secret".into()), private_label(&mut labels));
    let event = Value::Record([(0, text)].into());
    let (run, expected) = creates(source, event, &mut labels);
    assert!(matches!(
        run.result.unwrap_err().fault,
        RunFault::WriteRefused(_)
    ));
    assert!(matches!(
        expected.result.unwrap_err().fault,
        oracle::RunFault::WriteRefused(_)
    ));
}

/// An array can change after it went into the record that is the argument. The
/// new instance gets what it holds then, and with it the label (LABEL-117).
#[test]
fn a_new_instance_has_the_labels_of_what_its_arguments_hold_by_then() {
    for (body, public) in [
        ("const info = { grid: [[text]] };", false),
        ("const info = { grid }; grid.push([text]);", false),
        ("const info = { grid }; grid.unshift([text]);", false),
        ("const info = { grid }; grid.splice(0, 1, [text]);", false),
        ("const info = { grid }; grid.fill([text]);", false),
        ("const info = { grid }; grid[0] = [text];", false),
        ("const info = { grid }; info.grid.push([text]);", false),
        ("const info = { grid }; row.push(text);", false),
        (
            "const info = { grid }; const all = { row }; all.row.push(text);",
            false,
        ),
        (
            r#"const all = new Map<string, string[][]>([["a", grid]]);
               const kept = all.get("a"); const info = { grid };
               if (kept) kept.push([text]);"#,
            false,
        ),
        (
            "const info = Object.assign({ grid }, { grid: [[text]] });",
            false,
        ),
        ("grid.push([text]); const info = { grid };", false),
        (
            "const info = { grid: grid.slice() }; grid.push([text]);",
            true,
        ),
        (
            "grid.push([text]); const info = { grid }; grid.pop();",
            true,
        ),
    ] {
        let source = r#"
import { type Default, handler, type InstanceRef, pattern, type PatternState, UI }
  from "@commonfabric/pattern-language";
type Info = { grid: string[][] };
export const Card = pattern((s: PatternState<{ info: Info }>) => ({
  count: s.info.grid.length,
  [UI]: <p>{s.info.grid.length}</p>,
}));
type CardRef = InstanceRef<{ count: number }>;
type State = { made: Default<number, 0> };
const add = handler<{ text: string }, State>(({ text }, _s) => {
  const row: string[] = [];
  const grid: string[][] = [row];
  BODY
  const card: CardRef = Card({ info });
});
export default pattern((s: PatternState<State>) => ({ add: add(s), made: s.made }));
"#;
        let mut labels = LabelDictionary::new();
        let text = Datum::new(Value::Text("secret".into()), private_label(&mut labels));
        let event = Value::Record([(0, text)].into());
        let (run, expected) = creates(&source.replace("BODY", body), event, &mut labels);

        if !public {
            let fault = run.result.unwrap_err().fault;
            assert!(matches!(fault, RunFault::WriteRefused(_)), "{body}");
            let fault = expected.result.unwrap_err().fault;
            let refused = matches!(fault, oracle::RunFault::WriteRefused(_));
            assert!(refused, "{body}");
            continue;
        }
        run.result.expect(body);
        expected.result.expect(body);

        // The host takes a creation only if these labels are public.
        let [staged] = run.changes.as_slice() else {
            panic!("expected one change: {body}")
        };
        let commonfabric_core_exec::runtime::Change::CreateInstance { target, instance } =
            &staged.change
        else {
            panic!("expected a creation: {body}")
        };
        let whole = target.joined_label(&mut labels).unwrap();
        for label in [&staged.label, &whole, &instance.label] {
            assert!(labels.is_public(label), "{body}");
        }
        let [staged] = expected.changes.as_slice() else {
            panic!("expected one change: {body}")
        };
        let oracle::Change::CreateInstance { target, instance } = &staged.change else {
            panic!("expected a creation: {body}")
        };
        for label in [&staged.label, &target.label, &instance.label] {
            assert!(labels.is_public(label), "{body}");
        }
    }
}

/// The argument fits by itself, and the instance that holds it has one level
/// more.
#[test]
fn a_new_instance_counts_toward_the_depth_of_its_arguments() {
    // `a31` has 32 levels, and one more if `list` has a text.
    let nested = (1..32).fold("const a0 = list;".to_string(), |all, i| {
        format!("{all} const a{i} = [a{}];", i - 1)
    });
    let source = format!(
        r#"
import {{ type Default, handler, type InstanceRef, pattern, type PatternState, UI }}
  from "@commonfabric/pattern-language";
export const Card = pattern((s: PatternState<{{ info: string{} }}>) => ({{
  count: s.info.length,
  [UI]: <p>{{s.info.length}}</p>,
}}));
type CardRef = InstanceRef<{{ count: number }}>;
type State = {{ made: Default<number, 0> }};
const add = handler<{{ list: string[] }}, State>(({{ list }}, _s) => {{
  {nested}
  const card: CardRef = Card({{ info: a31 }});
}});
export default pattern((s: PatternState<State>) => ({{ add: add(s), made: s.made }}));
"#,
        "[]".repeat(32)
    );
    for fits in [true, false] {
        let mut labels = LabelDictionary::new();
        let text = Datum::new(Value::Text("t".into()), labels.public());
        let secret = private_label(&mut labels);
        let texts = if fits { vec![] } else { vec![text] };
        let list = Datum::new(Value::Array(texts), secret.clone());
        let event = Value::Record([(0, list)].into());
        let (run, expected) = creates(&source, event, &mut labels);
        let (found, expected) = (run.result.unwrap_err(), expected.result.unwrap_err());
        if fits {
            // The list is private, and that alone keeps it out.
            assert!(matches!(found.fault, RunFault::WriteRefused(_)));
            let refused = matches!(expected.fault, oracle::RunFault::WriteRefused(_));
            assert!(refused);
        } else {
            assert_eq!(found.fault, RunFault::ResourceLimit);
            assert_eq!(expected.fault, oracle::RunFault::ResourceLimit);
            assert_eq!(found.label, secret);
            assert_eq!(expected.label, secret);
        }
    }
}

#[test]
fn a_linked_child_checks_the_write_at_its_own_instruction_site() {
    let mut compiled = compile_pattern(
        r#"
import { UI, pattern, handler, type PatternState, type Default, type Confidential }
  from "@commonfabric/pattern-language";
type Team = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: "alice" }];
type State = { secret: Confidential<number, Team>; visible: Default<number, 0>; gate: boolean };
const copy = handler<void, State>((_, s) => {
  if (s.gate) { if (s.secret > 0) return; }
  s.visible = 1;
});
export const Button = pattern((s: PatternState<State>) => ({
  [UI]: <button onClick={copy(s)}>Save</button>
}));
export const App = pattern((s: PatternState<State>) => ({
  [UI]: <Button gate={s.gate} visible={s.visible} secret={s.secret} />
}));"#,
    );
    assert_eq!(compiled.links.len(), 1);
    let child = compiled.links.pop().unwrap();
    let installed = InstalledPlan::install(&child.plan_bytes, PlanHash(child.plan_hash)).unwrap();
    InstalledPlan::install_with_imports(
        &compiled.plan_bytes,
        PlanHash(compiled.plan_hash),
        &[&installed],
    )
    .unwrap();
    Handler {
        root: child.root,
        lock: compiled.updated_lock,
        flows: child.flows,
        diagnostics: child.diagnostics,
        installed,
    }
    .check_mixed(PublicWrites(1), WriteRefused, ReturnAfterRead);
}

#[test]
fn a_computation_failure_belongs_to_the_handler_and_keeps_its_readers() {
    let handler = Handler::guarded("if (s.secret > 0) { s.visible = Number(BigInt('12a')); }");
    handler.check(OPEN_ONE, false, Computation);
    handler.check(OPEN_ONE, true, Computation);
}

#[test]
fn an_early_return_can_skip_the_public_write() {
    let handler = Handler::guarded("if (s.gate) { if (read(s) > 0) return; } s.visible = 1;");
    assert_eq!(handler.flows[0].decision, Decision::DecidedAtRunTime);
    handler.check(CLOSED, true, PublicWrites(1));
    handler.check(OPEN_ZERO, false, PublicWrites(1));
    handler.check(OPEN_ZERO, true, WriteRefused);
    handler.check(OPEN_ONE, true, ReturnAfterRead);
}

#[test]
fn a_late_observation_affects_a_write_staged_before_the_guard() {
    let handler = Handler::guarded("s.visible = 1; if (s.gate) { if (read(s) > 0) return; }");
    assert_eq!(handler.flows[0].decision, Decision::DecidedAtRunTime);
    handler.check(CLOSED, true, PublicWrites(1));
    handler.check(OPEN_ZERO, false, PublicWrites(1));
    handler.check(OPEN_ZERO, true, WriteRefused);
    handler.check(OPEN_ONE, true, WriteRefused);
}

#[test]
fn a_replaced_value_does_not_limit_the_other_writes() {
    for policy in ["MaxConfidentiality", "Confidential"] {
        for body in [
            "s.visible = 1; s.secret = 2;",
            "s.secret = 2; s.visible = 1;",
        ] {
            let handler = Handler::guarded_by(policy, body);
            for private in [false, true] {
                handler.check(CLOSED, private, PublicWrites(2));
            }
            for flow in &handler.flows {
                assert_eq!(flow.decision, Decision::Allowed, "{policy} {body}");
            }
        }
    }
}

/// Only the replacing itself is free. Whatever reads the private value, also
/// to compute the next one, still limits both writes.
#[test]
fn a_read_of_the_replaced_value_limits_the_other_writes() {
    for read in [
        "if (s.secret > 0) { s.visible = 1; s.secret = 2; }",
        "s.visible = 1; s.secret += 1;",
        "s.secret += 1; s.visible = 1;",
        "s.visible = 1; s.secret = s.secret + 1;",
    ] {
        let handler = Handler::guarded(&format!("if (s.gate) {{ {read} }}"));
        handler.check(OPEN_ONE, false, PublicWrites(2));
        handler.check(OPEN_ONE, true, WriteRefused);
    }
}

#[test]
fn admission_checks_both_orders_of_an_event_write_and_a_public_write() {
    let declaration = r#"
type State = { target: MaxConfidentiality<number, Team>; reply: string };
const run = handler<{ id: number }, State>(({ id }, s) => { BODY });"#;
    for body in [
        "s.target = id; s.reply = '';",
        "s.reply = ''; s.target = id;",
    ] {
        let handler = Handler::new(&declaration.replace("BODY", body));
        assert_eq!(handler.flows.len(), 2);
        for flow in &handler.flows {
            assert_eq!(flow.decision, Decision::DecidedAtRunTime, "{body}");
        }
        handler.check(Observation::Event, false, PublicWrites(2));
        handler.check(Observation::Event, true, WriteRefused);
    }
}

/// Checks that `body` writes once if it never reads the secret, and that the
/// write is refused once it reads a private one. `skips` says that a secret of
/// one leaves out the write.
#[track_caller]
fn check_jump(body: &str, skips: bool) {
    check_jump_of(Handler::guarded(body), body, skips);
}

#[track_caller]
fn check_jump_of(handler: Handler, body: &str, skips: bool) {
    let [write] = handler.flows.as_slice() else {
        panic!("{body}: {:?}", handler.flows);
    };
    assert_eq!(write.decision, Decision::DecidedAtRunTime, "{body}");
    assert!(
        write.branch.iter().any(|read| read.read == "secret"),
        "{body}: {:?}",
        write.branch
    );
    handler.check(CLOSED, true, PublicWrites(1));
    handler.check(OPEN_ZERO, false, PublicWrites(1));
    handler.check(OPEN_ZERO, true, WriteRefused);
    let expected = if skips { ReturnAfterRead } else { WriteRefused };
    handler.check(OPEN_ONE, true, expected);
}

#[test]
fn a_write_later_in_the_pass_depends_on_a_jump() {
    for (jump, skips) in [("return", true), ("break", true), ("continue", true)] {
        let guard = format!("if (s.gate) {{ if (s.secret > 0) {jump}; }}");
        for body in [
            format!("for (const x of [1]) {{ {guard} s.visible = 1; }}"),
            format!("for (let i = 0; i < 1; i++) {{ {guard} s.visible = 1; }}"),
            format!("let i = 0; while (i < 1) {{ i++; {guard} s.visible = 1; }}"),
            format!("let i = 0; do {{ i++; {guard} s.visible = 1; }} while (i < 1);"),
        ] {
            check_jump(&body, skips);
        }
    }
}

#[test]
fn a_write_at_the_start_of_the_next_pass_depends_on_a_jump() {
    for (jump, skips) in [("return", true), ("break", true), ("continue", false)] {
        let guard = format!("if (s.gate) {{ if (s.secret > 0) {jump}; }}");
        for body in [
            format!(
                "let n = 0; for (const x of [1, 2]) {{ if (n > 0) s.visible = 1; n = 1; {guard} }}"
            ),
            format!("for (let i = 0; i < 2; i++) {{ if (i > 0) s.visible = 1; {guard} }}"),
            format!("let i = 0; while (i < 2) {{ if (i > 0) s.visible = 1; i++; {guard} }}"),
            format!("let i = 0; do {{ if (i > 0) s.visible = 1; i++; {guard} }} while (i < 2);"),
        ] {
            check_jump(&body, skips);
        }
    }
}

#[test]
fn a_write_after_the_loop_depends_on_a_jump() {
    for (jump, skips) in [("return", true), ("break", false), ("continue", false)] {
        let guard = format!("if (s.gate) {{ if (s.secret > 0) {jump}; }}");
        for body in [
            format!("for (const x of [1, 2]) {{ {guard} }} s.visible = 1;"),
            format!("for (let i = 0; i < 2; i++) {{ {guard} }} s.visible = 1;"),
            format!("let i = 0; while (i < 2) {{ i++; {guard} }} s.visible = 1;"),
            format!("let i = 0; do {{ i++; {guard} }} while (i < 2); s.visible = 1;"),
            // The jump of the inner loop also reaches the rest of the outer one.
            format!(
                "for (const x of [1]) {{ for (const y of [1, 2]) {{ {guard} }} s.visible = 1; }}"
            ),
        ] {
            check_jump(&body, skips);
        }
    }
}

#[test]
fn a_write_after_a_loop_that_may_run_no_pass_depends_on_its_passes() {
    for (jump, skips) in [("return", true), ("break", false), ("continue", false)] {
        let guard = format!("if (s.secret > 0) {jump};");
        for body in [
            format!("let i = 0; while (s.gate && i < 2) {{ i++; {guard} }} s.visible = 1;"),
            format!("for (let i = 0; s.gate && i < 2; i++) {{ {guard} }} s.visible = 1;"),
            format!(
                "const xs = s.gate ? [1, 2] : []; for (const x of xs) {{ {guard} }} s.visible = 1;"
            ),
        ] {
            check_jump(&body, skips);
            let one = if skips { ReturnAfterRead } else { WriteRefused };
            Handler::guarded_by("Confidential", &body).check_mixed(
                PublicWrites(1),
                WriteRefused,
                one,
            );
        }
    }
}

#[test]
fn a_write_depends_on_the_test_and_on_the_update_of_a_loop() {
    for (body, skips) in [
        (
            "let i = 0; while (s.gate && s.secret > i) i++; s.visible = 1;",
            false,
        ),
        (
            "let i = 0; do i++; while (s.gate && s.secret > i); s.visible = 1;",
            false,
        ),
        (
            "for (let i = 0; s.gate && s.secret > i; i++) {} s.visible = 1;",
            false,
        ),
        (
            "for (let i = 0; i < 2; i += s.gate ? 1 + s.secret : 1) {} s.visible = 1;",
            false,
        ),
        // The second pass runs only if the test allows it.
        (
            "let i = 0; do { if (i > 0) s.visible = 1; i++; } while (i < 2 && (!s.gate || s.secret < 1));",
            true,
        ),
        (
            "for (let i = 0; i < 2; i += s.gate ? 1 + s.secret : 1) { if (i > 0) s.visible = 1; }",
            true,
        ),
    ] {
        check_jump(body, skips);
    }
}

/// Not every pass reads the secret before the write, so only admission can
/// refuse it.
#[test]
fn a_write_in_every_pass_depends_on_the_reads_of_all_passes() {
    for (body, closed, one) in [
        (
            "for (let i = 0; i < 2; i++) { s.visible = 1; if (s.secret > 0) break; }",
            WriteRefused,
            WriteRefused,
        ),
        (
            "let n = 0; for (let i = 0; i < 2; i++) { s.visible = 1; if (s.gate) n = s.secret; }",
            PublicWrites(2),
            WriteRefused,
        ),
        (
            "let i = 0; while (i < 2) { i++; const n = s.gate ? s.secret : 0; s.visible = n; }",
            PublicWrites(2),
            WriteRefused,
        ),
        (
            "for (const x of [1, 2]) { if (s.gate) { if (s.secret > 0) continue; } s.visible = x; }",
            PublicWrites(2),
            ReturnAfterRead,
        ),
        (
            "let last = 0; for (const x of [1, 2]) { s.visible = last; if (s.gate) last = s.secret; }",
            PublicWrites(2),
            WriteRefused,
        ),
    ] {
        let mut handler = Handler::guarded_by("Confidential", body);
        handler.check_mixed(closed, WriteRefused, one);
        // The engine refuses the same runs without the word of the compiler.
        let public = LabelExpr::Join { terms: vec![] };
        let refused = handler.claimed(&public).err();
        assert_eq!(refused, Some(PlanRejection::UnderivableFlow), "{body}");
        handler.installed = handler.claimed(&LabelExpr::Dynamic).unwrap();
        handler.check_mixed(closed, WriteRefused, one);
    }
}

#[test]
fn a_value_depends_on_the_passes_that_did_not_leave_the_loop() {
    // The function returns the same number for every secret, but only because
    // each pass compares the secret again.
    let source = "
type State = { secret: MaxConfidentiality<number, Team>; visible: number; gate: boolean };
function count(s: State): number {
  let n = 0;
  for (;;) {
    if (n > 1) return 1;
    n++;
    if (s.gate && s.secret > 5) break;
  }
  return 1;
}
const run = handler<void, State>((_, s) => { s.visible = count(s); });";
    let handler = Handler::new(source);
    assert_eq!(handler.flows[0].decision, Decision::DecidedAtRunTime);
    handler.check(CLOSED, true, PublicWrites(1));
    handler.check(OPEN_ZERO, false, PublicWrites(1));
    handler.check(OPEN_ZERO, true, WriteRefused);
}

#[test]
fn a_write_in_a_case_depends_on_the_value_of_the_switch() {
    let value = "(s.gate ? s.secret : 0)";
    for body in [
        format!("switch {value} {{ case 1: break; default: s.visible = 1; }}"),
        format!("switch {value} {{ case 1: case 2: break; case 0: s.visible = 1; }}"),
        format!("switch (1) {{ case {value}: break; default: s.visible = 1; }}"),
        format!("switch (one) {{ default: case 2: s.visible = 1; break; case {value}: break; }}"),
        format!("switch (one) {{ case 2: case {value}: break; default: s.visible = 1; }}"),
    ] {
        check_jump(&format!("const one: number = 1; {body}"), true);
    }
}

#[test]
fn a_write_does_not_depend_on_a_case_after_the_one_that_matched() {
    let handler = |switch: &str| {
        Handler::new(&format!(
            "
type State = {{ secret: MaxConfidentiality<number, Team>; visible: number; gate: boolean }};
const run = handler<void, State>((_, s) => {{ const one: number = 1; {switch} }});"
        ))
    };
    for switch in [
        "switch (one) { case 1: case s.secret: s.visible = 1; }",
        "switch (one) { case 1: s.visible = 1; break; case s.secret: }",
    ] {
        let handler = handler(switch);
        assert_ne!(handler.flows[0].decision, Decision::Refused, "{switch}");
        for allowed in [true, false] {
            handler.check(OPEN_ZERO, allowed, PublicWrites(1));
        }
    }
    // The first case does not match, so the second one is read.
    let handler = handler("switch (one) { case 2: case s.secret: break; default: s.visible = 1; }");
    assert_eq!(handler.flows[0].decision, Decision::DecidedAtRunTime);
    handler.check(OPEN_ZERO, true, WriteRefused);
}

#[test]
fn a_write_after_a_switch_depends_on_how_its_cases_end() {
    let switches = |one: &str| {
        [
            format!("switch (s.gate ? 'open' : 'shut') {{ case 'open': {one} default: }}"),
            format!(
                "const door = doorOf(s.gate); switch (door.kind) {{ case 'open': {one} case 'shut': break; }}"
            ),
        ]
    };
    let handler = |body: &str, result: &str| {
        Handler::new(&format!(
            "
type State = {{ secret: MaxConfidentiality<number, Team>; visible: number; gate: boolean }};
type Door = {{ kind: 'open' }} | {{ kind: 'shut' }};
function doorOf(gate: boolean): Door {{ if (gate) return {{ kind: 'open' }}; return {{ kind: 'shut' }}; }}
{result}
const run = handler<void, State>((_, s) => {{ {body} }});"
        ))
    };
    for (one, skips) in [
        ("if (s.secret > 0) return; break;", true),
        ("if (s.secret > 0) break; break;", false),
        ("if (s.secret > 0) { return; } else { break; }", true),
    ] {
        for body in switches(one) {
            let body = format!("{body} s.visible = 1;");
            check_jump_of(handler(&body, ""), &body, skips);
        }
    }
    for body in switches("if (s.secret > 0) continue; break;") {
        let body = format!("for (const x of [1]) {{ {body} s.visible = 1; }}");
        check_jump_of(handler(&body, ""), &body, true);
    }
    // The function returns the same number for every secret.
    for body in switches("if (s.secret > 0) return 1; break;") {
        let pick = format!("function pick(s: State): number {{ {body} return 1; }}");
        check_jump_of(handler("s.visible = pick(s);", &pick), &body, false);
    }
}

#[test]
fn an_event_draws_different_random_numbers_and_the_same_ones_again() {
    let handler = Handler::new(
        "
type State = { gate: boolean; visible: number; target: number };
const run = handler<void, State>((_, s, ctx) => { s.visible = ctx.random(); s.target = ctx.random(); });",
    );
    let changes = handler.check(CLOSED, false, PublicWrites(2));
    let draws = changes.iter().map(|staged| match &staged.change {
        runtime::Change::Set(_, _, value) => match *value.value {
            Value::Number(number) => f64::from_bits(number.bits()),
            _ => panic!("{value:?}"),
        },
        change => panic!("{change:?}"),
    });
    let draws: Vec<f64> = draws.collect();
    assert!(
        draws.iter().all(|draw| (0. ..1.).contains(draw)),
        "{draws:?}"
    );
    assert_ne!(draws[0], draws[1]);
}
