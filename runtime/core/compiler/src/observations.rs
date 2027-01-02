//! Locates the observations of an emitted bundle. Each occurrence keeps its
//! own debug evidence, even when several declarations share executable bytes.
//! Only the independent verifier can retain a proposed bound. The kernel
//! still checks live labels, grants, integrity and authority.

use std::collections::{BTreeMap as Map, BTreeSet as Set};

use commonfabric_core_ir::plan::*;
use commonfabric_core_verify::{InstalledPlan, PlanRejection, VerifiedPlan};

use crate::{CompiledPlan, Diagnostic, Limits, flow, limits::Budget};

mod instructions;
mod links;
mod origins;
mod queries;

pub use links::{Actual, Application, Substitution};
pub use origins::{Evidence, QueryMatch};

/// The aspect of a result or action that an operand can influence.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Aspect {
    Payload,
    Membership,
    Absence,
    Order,
    Count,
    /// A reference, occurrence, index, key or selected destination.
    Slot,
    Control,
}

/// A direct operand in the containing block or query. Column IDs are scoped
/// to their supplying node. A function includes its verified read summary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Source {
    Value(ValueId),
    Local(LocalId),
    /// The context selector is part of the instruction at this site.
    Context,
    RowField(ValueId, FieldId),
    Function(FunctionId),
    Node(NodeId),
    Column(NodeId, FieldId),
    ArgumentColumn(FieldId),
    Relation(RelationId),
    Index(RelationId, SearchIndexId),
    Field(RelationId, FieldId),
    Input(InputId),
    Parameter(ParameterId),
    Constant(ConstantId),
    Query(QueryId),
    Application(SubPlanUseId),
    Effect(EffectId),
    Policy(PolicyId),
    Grants,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Observation {
    pub aspect: Aspect,
    pub source: Source,
}

/// A seek tests an index and may return multiple rows. Only a point read
/// designates a specific row without observing the rest of the collection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Access {
    Point,
    Seek,
    Scan,
}

#[derive(Debug, Default, Eq, PartialEq)]
pub struct Site {
    pub access: Option<Access>,
    pub observations: Vec<Observation>,
    /// Positions in the containing artifact's original `flows`, in order.
    pub flow_indices: Vec<usize>,
    /// The produced block-local slot, when the instruction has a result.
    pub result: Option<ValueId>,
}

pub type QuerySite = (QueryId, NodeId);

/// Each helper inherits the contexts of all its callers.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Context {
    Query(QuerySite, Aspect),
    Handler(HandlerId),
    Request(EffectId),
    Response(EffectId),
}

/// Comparison of the emitted declaration with the verifier's answer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Bound {
    Dynamic,
    Fallback,
    Retained,
}

#[derive(Debug, Eq, PartialEq)]
pub struct Output {
    pub source: QuerySite,
    pub bound: Bound,
    pub exported: bool,
}

/// One source read can appear in several roles at multiple sinks.
#[derive(Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Origin {
    pub file: String,
    pub start: u32,
    pub length: u32,
}

#[derive(Debug, Eq, PartialEq)]
pub struct Occurrence {
    pub plan: usize,
    pub flow: usize,
    /// Index in the trace selected by `kind` on the original verdict.
    pub index: usize,
    pub kind: InfluenceKind,
    pub span: u32,
    pub function: FunctionId,
    pub input: Option<InputId>,
    pub policy: Option<PolicyId>,
    /// An expanded caller input or policy lives outside the child plan.
    pub inherited: bool,
    /// Candidate operator roles, with the evidence for each association.
    pub queries: Set<QueryMatch>,
}

#[derive(Debug, Eq, PartialEq)]
pub struct PlanReport {
    pub root: String,
    pub plan_hash: [u8; 32],
    pub executable: ExecutablePlan,
    pub debug: DebugInfo,
    pub instructions: Map<InstructionSite, Site>,
    pub flow_sites: Vec<InstructionSite>,
    pub queries: Map<QuerySite, Site>,
    pub contexts: Map<FunctionId, Set<Context>>,
    pub outputs: Map<ViewId, Output>,
    pub applications: Map<SubPlanUseId, Application>,
    pub bounds: Map<LabelTarget, Bound>,
}

#[derive(Debug, Default, Eq, PartialEq)]
pub struct Report {
    /// Dependencies in compiler order, followed by the selected root.
    pub plans: Vec<PlanReport>,
    pub origins: Map<Origin, Vec<Occurrence>>,
    /// Indexes of declarations in the bundle's shared lock namespace.
    pub inputs: Map<InputId, Vec<usize>>,
    pub policies: Map<PolicyId, Vec<usize>>,
    pub work: usize,
}

type Result<T> = std::result::Result<T, Diagnostic>;

