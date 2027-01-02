//! Runs compiled tests in process against isolated execution and storage state.

use commonfabric_core_exec::{
    Datum, InstalledPlan, Row, RowKey, Value, World, client,
    eval::{Evaluator, QueryOutput},
    runtime::HANDLER_BASE_FUEL,
    space_instance as space,
};
use commonfabric_core_ir::{
    bundle::content_hash, identity::SpaceIdentity, pattern_test::*, plan::*,
};
use commonfabric_core_kernel::{LabelDictionary, TimedLabel};
use commonfabric_core_store::{
    binding::Store,
    log,
    schema::outcome::{Disposition, ReasonClass},
};
use serde::Serialize;
use serde_json::{Value as Json, json};
use std::{
    collections::BTreeMap as Map,
    fmt::{Debug, Display, Formatter},
    path::{Path, PathBuf},
};

mod children;
mod controls;
mod effects;
mod execution;
mod gesture;
mod parts;
mod presence;
mod rules;
mod setup;
mod value;

const START: i64 = 1_700_000_000_000;
/// The budget of a query. A handler has the server's, `HANDLER_BASE_FUEL`.
const QUERY_FUEL: u64 = 1_048_576;
type Result<T> = std::result::Result<T, String>;
fn debug(e: impl Debug) -> String {
    format!("{e:?}")
}
fn text(t: &Text) -> String {
    String::from_utf16_lossy(&t.to_utf16())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum ResultKind {
    Passed,
    TestFailed,
    CompileFailed,
}

impl ResultKind {
    pub fn exit_code(self) -> u8 {
        match self {
            Self::Passed => 0,
            Self::TestFailed => 1,
            Self::CompileFailed => 2,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub seed: u64,
    pub kind: ResultKind,
    pub tests: Vec<TestResult>,
    pub diagnostics: Vec<Json>,
}

#[derive(Debug, Serialize)]
pub struct TestResult {
    pub name: String,
    pub passed: bool,
    pub store: Option<PathBuf>,
    pub failure: Option<Failure>,
    /// Canonical CFBL records in durable batch order.
    #[serde(skip)]
    pub batch_log: Vec<Vec<u8>>,
}

#[derive(Debug, Serialize)]
pub struct Failure {
    pub file: String,
    pub line: usize,
    pub column: usize,
    pub step: String,
    pub detail: String,
}

impl Display for Report {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        writeln!(f, "seed {}", self.seed)?;
        for d in &self.diagnostics {
            writeln!(
                f,
                "{}:{}:{} {}",
                d["file"].as_str().unwrap_or_default(),
                d["line"],
                d["column"],
                d["message"].as_str().unwrap_or_default()
            )?;
        }
        for t in &self.tests {
            writeln!(f, "{} {}", if t.passed { "PASS" } else { "FAIL" }, t.name)?;
            if let Some(e) = &t.failure {
                writeln!(
                    f,
                    "{}:{}:{} {}\n{}",
                    e.file, e.line, e.column, e.step, e.detail
                )?;
            }
            if let Some(p) = &t.store {
                writeln!(f, "store {}", p.display())?;
            }
        }
        Ok(())
    }
}

impl Report {
    pub fn json(&self) -> serde_json::Result<String> {
        serde_json::to_string(self)
    }
}

/// Accepts the compiler's result directly so a rejected file never starts a test.
pub fn run_tests<D: Serialize>(
    compiled: std::result::Result<TestPlan, Vec<D>>,
    seed: u64,
    dump_dir: Option<&Path>,
) -> Report {
    match compiled {
        Ok(plan) => run_test_plan(&plan, seed, dump_dir),
        Err(errors) => Report {
            seed,
            kind: ResultKind::CompileFailed,
            tests: vec![],
            diagnostics: errors.into_iter().map(|e| json!(e)).collect(),
        },
    }
}

/// Runs each exported test in its own newly created space, stopping at its first failure.
pub fn run_test_plan(plan: &TestPlan, seed: u64, dump_dir: Option<&Path>) -> Report {
    let tests: Vec<_> = plan
        .tests
        .iter()
        .enumerate()
        .map(|(i, test)| {
            let mut result = TestResult {
                name: test.name.clone(),
                passed: false,
                store: None,
                failure: None,
                batch_log: vec![],
            };
            let mut current = None;
            let mut ended = false;
            let mut execute = || -> Result<()> {
                let temp = dump_dir
                    .map(|dir| {
                        std::fs::create_dir_all(dir)?;
                        tempfile::Builder::new()
                            .prefix(&format!("test-{i}-"))
                            .tempdir_in(dir)
                    })
                    .transpose()
                    .map_err(debug)?;
                let path = temp.as_ref().map(|dir| dir.path().join("space.sqlite"));
                let key = content_hash(&[seed.to_le_bytes(), (i as u64).to_le_bytes()].concat());
                let mut runner = setup::open(plan, test, key, path.as_deref())?;
                if let Some(dir) = temp {
                    let _ = dir.keep();
                    result.store = path;
                }
                let run = test.steps.iter().try_for_each(|step| {
                    current = Some(step);
                    runner.step(&step.action).map_err(|detail| {
                        let notes = std::mem::take(&mut runner.rules.notes);
                        [detail]
                            .into_iter()
                            .chain(notes)
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                });
                let run = run.and_then(|()| {
                    ended = true;
                    runner.check_styles()
                });
                result.batch_log = runner
                    .store
                    .reader()
                    .map_err(debug)?
                    .read(|snapshot| {
                        let head = snapshot.image_positions()?;
                        (1..=head.batch)
                            .map(|i| {
                                let record = log::read_batch(snapshot, head.generation, i)?.ok_or(
                                    commonfabric_core_store::binding::Error::Format(
                                        "missing batch",
                                    ),
                                )?;
                                Ok(record.encode()?)
                            })
                            .collect()
                    })
                    .map_err(debug)?;
                run
            };
            match execute() {
                Ok(()) => result.passed = true,
                Err(detail) => {
                    result.failure = Some(Failure {
                        file: plan.file.clone(),
                        line: current.map_or(1, |s| s.line),
                        column: current.map_or(1, |s| s.column),
                        step: match current {
                            _ if ended => "the end of the test".into(),
                            Some(step) => step.source.clone(),
                            None => "setup".into(),
                        },
                        detail,
                    })
                }
            }
            result
        })
        .collect();
    Report {
        seed,
        kind: if tests.iter().all(|t| t.passed) {
            ResultKind::Passed
        } else {
            ResultKind::TestFailed
        },
        tests,
        diagnostics: vec![],
    }
}

struct SessionRow {
    row: Row,
    order: Option<(u64, TimedLabel)>,
}

struct Instance<'a> {
    source: &'a Pattern,
    plan: std::rc::Rc<InstalledPlan>,
    children: children::Children,
    id: [u8; 32],
    creator: Text,

    sessions: Map<usize, Map<RowKey, SessionRow>>,
    columns: Map<(usize, RowKey, FieldId), commonfabric_core_store::instances::Labeled>,
    rooms: Map<FieldUse, presence::Room>,
}
struct Runner<'a> {
    space_id: [u8; 32],
    actors: Vec<setup::Actor>,
    members: Vec<commonfabric_core_exec::runtime::SpaceMember>,
    // Steps and ephemeral rows use session indices. Durable rows use the principal.
    session_principals: Vec<usize>,
    presence_leases: Map<usize, i64>,
    instances: Vec<Instance<'a>>,
    store: effects::Writer,
    effects: effects::Effects,
    rules: rules::Rules,
    // A test can expect a handler refusal. Show its cause only when the step fails.
    handler_fault: Option<String>,
    labels: LabelDictionary,
    public: u32,
    seed: [u8; 32],
    time: i64,
    staged: Map<(usize, usize, controls::Draft), Json>,
    /// A control's own open or expanded state where the view binds none, as
    /// the component keeps it between presses in one actor's page.
    toggled: Map<(usize, usize, controls::Toggle), bool>,
}

impl Runner<'_> {
    fn eval(&mut self, actor: usize, e: &Expr, slots: &mut Vec<Json>) -> Result<Json> {
        let space = self.space_id;
        let ids: Vec<[u8; 32]> = self.instances.iter().map(|i| i.id).collect();
        value::evaluate(
            e,
            &space,
            &ids,
            &mut |export, params| self.read(actor, export, params),
            slots,
        )
    }

    fn expect(&mut self, actor: usize, actual: Json, expected: &Expect) -> Result<()> {
        match expected {
            Expect::Predicate(source, expr) => {
                let result = self.eval(actor, expr, &mut vec![actual.clone()]);
                if result == Ok(json!(true)) {
                    Ok(())
                } else {
                    Err(format!(
                        "predicate {source}\nreceived {actual}\nresult {result:?}"
                    ))
                }
            }
            Expect::Value(e) | Expect::Including(e) => {
                let wanted = self.eval(actor, e, &mut vec![])?;
                let mut diff = vec![];
                value::compare(
                    &wanted,
                    &actual,
                    matches!(expected, Expect::Including(_)),
                    "",
                    &mut diff,
                );
                if diff.is_empty() {
                    Ok(())
                } else {
                    Err(format!("received {actual}\n{}", diff.join("\n")))
                }
            }
        }
    }

    fn step(&mut self, action: &Action) -> Result<()> {
        self.rules.begin_step();
        self.handler_fault = None;
        match action {
            Action::Mock(s, r) => {
                self.effects.mock(s, r.clone());
                Ok(())
            }
            Action::Wait(ms) => {
                let end = self.time.checked_add(*ms).ok_or("clock overflow")?;
                while let Some(due) = self.rules.next_due(end) {
                    self.time = due;
                    self.expire_presence();
                    self.settle()?;
                    self.send_held()?;
                }
                self.time = end;
                self.expire_presence();
                self.settle()
            }
            Action::See(actor, target, params, expected) => {
                let params = params
                    .as_ref()
                    .map(|p| self.eval(*actor, p, &mut vec![]))
                    .transpose()?;
                let actual = if target.name == "[UI]" {
                    self.observe(
                        *actor,
                        target.instance,
                        params.ok_or("missing control selector")?,
                    )?
                } else {
                    self.read(*actor, target, params)?
                };
                self.expect(*actor, actual, expected)
            }
            Action::Send(actor, target, event, outcome, review) => {
                let result = if target.name == "[UI]" {
                    let Expr::Record(selector) = event else {
                        return Err("missing control selector".into());
                    };
                    let (Some(Expr::String(role)), Some(Expr::String(name))) =
                        (selector.get("role"), selector.get("name"))
                    else {
                        return Err("missing control name".into());
                    };
                    let control = Control {
                        instance: target.instance,
                        role: role.clone(),
                        name: name.clone(),
                    };
                    let at = match (selector.get("x"), selector.get("y")) {
                        (Some(Expr::Number(x)), Some(Expr::Number(y))) => {
                            Some([x, y].map(|n| f64::from_bits(n.bits())))
                        }
                        _ => None,
                    };
                    self.activate(*actor, &control, &Activation::Press(at), review.as_ref())?
                        .ok_or("missing press outcome")?
                } else {
                    let instance = &self.instances[target.instance];
                    let verified = instance.plan.verified();
                    let verb = verified
                        .interface
                        .verbs
                        .values()
                        .find(|v| text(&v.name.current) == target.name)
                        .ok_or("missing verb")?;
                    let (handler, ty) = (verb.handler, verb.argument_row_type);
                    let arg = self.event(*actor, target, ty, event)?;
                    self.send(
                        *actor,
                        target.instance,
                        handler,
                        arg,
                        match &review {
                            Some(review) => {
                                execution::Cause::Reviewed(gesture::Surface::Named(review))
                            }
                            None => execution::Cause::Verb,
                        },
                    )?
                };
                match (outcome, &result) {
                    (Outcome::Refused(want), Disposition::Refused { reason })
                        if reason.class().name() == want =>
                    {
                        Ok(())
                    }
                    (Outcome::Commit, Disposition::Committed { .. }) => Ok(()),
                    (
                        Outcome::Returns(expected),
                        Disposition::Committed {
                            result:
                                commonfabric_core_store::schema::outcome::Shown::Value(
                                    commonfabric_core_store::schema::Value::Unit,
                                ),
                            ..
                        },
                    ) => self
                        .expect(*actor, Json::Null, expected)
                        .map_err(|e| format!("committed\n{e}")),
                    _ => Err(describe(&result, self.handler_fault.as_deref())),
                }
            }
            Action::Activate(actor, target, action) => {
                match self.activate(*actor, target, action, None)? {
                    None | Some(Disposition::Committed { .. }) => Ok(()),
                    Some(other) => Err(describe(&other, self.handler_fault.as_deref())),
                }
            }
        }
    }
}

fn describe(result: &Disposition, cause: Option<&str>) -> String {
    match result {
        Disposition::Refused { reason }
            if reason.class() == ReasonClass::Handler
                && let Some(fault) = cause =>
        {
            format!("refused handler (fault: {fault})")
        }
        Disposition::Refused { reason } => {
            format!("refused {} ({reason:?})", reason.class().name())
        }
        Disposition::Committed { .. } => format!("committed {result:?}"),
        _ => debug(result),
    }
}
