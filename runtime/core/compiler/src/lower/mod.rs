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

mod function;
mod query;
mod schema;
mod view;
use function::{Binding, Frame, Value};

struct Lower<'a, 'b> {
    graph: Graph<'a, 'b>,
    plan: ExecutablePlan,
    lock: PlanLock,
    state: Map<String, Slot>,
    handlers: Map<(String, u32), HandlerId>,
    events: Map<HandlerId, Map<String, FieldId>>,
    sinks: Vec<Sink>,
    notices: Vec<Error>,
    active: Set<Key>,
    sites: Map<(String, u32), String>,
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
    let mut patterns = graph
        .facts
        .calls
        .iter()
        .filter(|(_, (_, t, _))| matches!(t,Ty::Author(n) if n=="pattern"));
    let Some(((module, _, _), (call, _, types))) = patterns.next() else {
        return Ok(None);
    };
    if module != file || patterns.next().is_some() {
        return Err(error("PLAN-19", "use one entry pattern per bundle".into()));
    }
    if let Some((module, start)) = graph.facts.decorated_records.first() {
        return Err(Error::at(
            module,
            &req.modules[module],
            *start as usize,
            "PLAN-50",
            "apply policies and scope to individual fields",
        ));
    }
    let body = graph.callback(file, call)?;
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
            file,
            body.body.span,
            "PLAN-61",
            "return a record of outputs",
        ));
    };
    let mut outputs = Map::new();
    for prop in &record.properties {
        let ObjectPropertyKind::ObjectProperty(p) = prop else {
            return Err(graph.error(file, prop.span(), "PLAN-61", "name each output"));
        };
        let name = if p.computed && graph.author(file, p.key.span(), "UI") {
            "[UI]".into()
        } else if !p.computed
            && let Some(name) = p.key.static_name()
        {
            name.into_owned()
        } else {
            return Err(graph.error(file, p.span, "PLAN-4", "unresolved output key"));
        };
        if outputs.insert(name.clone(), &p.value).is_some() {
            return Err(graph.error(file, p.span, "PLAN-61", "duplicate output"));
        }
        let path = format!("{root}.{name}");
        decl.exports.push(path.clone());
        if output
            .get(&name)
            .is_some_and(|f| matches!(f.ty, Ty::Verb(_)))
        {
            if !output[&name].attributes.is_empty() {
                return Err(graph.error(file, p.span, "PLAN-50", "unsupported verb policy"));
            }
            continue;
        }
        decl.views.push(path.clone());
        if name == "[UI]" {
            decl.templates.push(path.clone())
        }
        decl.derived_sites.push(format!("{path}/apply"));
        if let Some(field) = output.get(&name) {
            schema::declare_policies(&path, field, &mut decl)?;
        }
    }
    let mut handlers = vec![];
    let mut sites = Map::new();
    for ((module, start, _), (call, t, ts)) in &graph.facts.calls {
        if !matches!(t,Ty::Author(n) if n=="handler") {
            continue;
        }
        if let Some(fields) = ts[1].fields() {
            for (name, field) in fields {
                if !field.attributes.is_empty()
                    && state
                        .get(name)
                        .is_none_or(|f| f.attributes != field.attributes)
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
    let (lock, _) = req
        .lock_mode
        .reconcile(req.lock.as_ref(), &lineage, &decl, Map::new())
        .map_err(|e| error("PLAN-11", format!("{e:?}")))?;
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
        handlers: Map::new(),
        events: Map::new(),
        sinks: vec![],
        notices: vec![],
        active: Set::new(),
        sites,
    };
    l.schema(&root, rows)?;
    for (key, name, callback, ts) in handlers {
        l.graph.budget.charge(&key.0, 128 * (1 + l.state.len()))?;
        let id = HandlerId(l.lock.handlers.active[&name]);
        l.handler(&key.0, id, callback, &ts)?;
        l.handlers.insert(key, id);
    }
    l.outputs(file, body, &root, outputs, &output)?;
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