/// Rechecks original bytes, imports and debug frames under an independent
/// analysis budget. A malformed bundle or exhausted budget yields no report.
pub fn analyze(compiled: &CompiledPlan, limits: Limits) -> Result<Report> {
    crate::parser_stack("plan", || {
        let limit = limits.work_budget.min(crate::limits::MAX_WORK);
        let mut budget = Budget(limit);
        let mut report = Report::default();
        let mut installed = Vec::<InstalledPlan>::new();
        let mut indices = Map::<PlanHash, Vec<usize>>::new();
        for (root, hash, bytes, frame, flows) in compiled
            .links
            .iter()
            .map(|link| {
                (
                    &link.root,
                    link.plan_hash,
                    &link.plan_bytes,
                    &link.debug_frame,
                    &link.flows,
                )
            })
            .chain([(
                &compiled.root,
                compiled.plan_hash,
                &compiled.plan_bytes,
                &compiled.debug_frame,
                &compiled.flows,
            )])
        {
            // Reserve work for both canonical decodes and the independent
            // verifier. The codec and verifier enforce their own hard limits.
            budget.charge("plan", 256 + root.len() + 2 * bytes.len() + frame.len())?;
            let plan = decode_plan(&[bytes.as_slice(), frame.as_slice()].concat()).map_err(
                |e| match e {
                    CodecError::LimitExceeded => {
                        Diagnostic::error("plan", "D16", "plan decoding limit exceeded")
                    }
                    _ => invalid("invalid plan or debug frame"),
                },
            )?;
            let debug = plan.debug.ok_or_else(|| invalid("missing debug frame"))?;
            let executable = plan.executable;
            let mut imports = Map::new();
            for child in executable.sub_plans.values() {
                if let SubPlanTarget::Plan { hash } = child.target {
                    let index = indices
                        .get(&hash)
                        .and_then(|ids| ids.first())
                        .ok_or_else(|| invalid("missing or unordered import"))?;
                    imports.insert(hash, &installed[*index]);
                }
            }
            let item = InstalledPlan::install_with_imports(
                bytes,
                PlanHash(hash),
                &imports.into_values().collect::<Vec<_>>(),
            )
            .map_err(|e| match e {
                PlanRejection::SizeLimit | PlanRejection::BlockDepth | PlanRejection::TypeDepth => {
                    Diagnostic::error("plan", "D16", "verification limit exceeded")
                }
                _ => invalid("executable failed independent verification"),
            })?;
            let checked = item.verified();
            let index = report.plans.len();
            let mut applications = links::visit(&executable, &indices, &mut budget)?;
            let mut result = PlanReport {
                root: root.clone(),
                plan_hash: hash,
                instructions: instructions::visit(
                    &executable,
                    &mut applications,
                    limits,
                    &mut budget,
                )?,
                queries: queries::visit(&executable, &mut budget)?,
                applications,
                contexts: Map::new(),
                outputs: Map::new(),
                bounds: Map::new(),
                flow_sites: Vec::new(),
                executable,
                debug,
            };
            result.contexts(&mut budget)?;
            result.bounds(&checked, &mut budget)?;
            result.evidence(
                index,
                flows,
                &compiled.updated_lock,
                &mut report.origins,
                &mut budget,
            )?;
            for &id in result.executable.inputs.keys() {
                report.inputs.entry(id).or_default().push(index);
            }
            for &id in result.executable.policies.keys() {
                report.policies.entry(id).or_default().push(index);
            }
            report.plans.push(result);
            indices.entry(PlanHash(hash)).or_default().push(index);
            installed.push(item);
        }
        // Caller declarations can follow the child in dependency order.
        for read in report.origins.values().flatten() {
            budget.charge("plan", 16)?;
            if read
                .input
                .is_some_and(|id| !report.inputs.contains_key(&id))
                || read
                    .policy
                    .is_some_and(|id| !report.policies.contains_key(&id))
            {
                return Err(invalid("unknown input or policy in source evidence"));
            }
        }
        report.work = limit - budget.0;
        Ok(report)
    })?
}

fn invalid(message: &str) -> Diagnostic {
    Diagnostic::error("plan", "PLAN-7", message)
}

impl PlanReport {
    fn bounds(&mut self, checked: &VerifiedPlan<'_>, budget: &mut Budget) -> Result<()> {
        let classify = |claim: &LabelExpr, answer: Option<LabelExpr>| {
            if *claim == LabelExpr::Dynamic {
                Bound::Dynamic
            } else if answer.as_ref() == Some(claim) {
                Bound::Retained
            } else {
                Bound::Fallback
            }
        };
        for (target, claim) in &self.executable.labels {
            budget.charge(&self.root, 64)?;
            self.bounds
                .insert(target.clone(), classify(claim, checked.site_label(target)));
        }
        for (&view, def) in &self.executable.views {
            budget.charge(&self.root, 64)?;
            self.outputs.insert(
                view,
                Output {
                    source: (def.query, self.executable.queries[&def.query].output.node),
                    exported: self.executable.interface.outputs.contains_key(&view),
                    bound: classify(&def.label, checked.view_label(view)),
                },
            );
        }
        Ok(())
    }

