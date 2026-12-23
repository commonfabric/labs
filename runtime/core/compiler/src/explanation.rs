//! Source-level witnesses for declared flows. A path reaching a write and a
//! completion of the whole handler expose different sets of observations.

use std::{
    collections::{BTreeMap as Map, BTreeSet as Set},
    rc::Rc,
};

mod control;
mod diagnostics;
mod values;

pub(crate) use diagnostics::CheckedWrite;
use values::Value;
type Reads = Set<usize>;
type Paths = Vec<Path>;

use commonfabric_core_kernel::{self as kernel, FlowVerdict, LabelExpr};
use serde::Serialize;

pub use crate::checked::{Call, Exit, Input, Origin, Read, Residual, SourceRange};
use crate::{
    Diagnostic,
    checked::{
        self, Block, Failure, MAX_PATHS, Op, Place, Step, Summary, changes_array, unsupported,
    },
    flow::{Decision, DeclaredLabel},
    limits::Budget,
    places::{Allocations, Heap},
    resolve::Graph,
    spans::Span,
    types::{Fields, Key, Ty},
};

/// A handler in source order, once for each pattern that binds it.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Handler {
    /// Module and byte offset of the pattern call, if there is an owner.
    pub pattern: Option<(String, u32)>,
    pub diagnostics: Vec<Diagnostic>,
    pub at: SourceRange,
    /// Additional work after the bundle has passed the type checker.
    pub work: usize,
    pub body: Result<Report, Residual>,
}

/// Indices in all witnesses refer to the tables in this report.
#[derive(Default, Debug, PartialEq, Eq, Serialize)]
pub struct Report {
    pub calls: Vec<Call>,
    pub reads: Vec<Read>,
    pub runtime_reads: Vec<usize>,
    pub tests: Vec<Origin>,
    pub writes: Vec<Write>,
    pub mutations: Vec<Mutation>,
    pub completions: Vec<Completion>,
}

/// Classification of the declared pairs at a site before live admission.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Outcome {
    Unreachable,
    Allowed,
    Refused,
    Mixed,
    Runtime,
}

/// A direct destination names the state binding. Its ceiling can still
/// depend on a policy that is resolved only at execution.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Write {
    pub at: SourceRange,
    pub field: String,
    pub calls: Vec<usize>,
    pub indirect: bool,
    pub runtime_ceiling: bool,
    /// The visit stands for several passes of a loop.
    pub repeated: bool,
    pub outcome: Outcome,
    pub paths: Vec<Witness>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Choice {
    pub test: usize,
    pub taken: bool,
}

/// Read indices preserve evaluation order. The observed set includes
/// previously consumed values even when the write itself uses a constant.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Witness {
    pub decision: Decision,
    pub choices: Vec<Choice>,
    pub observed: Vec<usize>,
    pub value: Vec<usize>,
    pub destination: Vec<usize>,
    pub control: Vec<usize>,
    pub completions: Vec<usize>,
}

/// Each normal completion shares admission across the staged write indices.
/// A fault can explain an abandoned write without committing it.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Completion {
    pub exit: Exit,
    pub calls: Vec<usize>,
    pub choices: Vec<Choice>,
    pub observed: Vec<usize>,
    pub control: Vec<usize>,
    pub staged: Vec<usize>,
    /// Declared flow of each staged write under the final observations.
    /// A fault abandons the batch before admission.
    pub admission: Map<usize, Decision>,
}

fn scalar(ty: &Ty) -> bool {
    matches!(
        ty,
        Ty::Bool
            | Ty::Boolean(_)
            | Ty::String
            | Ty::Text
            | Ty::Bytes
            | Ty::Literal(_)
            | Ty::Number
            | Ty::Numeric(_)
            | Ty::Int
            | Ty::IntLiteral(_)
    )
}

fn outcome<'a>(paths: impl IntoIterator<Item = &'a Witness>) -> Outcome {
    let mut allowed = false;
    let mut refused = false;
    let mut live = false;
    for path in paths {
        match path.decision {
            Decision::Allowed => allowed = true,
            Decision::Refused => refused = true,
            Decision::DecidedAtRunTime => live = true,
        }
    }
    match (allowed, refused, live) {
        (_, _, true) => Outcome::Runtime,
        (true, true, false) => Outcome::Mixed,
        (true, _, _) => Outcome::Allowed,
        (_, true, _) => Outcome::Refused,
        _ => Outcome::Unreachable,
    }
}

