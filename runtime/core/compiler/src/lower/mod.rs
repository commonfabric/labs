//! Builds the plan from resolved declarations. Durable IDs are assigned
//! before emitting references to them, including event and output bindings.

use crate::{
    CompiledPlan, Diagnostic as Error, PlanLock, Severity,
    ast_lib::ast::*,
    emit,
    flow::{self, Influence, Sink, Trace},
    lock::{self, Declarations},
    resolve::{Body, Graph, Result},
    spans::{GetSpan, Span},
    types::{Field, Fields, Key, Ty},
};
use commonfabric_core_ir::plan::*;
use std::collections::{BTreeMap as Map, BTreeSet as Set};

mod composition;
mod data;
mod function;
mod iteration;
mod query;
mod schema;
mod view;
use crate::LinkedPlan;
use commonfabric_core_verify::InstalledPlan;
use composition::{Application, Pattern, declarations, entry, order};
use function::{Binding, Frame, Value};

// Input flows travel from callers to children. Hashes become available
// in the other direction, after the child passes verification.
struct PendingUse {
    site: SiteId,
    target: String,
    bindings: Map<InputId, commonfabric_core_ir::plan::Binding>,
    mode: SubPlanMode,
}

struct Lower<'a, 'b> {
    graph: Graph<'a, 'b>,
    applications: Map<u32, Application>,
    pending: Map<SubPlanUseId, PendingUse>,
    arguments: Map<InputId, Trace>,
    providers: schema::Providers,
    plan: ExecutablePlan,
    lock: PlanLock,
    state: Map<String, Slot>,
    names: Map<TypeId, Vec<String>>,
    variants: Map<TypeId, Vec<Ty>>,
    row_types: Map<Key, (TypeId, Fields)>,
    handlers: Map<(String, u32), HandlerId>,
    events: Map<HandlerId, Map<String, FieldId>>,
    sinks: Vec<Sink>,
    notices: Vec<Error>,
    active: Set<Key>,
    sites: Map<(String, u32), String>,
    lists: Map<(String, u32), String>,
    projection: Option<(Frame, Vec<Parameter>)>,
    regions: Map<(String, u32), [String; 2]>,
}

struct Slot {
    explicit_ref: bool,
    input: InputId,
    writable: Option<InputId>,
    relation: RelationId,
    field: Option<FieldId>,
}

fn field_type(ty: TypeId) -> FieldType {
    FieldType {
        ty,
        optional: false,
        requires_integrity: None,
    }
}
// Keep unqualified names when replaying a lock that already assigned them.
fn export_path(lock: Option<&PlanLock>, path: &str, verb: bool) -> String {
    if lock.is_some_and(|l| l.exports.active.contains_key(path)) {
        path.into()
    } else if verb {
        format!("verb:{path}")
    } else {
        format!("output:{path}")
    }
}

fn export(name: &str) -> ExportName {
    ExportName {
        current: name.into(),
        former: Default::default(),
    }
}
fn work(scans: PlanKeys<RelationId>) -> WorkCounts {
    WorkCounts {
        rows_returned: false,
        changes_since_read: false,
        relations_scanned: scans,
        reference_hops: 0,
        other_spaces: 0,
        first_result_round_trips: 0,
    }
}

pub(crate) fn compile(graph: Graph<'_, '_>) -> Result<Option<CompiledPlan>> {
    let file = graph.request.entry.clone();
    build(graph).map_err(|mut error| {
        if error.file.is_empty() {
            error.file = file
        }
        error
    })
}