    fn contexts(&mut self, budget: &mut Budget) -> Result<()> {
        // Walk the verified call graph once for each distinct use. A shared
        // helper may filter one query and project the payload of another.
        let mut pending = Vec::new();
        budget.charge(
            "plan",
            24 * (self.executable.handlers.len() + 2 * self.executable.effects.len()),
        )?;
        for (&site, node) in &self.queries {
            for observation in &node.observations {
                if let Source::Function(id) = observation.source {
                    budget.charge("plan", 24)?;
                    pending.push((id, Context::Query(site, observation.aspect)));
                }
            }
        }
        for (&id, handler) in &self.executable.handlers {
            pending.push((handler.function, Context::Handler(id)));
        }
        for (&id, effect) in &self.executable.effects {
            pending.push((effect.request, Context::Request(id)));
            let receiver = self.executable.handlers[&effect.receiver].function;
            pending.push((receiver, Context::Response(id)));
        }
        while let Some((id, context)) = pending.pop() {
            budget.charge(&self.root, 48)?;
            if self.contexts.entry(id).or_default().insert(context) {
                let calls = &self.executable.functions[id.0 as usize].calls;
                budget.charge(&self.root, 24 * calls.len())?;
                pending.extend(calls.iter().map(|&call| (call, context)));
            }
        }
        Ok(())
    }

    fn evidence(
        &mut self,
        plan: usize,
        flows: &[flow::Verdict],
        lock: &crate::PlanLock,
        origins: &mut Map<Origin, Vec<Occurrence>>,
        budget: &mut Budget,
    ) -> Result<()> {
        let mismatch = || invalid("source evidence disagrees with the debug frame");
        let mut distinct = 0;
        for (flow, verdict) in flows.iter().enumerate() {
            budget.charge(&self.root, 64 + 4 * verdict.block_path.len())?;
            let key = InstructionSite {
                function: FunctionId(verdict.function),
                block_path: verdict.block_path.clone(),
                instruction: verdict.instruction,
            };
            let target = self.instructions.get_mut(&key).ok_or_else(mismatch)?;
            distinct += usize::from(target.flow_indices.is_empty());
            target.flow_indices.push(flow);
            let uses = self.consumers(flow, key.function, budget)?;
            let reads = self.debug.influences.get(&key).ok_or_else(mismatch)?;
            let mut evidence = reads.iter();
            for (kind, trace) in [
                (InfluenceKind::Value, &verdict.value),
                (InfluenceKind::Branch, &verdict.branch),
                (InfluenceKind::Destination, &verdict.destination),
            ] {
                for (index, read) in trace.iter().enumerate() {
                    budget.charge(&self.root, 128 + read.file.len())?;
                    let debug = evidence.next().ok_or_else(mismatch)?;
                    let span = self
                        .debug
                        .spans
                        .get(debug.span as usize)
                        .ok_or_else(mismatch)?;
                    if debug.kind != kind
                        || self.debug.files.get(span.file as usize) != Some(&read.file)
                        || span.start != read.start
                        || span.length != read.length
                    {
                        return Err(mismatch());
                    }
                    if read.function as usize >= self.executable.functions.len() {
                        return Err(mismatch());
                    }
                    let input = read.input.map(InputId);
                    let policy = read.policy.map(PolicyId);
                    let inherited = input
                        .is_some_and(|id| !self.executable.inputs.contains_key(&id))
                        || policy.is_some_and(|id| !self.executable.policies.contains_key(&id));
                    let origin = Origin {
                        file: read.file.clone(),
                        start: read.start,
                        length: read.length,
                    };
                    origins.entry(origin).or_default().push(Occurrence {
                        plan,
                        flow,
                        index,
                        kind: kind.clone(),
                        span: debug.span,
                        function: FunctionId(read.function),
                        input,
                        policy,
                        inherited,
                        queries: uses.matches(self, lock, read, budget)?,
                    });
                }
            }
            if evidence.next().is_some() {
                return Err(mismatch());
            }
            self.flow_sites.push(key);
        }
        if self.debug.influences.len() != distinct {
            return Err(mismatch());
        }
        Ok(())
    }
}

struct Recorder<'a> {
    site: &'a mut Site,
    budget: &'a mut Budget,
}

impl Recorder<'_> {
    fn observe(&mut self, aspect: Aspect, source: Source) -> Result<()> {
        self.budget.charge("plan", 32)?;
        self.site.observations.push(Observation { aspect, source });
        Ok(())
    }

    fn aspects(&mut self, source: Source, aspects: &[Aspect]) -> Result<()> {
        for &aspect in aspects {
            self.observe(aspect, source)?;
        }
        Ok(())
    }
}
