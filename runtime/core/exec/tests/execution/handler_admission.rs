//! Exercise the compiler's write sites against verified handlers. Each pair
//! runs the same plan with different live labels on a field or event.

use super::*;
use commonfabric_core_compiler::{CompiledPlan, flow::Decision};
use commonfabric_core_exec::runtime::RunFault;
use commonfabric_core_ir::identity::Id;
use commonfabric_core_verify::InstalledPlan;

struct Handler {
    compiled: Box<CompiledPlan>,
    installed: InstalledPlan,
}

#[derive(Clone, Copy, Debug)]
enum Observation {
    State { gate: bool, secret: f64 },
    Event,
}

const SKIP_READ: Observation = Observation::State {
    gate: false,
    secret: 0.,
};
const READ_AND_CONTINUE: Observation = Observation::State {
    gate: true,
    secret: 0.,
};
const READ_AND_RETURN: Observation = Observation::State {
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
        let installed = InstalledPlan::install_with_imports(
            &compiled.plan_bytes,
            PlanHash(compiled.plan_hash),
            &[],
        )
        .unwrap();
        Self {
            compiled,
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
const run = handler<void, State>((_, s) => { BODY });"#;
        Self::new(&declaration.replace("POLICY", policy).replace("BODY", body))
    }

    fn check(&self, input: Observation, private: bool, expected: Result<usize, Refusal>) {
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
        let lock = &self.compiled.updated_lock;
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
                _ => panic!("unexpected field {name} in {input:?}"),
            };
            fields.insert(field, Datum::new(value, label));
            for prefix in ["state", "input"] {
                let key = format!("{prefix}:{}.{name}", self.compiled.root);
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
        let admitted = evaluator.run_handler(handler, args, 1, &mut labels, 65_536);
        let skipped = matches!(input, Observation::State { gate: false, .. });
        assert_eq!(
            run.branch_label,
            if skipped { public } else { actual },
            "{input:?}"
        );
        match expected {
            Ok(count) => {
                assert_eq!(admitted.unwrap(), run, "{input:?}");
                assert_eq!(run.changes.len(), count, "{input:?}");
            }
            Err(refusal) => {
                assert_eq!(admitted, Err(refusal), "{input:?}");
                let first = &self.compiled.flows[0];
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
    }
}

#[test]
fn a_mixed_notice_preserves_live_admission_on_all_three_paths() {
    let handler = Handler::guarded_by(
        "Confidential",
        "if (s.gate) { if (read(s) > 0) return; } s.visible = 1;",
    );
    assert_eq!(handler.compiled.diagnostics[0].rule, "D18");
    assert_eq!(
        handler.compiled.flows[0].decision,
        Decision::DecidedAtRunTime
    );
    handler.check(SKIP_READ, true, Ok(1));
    handler.check(READ_AND_CONTINUE, true, Err(Refusal::Refused));
    handler.check(READ_AND_RETURN, true, Ok(0));
}

#[test]
fn an_early_return_can_skip_the_public_write() {
    let handler = Handler::guarded("if (s.gate) { if (read(s) > 0) return; } s.visible = 1;");
    assert_eq!(
        handler.compiled.flows[0].decision,
        Decision::DecidedAtRunTime
    );
    handler.check(SKIP_READ, true, Ok(1));
    handler.check(READ_AND_CONTINUE, false, Ok(1));
    handler.check(READ_AND_CONTINUE, true, Err(Refusal::Refused));
    handler.check(READ_AND_RETURN, true, Ok(0));
}

#[test]
fn a_late_observation_affects_a_write_staged_before_the_guard() {
    let handler = Handler::guarded("s.visible = 1; if (s.gate) { if (read(s) > 0) return; }");
    assert_eq!(handler.compiled.flows[0].decision, Decision::Allowed);
    handler.check(SKIP_READ, true, Ok(1));
    handler.check(READ_AND_CONTINUE, false, Ok(1));
    handler.check(READ_AND_CONTINUE, true, Err(Refusal::Refused));
    handler.check(READ_AND_RETURN, true, Err(Refusal::Refused));
}

#[test]
fn admission_checks_both_orders_of_an_event_write_and_a_public_write() {
    let declaration = r#"
type State = { target: MaxConfidentiality<number, Team>; reply: string };
const run = handler<{ id: number }, State>(({ id }, s) => { BODY });"#;
    for (body, public) in [
        ("s.target = id; s.reply = '';", 1),
        ("s.reply = ''; s.target = id;", 0),
    ] {
        let handler = Handler::new(&declaration.replace("BODY", body));
        let flows = &handler.compiled.flows;
        assert_eq!(flows.len(), 2);
        assert_eq!(flows[public].decision, Decision::Allowed);
        assert_eq!(flows[1 - public].decision, Decision::DecidedAtRunTime);
        handler.check(Observation::Event, false, Ok(2));
        handler.check(Observation::Event, true, Err(Refusal::Refused));
    }
}