/// Only a fixed state floor can supply a nonempty confidentiality clause
/// to the source check. Events and unresolved inputs stay live. Without
/// any such clause only the detailed report needs the paths.
fn has_floor(fields: &Fields, budget: &mut Budget, entry: &str) -> Result<bool, Diagnostic> {
    for field in fields.values() {
        let label = field.declared_label(false, budget, entry)?;
        if label.fixed.is_some_and(|l| !l.confidentiality.is_empty()) {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn handlers(
    graph: &mut Graph,
    bindings: &crate::resolve::PatternHandlers,
    detailed: bool,
) -> Result<Vec<Handler>, Diagnostic> {
    let entry = &graph.request.entry;
    let mut states = graph.handler_states(bindings)?;
    let mut pending = vec![];
    graph.budget.charge(entry, graph.facts.calls.len())?;
    for ((module, start, _), (call, op, args)) in &graph.facts.calls {
        if matches!(op,Ty::Author(n) if n=="handler") {
            graph.budget.charge(entry, 128 + module.len())?;
            if let Some(owners) = states.remove(&(module.clone(), *start)) {
                pending.push((
                    module.clone(),
                    *call,
                    owners,
                    args.get(1).and_then(Ty::fields).is_some(),
                ));
            }
        }
    }
    let mut handlers = vec![];
    let mut floors = Map::new();
    for (module, call, owners, has_state) in pending {
        let shared = owners.len() > 1;
        for owner in owners {
            let restricted = if let Some(key) = &owner.pattern {
                if let Some(&known) = floors.get(key) {
                    known
                } else {
                    graph.budget.charge(entry, 64 + key.0.len())?;
                    let restricted = has_floor(&owner.fields, graph.budget, entry)?;
                    floors.insert(key.clone(), restricted);
                    restricted
                }
            } else {
                has_floor(&owner.fields, graph.budget, entry)?
            };
            if !restricted && !detailed {
                continue;
            }
            let start = graph.budget.0;
            graph.budget.charge(entry, 128 + module.len())?;
            let at = SourceRange::new(&module, call.span);
            let result = (|| {
                if !has_state {
                    return Err(unsupported(&module, call.span, "handler state"));
                }
                let (file, body) = graph
                    .resolved_callback(&module, call)
                    .map_err(|_| unsupported(&module, call.span, "callback"))?;
                let operations = checked::operations(graph, &file, body)?;
                explain(
                    &file,
                    &operations,
                    &owner.fields,
                    graph.budget,
                    graph.request,
                )
            })();
            let (body, mut diagnostics) = match result {
                Ok((report, diagnostics)) => (Ok(report), diagnostics),
                Err(Failure::Limit(error)) => return Err(error),
                Err(Failure::Residual(reason)) => (Err(reason), vec![]),
            };
            if shared
                && !diagnostics.is_empty()
                && let Some(site @ (file, offset, _)) = &owner.pattern
            {
                graph.budget.charge(
                    entry,
                    *offset as usize + 128 + file.len() + graph.sources[file.as_str()].decls.len(),
                )?;
                let name = graph.declaration(file, graph.facts.calls[site].0);
                let pattern = graph.error(file, Span::new(*offset, *offset), "D18", "");
                let location = crate::flow::location(&pattern);
                for d in &mut diagnostics {
                    graph
                        .budget
                        .charge(entry, 64 + name.len() + location.len())?;
                    d.message
                        .push_str(&format!(" Bound by {name} at {location}."));
                }
            }
            handlers.push(Handler {
                pattern: owner.pattern.map(|(file, start, _)| (file, start)),
                at,
                diagnostics,
                work: start - graph.budget.0,
                body,
            });
        }
    }
    Ok(handlers)
}

/// Allocation IDs are local to a handler. A write to a nested object
/// changes each of its containing objects, including through aliases.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Mutation {
    pub origin: Origin,
    pub choices: Vec<Choice>,
    pub affected: Vec<usize>,
    pub escapes: bool,
    pub inputs: Vec<usize>,
}

fn explain(
    file: &str,
    steps: &Block,
    fields: &Fields,
    budget: &mut Budget,
    request: &crate::CompileRequest,
) -> checked::Result<(Report, Vec<Diagnostic>)> {
    let mut walk = Walk {
        entry: &request.entry,
        budget,
        fields,
        report: Report::default(),
        calls: vec![],
        labels: vec![],
        ceilings: vec![],
        repeated: 0,
    };
    let paths = walk.block(file, steps, vec![Path::default()])?;
    for path in paths {
        walk.complete(path, Exit::End)?;
    }
    for write in &mut walk.report.writes {
        write.outcome = outcome(&write.paths)
    }
    let diagnostics = walk.diagnostics(request)?;
    Ok((walk.report, diagnostics))
}

#[derive(Default)]
struct Path {
    observed: Reads,
    control: Reads,
    choices: Vec<Choice>,
    guards: Map<Rc<str>, bool>,
    staged: Vec<(usize, usize)>,
    stack: Vec<Value>,
    selection: Vec<Reads>,
    env: Map<Key, Value>,
    callers: Vec<Map<Key, Value>>,
    heap: Heap<usize, Rc<str>>,
    state: Map<Rc<str>, Allocations>,
    transfer: Option<Transfer>,
}

#[derive(Clone, Copy)]
enum Transfer {
    Return,
    Break,
    Continue,
}

impl Path {
    fn work(&self) -> usize {
        64 + 8 * (self.observed.len() + self.control.len())
            + 16 * (self.choices.len() + self.staged.len())
            + 32 * self.guards.len()
    }

    fn fork(&self, file: &str, budget: &mut Budget) -> checked::Result<Self> {
        budget.charge(
            file,
            self.work() + self.env.len() + self.stack.len() + self.state.len() * 64,
        )?;
        for env in self.callers.iter().chain([&self.env]) {
            budget.charge(file, 32 + env.len())?;
            for (key, v) in env {
                budget.charge(file, key.0.len() + v.work())?;
            }
        }
        for v in &self.stack {
            budget.charge(file, v.work())?;
        }
        for v in &self.selection {
            budget.charge(file, 24 + 8 * v.len())?;
        }
        let heap = self.heap.fork(file, budget)?;
        Ok(Self {
            observed: self.observed.clone(),
            control: self.control.clone(),
            choices: self.choices.clone(),
            guards: self.guards.clone(),
            staged: self.staged.clone(),
            stack: self.stack.clone(),
            env: self.env.clone(),
            callers: self.callers.clone(),
            selection: self.selection.clone(),
            heap,
            state: self.state.clone(),
            transfer: self.transfer,
        })
    }

    fn pop(&mut self, file: &str, span: Span) -> checked::Result<Value> {
        self.stack
            .pop()
            .ok_or_else(|| unsupported(file, span, "missing operand"))
    }
}

struct Walk<'a> {
    entry: &'a str,
    budget: &'a mut Budget,
    fields: &'a Fields,
    report: Report,
    calls: Vec<usize>,
    labels: Vec<DeclaredLabel>,
    ceilings: Vec<DeclaredLabel>,
    /// The number of loops around this step whose pass stands for several.
    repeated: usize,
}

impl Walk<'_> {
    fn origin(&mut self, file: &str, span: Span) -> checked::Result<Origin> {
        self.budget
            .charge(file, 64 + file.len() + self.calls.len() * 8)?;
        Ok(Origin {
            at: SourceRange::new(file, span),
            calls: self.calls.clone(),
        })
    }

    fn observe(
        &mut self,
        path: &mut Path,
        file: &str,
        span: Span,
        input: Input,
    ) -> checked::Result<usize> {
        let label = match &input {
            Input::State(name) => {
                let field = self
                    .fields
                    .get(name)
                    .ok_or_else(|| unsupported(file, span, "state field"))?;
                let mut label = field.declared_label(false, self.budget, self.entry)?;
                // The declaration of a container does not describe the live
                // membership, child fields or selected reference.
                label.runtime |= !scalar(&field.ty);
                label
            }
            _ => DeclaredLabel::RUNTIME,
        };
        let id = self.labels.len();
        if label.runtime {
            self.report.runtime_reads.push(id)
        }
        self.labels.push(label);
        let origin = self.origin(file, span)?;
        self.report.reads.push(Read { origin, input });
        path.observed.insert(id);
        Ok(id)
    }

    fn complete(&mut self, path: Path, exit: Exit) -> checked::Result<()> {
        self.budget
            .charge(self.entry, path.work() + self.calls.len() * 8)?;
        let mut staged = vec![];
        let mut admission = Map::new();
        for (site, index) in path.staged {
            if !matches!(exit, Exit::Fault(_)) {
                self.budget.charge(self.entry, 48)?;
                let witness = &self.report.writes[site].paths[index];
                // Observations only grow. Each normal return checks all
                // writes staged on this path, including those in helpers.
                let decision = if witness.observed.len() == path.observed.len() {
                    witness.decision.clone()
                } else {
                    self.decision(site, &path.observed)?
                };
                admission.insert(site, decision);
            }
            self.report.writes[site].paths[index]
                .completions
                .push(self.report.completions.len());
            staged.push(site);
        }
        self.report.completions.push(Completion {
            exit,
            calls: self.calls.clone(),
            choices: path.choices,
            observed: path.observed.into_iter().collect(),
            control: path.control.into_iter().collect(),
            staged,
            admission,
        });
        Ok(())
    }

    fn site(
        &mut self,
        file: &str,
        span: Span,
        field: &str,
        indirect: bool,
    ) -> checked::Result<usize> {
        self.budget.charge(file, 192 + field.len())?;
        let ceiling = match self.fields.get(field) {
            Some(f) if !indirect && scalar(&f.ty) => {
                f.declared_label(true, self.budget, self.entry)?
            }
            _ => DeclaredLabel::RUNTIME,
        };
        let id = self.ceilings.len();
        let origin = self.origin(file, span)?;
        self.report.writes.push(Write {
            at: origin.at,
            calls: origin.calls,
            field: field.into(),
            indirect,
            runtime_ceiling: ceiling.runtime,
            repeated: self.repeated != 0,
            outcome: Outcome::Unreachable,
            paths: vec![],
        });
        self.ceilings.push(ceiling);
        Ok(id)
    }

    fn stage(
        &mut self,
        path: &mut Path,
        site: usize,
        value: Reads,
        destination: Reads,
    ) -> checked::Result<()> {
        self.budget.charge(
            self.entry,
            path.work() + 128 + 8 * (value.len() + destination.len()),
        )?;
        let decision = self.decision(site, &path.observed)?;
        let write = &mut self.report.writes[site];
        path.staged.push((site, write.paths.len()));
        write.paths.push(Witness {
            decision,
            choices: path.choices.clone(),
            observed: path.observed.iter().copied().collect(),
            value: value.into_iter().collect(),
            destination: destination.into_iter().collect(),
            control: path.control.iter().copied().collect(),
            completions: vec![],
        });
        // Distinct boolean bindings can name the same storage.
        if write.indirect
            || self.fields.get(&write.field).is_none_or(|f| {
                !matches!(
                    f.ty,
                    Ty::Number | Ty::String | Ty::Numeric(_) | Ty::Literal(_)
                )
            })
        {
            path.guards.clear();
        }
        Ok(())
    }

    /// Ask the kernel about all available fixed contributors on this path.
    /// A live input can add restrictions. A live ceiling may permit more,
    /// so a fixed part of that ceiling never proves a refusal.
    fn decision(&mut self, site: usize, observed: &Reads) -> checked::Result<Decision> {
        let ceiling = &self.ceilings[site];
        let Some(destination) = ceiling.fixed.as_ref().filter(|_| !ceiling.runtime) else {
            return Ok(Decision::DecidedAtRunTime);
        };
        self.budget.charge(self.entry, 64 * observed.len())?;
        let work = observed
            .iter()
            .fold(1usize, |n, &i| n.saturating_add(self.labels[i].work));
        // Each level of the kernel's balanced join can copy the terms.
        let levels = observed.len().max(1).next_power_of_two().ilog2() as usize;
        self.budget.charge(
            self.entry,
            work.saturating_mul(ceiling.work.saturating_add(1 + levels)),
        )?;
        let mut policies = vec![];
        let mut terms = vec![];
        let mut live = false;
        for &i in observed {
            let label = &self.labels[i];
            live |= label.runtime;
            if let Some(fixed) = &label.fixed {
                terms.push(LabelExpr::Declared(policies.len() as u32));
                policies.push(kernel::DeclaredPolicy::ConfidentialityOnly(fixed));
            }
        }
        let target = LabelExpr::Declared(policies.len() as u32);
        policies.push(kernel::DeclaredPolicy::ConfidentialityOnly(destination));
        let pair = (LabelExpr::Join(&terms), target);
        let result = kernel::check_flows(&policies, &[(&pair.0, &pair.1)]).map_err(|_| {
            Failure::Residual(Residual {
                at: self.report.writes[site].at.clone(),
                reason: "unresolved label",
            })
        })?;
        Ok(match result.as_slice() {
            [FlowVerdict::Allowed] if !live => Decision::Allowed,
            [FlowVerdict::Refused] => Decision::Refused,
            _ => Decision::DecidedAtRunTime,
        })
    }
}
