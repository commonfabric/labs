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

mod data;
mod function;
mod iteration;
mod query;
mod schema;
mod view;
use function::{Binding, Frame, Value};

struct Lower<'a, 'b> {
    graph: Graph<'a, 'b>,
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

fn build(graph: Graph<'_, '_>) -> Result<Option<CompiledPlan>> {
    let req = graph.request;
    let file = &req.entry;
    let error = |rule: &str, msg: String| Error::error(file, rule, msg);
    let reachable = lock::reachable(graph.analysis, file);
    let mut patterns = graph
        .facts
        .calls
        .iter()
        .filter(|((module, _, _), (_, t, _))| {
            reachable.contains(module.as_str()) && matches!(t,Ty::Author(n) if n=="pattern")
        });
    let Some(((module, _, _), (call, _, types))) = patterns.next() else {
        return Ok(None);
    };
    if module != file || patterns.next().is_some() {
        return Err(error("PLAN-19", "use one entry pattern per bundle".into()));
    }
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
    let (body_file, body) = graph.resolved_callback(file, call)?;
    let root = format!("entry#{}", graph.declaration(file, call));
    let state = types[0]
        .fields()
        .cloned()
        .ok_or_else(|| error("PLAN-14", "expected state fields".into()))?;
    let output = types
        .get(1)
        .and_then(Ty::fields)
        .cloned()
        .unwrap_or_default();
    let mut decl = Declarations::default();
    let rows = schema::inventory(&root, &state, &mut decl).map_err(|s| error("PLAN-50", s))?;
    let Some(Expression::ObjectExpression(record)) =
        body.returned().map(Expression::get_inner_expression)
    else {
        return Err(graph.error(
            &body_file,
            body.body.span,
            "PLAN-61",
            "return a record of outputs",
        ));
    };
    let mut outputs = Map::new();
    let mut regions = Map::new();
    let mut lists = Map::new();
    for prop in &record.properties {
        let ObjectPropertyKind::ObjectProperty(p) = prop else {
            return Err(graph.error(&body_file, prop.span(), "PLAN-61", "name each output"));
        };
        let name = if p.computed && graph.author(&body_file, p.key.span(), "UI") {
            "[UI]".into()
        } else if !p.computed
            && let Some(name) = p.key.static_name()
        {
            name.into_owned()
        } else {
            return Err(graph.error(&body_file, p.span, "PLAN-4", "unresolved output key"));
        };
        if outputs.insert(name.clone(), &p.value).is_some() {
            return Err(graph.error(&body_file, p.span, "PLAN-61", "duplicate output"));
        }
        let path = format!("{root}.{name}");
        let verb = output
            .get(&name)
            .is_some_and(|f| matches!(f.ty, Ty::Verb(_)));
        decl.exports
            .push(export_path(req.lock.as_ref(), &path, verb));
        if verb {
            if !output[&name].attributes.is_empty() {
                return Err(graph.error(&body_file, p.span, "PLAN-50", "unsupported verb policy"));
            }
            continue;
        }
        decl.views.push(path.clone());
        if name == "[UI]" {
            decl.templates.push(path.clone());
            let span = p.value.span();
            for ((module, start, end), (call, method, _)) in graph
                .facts
                .calls
                .range((body_file.clone(), span.start, 0)..(body_file.clone(), span.end, 0))
            {
                if matches!(method,Ty::Method(_,name) if name=="map")
                    && matches!(graph.facts.expressions.get(&(module.clone(),*start,*end)),Some(Ty::Array(t,_)) if **t==Ty::View)
                {
                    let list = format!("{path}/list/{}", lists.len());
                    decl.views.push(list.clone());
                    decl.templates.push(list.clone());
                    lists.insert((module.clone(), call.span.start), list);
                }
            }
            let children = graph
                .facts
                .regions
                .range((body_file.clone(), span.start)..(body_file.clone(), span.end));
            for (index, key) in children.enumerate() {
                let arms = [0, 1].map(|tag| format!("{path}/region/{index}/{tag}"));
                decl.templates.extend(arms.iter().cloned());
                regions.insert(key.clone(), arms);
            }
        }
        decl.derived_sites.push(format!("{path}/apply"));
        if let Some(field) = output.get(&name) {
            schema::declare_policies(&path, field, &mut decl)?;
        }
    }
    let mut handlers = vec![];
    let mut sites = Map::new();
    for ((module, start, _), (call, t, ts)) in &graph.facts.calls {
        if !reachable.contains(module.as_str()) || !matches!(t,Ty::Author(n) if n=="handler") {
            continue;
        }
        if let Some(fields) = ts[1].fields() {
            for (name, field) in fields {
                if field
                    .attributes
                    .iter()
                    .any(|attr| state.get(name).is_none_or(|f| !f.attributes.contains(attr)))
                {
                    return Err(graph.error(
                        module,
                        call.span,
                        "PLAN-50",
                        format!("handler and pattern disagree about policies or scope for {name}"),
                    ));
                }
            }
        }
        let name = format!(
            "{}#{}",
            if module == file { "entry" } else { module },
            graph.declaration(module, call)
        );
        decl.handlers.push(name.clone());
        let callback = graph.callback(module, call)?;
        for (key, (site, ty, _)) in graph.facts.calls.range(
            (module.clone(), callback.body.span.start, 0)
                ..(module.clone(), callback.body.span.end, 0),
        ) {
            if matches!(ty,Ty::Method(_,n) if n=="push") && graph.writes(module, site) {
                let target = site
                    .callee
                    .as_member_expression()
                    .and_then(|m| m.object().as_member_expression())
                    .and_then(|m| m.static_property_info())
                    .map(|(_, n)| n)
                    .ok_or_else(|| {
                        graph.error(
                            module,
                            site.span,
                            "PLAN-12",
                            "name the allocated relation directly",
                        )
                    })?;
                let path = format!("{name}/row-create:{target}");
                if decl.derived_sites.contains(&path) {
                    return Err(graph.error(
                        module,
                        site.span,
                        "PLAN-12",
                        "indistinguishable allocation sites, use separate declarations",
                    ));
                }
                decl.derived_sites.push(path.clone());
                sites.insert((key.0.clone(), key.1), path);
            }
        }
        handlers.push(((module.clone(), *start), name, callback, ts.clone()));
    }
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
    let mut l = Lower {
        graph,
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
    let flows = flow::check(&l.plan, l.sinks, l.graph.budget)?;
    let debug = flow::debug(&l.plan, &flows, &l.notices);
    let (artifact, debug_frame) = emit::with_debug(l.plan, debug)
        .map_err(|e| error("PLAN-7", format!("invalid executable: {e:?}")))?;
    Ok(Some(CompiledPlan {
        plan_bytes: artifact.bytes,
        debug_frame,
        plan_hash: artifact.hash.0,
        updated_lock: l.lock,
        diagnostics: l.notices,
        flows,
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