fn build(mut graph: Graph<'_, '_>) -> Result<Option<CompiledPlan>> {
    let req = graph.request;
    let file = &req.entry;
    let error = |rule: &str, msg: String| Error::error(file, rule, msg);
    let reachable = lock::reachable(graph.analysis, file);
    if let Some((module, start)) = graph
        .facts
        .decorated_records
        .iter()
        .find(|(module, _)| reachable.contains(module.as_str()))
    {
        return Err(Error::at(
            module,
            &req.modules[module],
            *start as usize,
            "PLAN-50",
            "apply policies and scope to individual fields",
        ));
    }
    let mut decl = Declarations::default();
    let mut patterns = declarations(&mut graph, &reachable, &mut decl)?;
    if patterns.is_empty() {
        return Ok(None);
    }
    let selected = entry(&graph, &patterns)?;
    let sequence = order(&patterns, &selected)?;
    composition::storage(&mut patterns, &sequence, &mut decl)?;
    let lineage = req
        .lock
        .as_ref()
        .map(|l| l.lineage.clone())
        .unwrap_or_else(|| lock::default_lineage(graph.analysis, file));
    for name in &mut decl.policies {
        if let Some(path) = name.strip_suffix(":Confidential") {
            *name = schema::policy_path(req.lock.as_ref(), path, "Confidential");
        }
    }
    let (lock, _) = req
        .lock_mode
        .reconcile(req.lock.as_ref(), &lineage, &decl, Map::new())
        .map_err(|e| {
            let message = match e {
                lock::LockError::Changes(diff) => format!(
                    "lock differs by {} additions and {} retirements",
                    diff.added.len(),
                    diff.retired.len()
                ),
                lock::LockError::Ambiguous(scope) => {
                    format!("confirm renames or retirements in {scope}")
                }
                lock::LockError::Invalid(reason) => reason,
            };
            error("PLAN-11", message)
        })?;
    let mut bytes = [0; 32];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = u8::from_str_radix(&lineage[2 * i..2 * i + 2], 16)
            .map_err(|_| error("PLAN-11", "invalid lineage".into()))?
    }
    let mut lock = lock;
    let mut lowered = vec![];
    let mut inputs = Map::<InputId, Trace>::new();
    let mut policies = Map::new();
    let mut providers = schema::Providers::default();
    for root in sequence.into_iter().rev() {
        let Pattern {
            body_file,
            body,
            rows,
            handlers,
            sites,
            regions,
            lists,
            outputs,
            output,
            applications,
            ..
        } = patterns.remove(&root).unwrap();
        let mut l = Lower {
            graph,
            applications,
            pending: Map::new(),
            arguments: Map::new(),
            providers,
            plan: emit::new_plan(LineageId(bytes)),
            lock,
            state: Map::new(),
            names: Map::new(),
            variants: Map::new(),
            row_types: Map::new(),
            handlers: Map::new(),
            events: Map::new(),
            sinks: vec![],
            notices: vec![],
            active: Set::new(),
            sites,
            regions,
            lists,
            projection: None,
        };
        for (key, name, _, _) in &handlers {
            l.handlers
                .insert(key.clone(), HandlerId(l.lock.handlers.active[name]));
        }
        l.schema(&root, rows)?;
        for (key, name, callback, ts) in handlers {
            l.graph.budget.charge(&key.0, 128 * (1 + l.state.len()))?;
            let id = HandlerId(l.lock.handlers.active[&name]);
            l.handler(&key.0, id, callback, &ts)?;
        }
        l.outputs(&body_file, body, &root, outputs, &output)?;
        if let Some((&start, _)) = l.applications.first_key_value() {
            return Err(l.graph.error(
                &body_file,
                Span::new(start, start),
                "PLAN-61",
                "mount the child view at its application site",
            ));
        }
        policies.extend(l.plan.policies.clone());
        let flows = flow::check(&policies, l.sinks, &inputs, l.graph.budget)?;
        for (id, mut trace) in l.arguments {
            flow::expand(&mut trace, &inputs, l.graph.budget)?;
            inputs.entry(id).or_default().extend(trace);
        }
        graph = l.graph;
        lock = l.lock;
        providers = l.providers;
        lowered.push((root, l.plan, l.pending, flows, l.notices));
    }

    let mut links = vec![];
    let mut installed = Map::<String, InstalledPlan>::new();
    let mut primary = None;
    for (root, mut plan, pending, flows, diagnostics) in lowered.into_iter().rev() {
        let mut targets = Set::new();
        for (id, child) in pending {
            let hash = installed[&child.target].verified().hash();
            targets.insert(child.target);
            plan.sub_plans.insert(
                id,
                SubPlanUse {
                    site: child.site,
                    target: SubPlanTarget::Plan { hash },
                    mode: child.mode,
                    bindings: child.bindings,
                },
            );
        }
        let imports = targets
            .iter()
            .map(|name| &installed[name])
            .collect::<Vec<_>>();
        let debug = flow::debug(&plan, &flows, &diagnostics);
        let (artifact, debug_frame) = emit::with_debug(plan, debug, &imports)
            .map_err(|e| error("PLAN-7", format!("invalid executable: {e:?}")))?;
        let result = LinkedPlan {
            root: root.clone(),
            plan_bytes: artifact.bytes,
            debug_frame,
            plan_hash: artifact.hash.0,
            diagnostics,
            flows,
        };
        if root == selected {
            primary = Some(result);
        } else {
            let child =
                InstalledPlan::install_with_imports(&result.plan_bytes, artifact.hash, &imports)
                    .map_err(|e| error("PLAN-7", format!("invalid library plan: {e:?}")))?;
            installed.insert(root, child);
            links.push(result);
        }
    }
    let primary = primary.unwrap();
    Ok(Some(CompiledPlan {
        root: primary.root,
        plan_bytes: primary.plan_bytes,
        debug_frame: primary.debug_frame,
        plan_hash: primary.plan_hash,
        updated_lock: lock,
        diagnostics: primary.diagnostics,
        flows: primary.flows,
        links,
    }))
}

impl Lower<'_, '_> {
    fn ty(&mut self, t: TypeDef) -> TypeId {
        if let Some(i) = self.plan.types.iter().position(|x| *x == t) {
            return TypeId(i as u32);
        }
        let id = TypeId(self.plan.types.len() as u32);
        self.plan.types.push(t);
        id
    }

    fn constant(&mut self, ty: TypeId, value: Literal) -> ConstantId {
        let c = Constant::Value { ty, value };
        if let Some(i) = self.plan.constants.iter().position(|x| *x == c) {
            return ConstantId(i as u32);
        }
        let id = ConstantId(self.plan.constants.len() as u32);
        self.plan.constants.push(c);
        id
    }

    fn notice(&mut self, file: &str, span: Span, rule: &str, message: &str) {
        let mut d = self.graph.error(file, span, rule, message);
        d.severity = Severity::Notice;
        self.notices.push(d);
    }
}
mod search;
