//! Collects durable declarations across the bundle before linking plan hashes.

use super::*;
use crate::frontend::Origin;

pub(super) struct Application {
    pub site: String,
    pub target: String,
    pub inputs: Fields,
    pub handler_fields: Set<String>,
    pub has_view: bool,
}

type Handler<'a> = ((String, u32), String, Body<'a>, Vec<Ty>);

pub(super) struct Pattern<'a> {
    pub body_file: String,
    pub body: Body<'a>,
    pub rows: Vec<schema::Row>,
    pub state: Fields,
    pub handlers: Vec<Handler<'a>>,
    pub sites: Map<(String, u32), String>,
    pub lists: Map<(String, u32), String>,
    pub regions: Map<(String, u32), Vec<[String; 2]>>,
    pub applications: Map<u32, Application>,
    pub output: Fields,
    pub outputs: Map<String, &'a Expression<'a>>,
}

fn path(graph: &Graph, module: &str, call: &CallExpression) -> String {
    let scope = if module == graph.request.entry {
        "entry"
    } else {
        module
    };
    format!("{scope}#{}", graph.declaration(module, call))
}

/// Selects an explicit default or the unique top-level entry.
pub(super) fn entry(graph: &Graph, patterns: &Map<String, Pattern>) -> Result<String> {
    let file = &graph.request.entry;
    if patterns.contains_key("entry#default") {
        return Ok("entry#default".into());
    }
    if let Some(Origin::Local(module, id)) = graph.exports[file].names.get("default")
        && let Some(Expression::CallExpression(c)) = graph.initializer(&(module.clone(), *id))
    {
        let root = path(graph, module, c);
        if patterns.contains_key(&root) {
            return Ok(root);
        }
    }
    let targets = patterns
        .values()
        .flat_map(|p| p.applications.values().map(|a| &a.target))
        .collect::<Set<_>>();
    let mut roots = patterns
        .keys()
        .filter(|n| n.starts_with("entry#") && !targets.contains(n));
    if let Some(root) = roots.next()
        && roots.next().is_none()
    {
        return Ok(root.clone());
    }
    Err(Error::error(
        file,
        "PLAN-19",
        "export the entry pattern as default",
    ))
}

/// Orders imports before consumers, including library declarations outside the entry's UI.
pub(super) fn order(patterns: &Map<String, Pattern>, selected: &str) -> Result<Vec<String>> {
    let mut done = Set::new();
    let mut sequence = vec![];
    while sequence.len() < patterns.len() {
        let before = sequence.len();
        for (name, p) in patterns {
            if !done.contains(name) && p.applications.values().all(|a| done.contains(&a.target)) {
                done.insert(name.clone());
                sequence.push(name.clone());
            }
        }
        if sequence.len() == before {
            return Err(Error::error(
                "",
                "PLAN-4",
                "unresolved or recursive child pattern",
            ));
        }
    }
    if patterns
        .values()
        .any(|p| p.applications.values().any(|a| a.target == selected))
    {
        return Err(Error::error(
            "",
            "PLAN-19",
            "entry cannot be a library dependency",
        ));
    }
    Ok(sequence)
}

pub(super) fn declarations<'a>(
    graph: &mut Graph<'a, '_>,
    reachable: &Set<&str>,
    decl: &mut Declarations,
) -> Result<Map<String, Pattern<'a>>> {
    let req = graph.request;
    let file = &req.entry;
    let error = |rule: &str, msg: String| Error::error(file, rule, msg);
    let mut patterns = Map::new();
    let mut application_sites = Set::new();
    let calls = graph
        .facts
        .calls
        .iter()
        .filter(|((module, _, _), (_, t, _))| {
            reachable.contains(module.as_str()) && matches!(t,Ty::Author(n) if n=="pattern")
        })
        .collect::<Vec<_>>();
    let multiple = calls.len() > 1;
    // Each pattern inspects handler references and enclosing map calls.
    graph.budget.charge(
        file,
        graph
            .facts
            .calls
            .len()
            .saturating_mul(calls.len() + graph.facts.applications.len()),
    )?;
    for ((module, _, _), (call, _, types)) in calls {
        let root = path(graph, module, call);
        let (body_file, body) = graph.resolved_callback(module, call)?;

        let mut state = types[0]
            .fields()
            .cloned()
            .ok_or_else(|| error("PLAN-14", "expected state fields".into()))?;
        let output = types
            .get(1)
            .and_then(Ty::fields)
            .cloned()
            .unwrap_or_default();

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
                    return Err(graph.error(
                        &body_file,
                        p.span,
                        "PLAN-50",
                        "unsupported verb policy",
                    ));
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
                        && matches!(graph.facts.expressions.get(&(module.clone(),*start,*end)),Some(Ty::Array(t,_)) if matches!(&**t,Ty::View|Ty::Instance(_)))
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
                for (index, (key, &count)) in children.enumerate() {
                    let mut nodes = Vec::new();
                    for node in 0..count {
                        let mut site = format!("{path}/region/{index}");
                        if node > 0 {
                            site.push_str(&format!("/{node}"));
                        }
                        let arms = [0, 1].map(|tag| format!("{site}/{tag}"));
                        decl.templates.extend(arms.iter().cloned());
                        nodes.push(arms);
                    }
                    regions.insert(key.clone(), nodes);
                }
            }
            decl.derived_sites.push(format!("{path}/apply"));
            if let Some(field) = output.get(&name) {
                // A direct export shares the stored column's write policy.
                // Output lowering checks the lexical binding before publication.
                let mut output = field.clone();
                for attr in &field.attributes {
                    if schema::write_attribute(&attr.0) {
                        let column = state.get_mut(&name).ok_or_else(|| {
                            graph.error(
                                &body_file,
                                p.span,
                                "PLAN-50",
                                "write policy requires a stored field",
                            )
                        })?;
                        if !column.attributes.contains(attr) {
                            column.attributes.push(attr.clone());
                        }
                    }
                }
                output
                    .attributes
                    .retain(|(role, _)| !schema::write_attribute(role));
                schema::declare_policies(&path, &output, decl)?;
            }
        }
        let mut applications = Map::new();
        let span = body.body.span;
        for ((_, start), key) in graph
            .facts
            .applications
            .range((body_file.clone(), span.start)..(body_file.clone(), span.end))
        {
            let Some(Expression::CallExpression(target)) = graph.initializer(key) else {
                return Err(graph.error(
                    &body_file,
                    Span::new(*start, *start),
                    "PLAN-4",
                    "expected a declared child pattern",
                ));
            };
            let inputs = graph
                .facts
                .calls
                .get(&(key.0.clone(), target.span.start, target.span.end))
                .and_then(|(_, _, ts)| ts.first())
                .and_then(Ty::fields)
                .cloned()
                .ok_or_else(|| {
                    graph.error(
                        &body_file,
                        Span::new(*start, *start),
                        "PLAN-4",
                        "unresolved pattern inputs",
                    )
                })?;
            let target = path(graph, &key.0, target);
            // Different named projections of one relation own distinct slots.
            // Moving one list must leave the other application's identity alone.
            let mut owner = String::new();
            for ((module, begin, end), (call, _, _)) in graph
                .facts
                .calls
                .range((body_file.clone(), span.start, 0)..(body_file.clone(), *start, u32::MAX))
            {
                if *end > *start
                    && lists.contains_key(&(module.clone(), *begin))
                    && let Some(member) = call.callee.as_member_expression()
                {
                    let name = match member.object().get_inner_expression() {
                        Expression::Identifier(id) => Some(id.name.as_str()),
                        Expression::StaticMemberExpression(m) => Some(m.property.name.as_str()),
                        _ => None,
                    };
                    if let Some(name) = name {
                        owner.push_str(&format!("/map:{name}"));
                    }
                }
            }
            if let Some((_, (call, _, _))) = graph
                .facts
                .calls
                .range((body_file.clone(), *start, 0)..=(body_file.clone(), *start, u32::MAX))
                .find(|(_, (_, ty, _))| matches!(ty, Ty::Pattern(..)))
            {
                let name = graph.declaration(&body_file, call);
                if name != "default" {
                    owner.push_str(&format!("/const:{name}"));
                }
            }
            if let Some(suffix) = graph.facts.instance_sites.get(&(body_file.clone(), *start)) {
                owner.push_str(suffix);
            }
            let site = format!("{root}{owner}/apply:{target}");
            if !application_sites.insert(site.clone()) {
                return Err(graph.error(
                    &body_file,
                    Span::new(*start, *start),
                    "PLAN-12",
                    "indistinguishable applications, use separate declarations",
                ));
            }
            decl.derived_sites.push(site.clone());
            applications.insert(
                *start,
                Application {
                    has_view: false,
                    handler_fields: Set::new(),
                    site,
                    target,
                    inputs,
                },
            );
        }
        let used = graph.sources[body_file.as_str()]
            .refs
            .range(span.start..span.end)
            .filter_map(|(_, symbol)| {
                let key = match graph.sources[body_file.as_str()].origins.get(symbol) {
                    Some(crate::frontend::Origin::Local(module, id)) => (module.clone(), *id),
                    _ => (body_file.clone(), *symbol),
                };
                Some((key.0.clone(), graph.initializer(&key)?.span().start))
            })
            .collect::<Set<_>>();
        let mut handlers = vec![];
        let mut sites = Map::new();
        let mut requests = 0;
        for ((module, start, _), (call, op, _)) in graph
            .facts
            .calls
            .range((body_file.clone(), span.start, 0)..(body_file.clone(), span.end, 0))
        {
            if let Ty::Author(name) = op
                && matches!(
                    name.as_str(),
                    "embed"
                        | "generateText"
                        | "generateObject"
                        | "fetchText"
                        | "fetchJson"
                        | "fetch"
                        | "llmDialog"
                )
            {
                let path = format!("{root}/request/{requests}");
                requests += 1;
                decl.derived_sites.push(path.clone());
                decl.relations.push((path.clone(), vec![]));
                decl.handlers
                    .extend([path.clone(), format!("{path}/receive")]);
                decl.views.push(path.clone());
                if name != "embed" {
                    decl.exports.push(format!("response:{path}"));
                }
                if name == "llmDialog" {
                    decl.handlers.extend([
                        format!("{path}/add"),
                        format!("{path}/stop"),
                        format!("{path}/append"),
                        format!("{path}/cancel"),
                        format!("{path}/clear"),
                        format!("{path}/reset"),
                    ]);
                }
                sites.insert((module.clone(), *start), path);
            }
            // Signed slices reserve a site so later allocations keep stable paths.
            if matches!(op,Ty::Method(_,name) if name=="slice")
                && call.arguments.iter().any(
                    |arg| matches!(arg,Argument::UnaryExpression(u) if u.operator.as_str()=="-"),
                )
            {
                let path = format!("{root}/slice/{}", sites.len());
                decl.derived_sites.push(path.clone());
                sites.insert((module.clone(), *start), path);
            }
            if matches!(op, Ty::Author(name) if name == "nearest") {
                let path = format!("{root}/nearest/{}", sites.len());
                decl.derived_sites.push(path.clone());
                sites.insert((module.clone(), *start), path);
            }
        }
        for ((module, start, _), (call, t, ts)) in &graph.facts.calls {
            if !reachable.contains(module.as_str()) || !matches!(t,Ty::Author(n) if n=="handler") {
                continue;
            }
            if multiple && !used.contains(&(module.clone(), *start)) {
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
                            format!(
                                "handler and pattern disagree about policies or scope for {name}"
                            ),
                        ));
                    }
                }
            }
            let name = format!(
                "{}#{}",
                if module == file { "entry" } else { module },
                graph.declaration(module, call)
            );
            let fresh = !decl.handlers.contains(&name);
            if fresh {
                decl.handlers.push(name.clone());
            }
            let callback = graph.callback(module, call)?;
            for (key, (site, ty, _)) in graph.facts.calls.range(
                (module.clone(), callback.body.span.start, 0)
                    ..(module.clone(), callback.body.span.end, 0),
            ) {
                if matches!(ty,Ty::Author(n) if n=="fetch") {
                    let path = format!(
                        "{name}/fetch/{}",
                        sites
                            .values()
                            .filter(|s| s.starts_with(&format!("{name}/fetch/")))
                            .count()
                    );
                    if fresh {
                        decl.relations.push((path.clone(), vec![]));
                        decl.handlers.push(format!("{path}/receive"));
                        decl.derived_sites.push(path.clone());
                    }
                    sites.insert((key.0.clone(), key.1), path);
                }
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
                    if sites.values().any(|s| s == &path) {
                        return Err(graph.error(
                            module,
                            site.span,
                            "PLAN-12",
                            "indistinguishable allocation sites, use separate declarations",
                        ));
                    }
                    if fresh {
                        decl.derived_sites.push(path.clone());
                    }
                    sites.insert((key.0.clone(), key.1), path);
                }
            }
            handlers.push(((module.clone(), *start), name, callback, ts.clone()));
        }

        let pattern = Pattern {
            body_file,
            body,
            state,
            rows: vec![],
            handlers,
            sites,
            lists,
            regions,
            applications,
            output,
            outputs,
        };
        if patterns.insert(root, pattern).is_some() {
            return Err(graph.error(
                module,
                call.span,
                "PLAN-12",
                "give each pattern a separate declaration",
            ));
        }
    }
    let interfaces = patterns
        .iter()
        .map(|(root, p)| {
            let fields = p
                .handlers
                .iter()
                .filter(|(_, _, body, _)| body.params.items.len() > 1)
                .filter_map(|(_, _, _, args)| args[1].fields())
                .flat_map(|fields| fields.keys().cloned())
                .collect::<Set<_>>();
            (root.clone(), (p.outputs.contains_key("[UI]"), fields))
        })
        .collect::<Map<_, _>>();
    for pattern in patterns.values_mut() {
        for app in pattern.applications.values_mut() {
            let Some((view, fields)) = interfaces.get(&app.target) else {
                return Err(error("PLAN-4", "missing pattern declaration".into()));
            };
            app.has_view = *view;
            app.handler_fields.clone_from(fields);
        }
    }
    Ok(patterns)
}

/// Allocates storage from parents to children, then hands emission the reverse order.
pub(super) fn storage(
    patterns: &mut Map<String, Pattern>,
    sequence: &[String],
    decl: &mut Declarations,
    facts: &crate::types::Facts,
) -> Result<()> {
    let mut owners = Map::<String, schema::Owners>::new();
    for root in sequence.iter().rev() {
        let pattern = patterns.get_mut(root).unwrap();
        let sources = owners.remove(root).unwrap_or_default();
        let needs_owner = pattern.applications.keys().any(|&start| {
            facts
                .instance_args
                .contains_key(&(pattern.body_file.clone(), start))
        });
        pattern.rows = schema::inventory(&sources, root, &pattern.state, decl, needs_owner)
            .map_err(|message| Error::error(&pattern.body_file, "PLAN-50", message))?;
        for app in pattern.applications.values() {
            owners
                .entry(app.target.clone())
                .or_default()
                .inherit(&pattern.rows);
        }
    }
    Ok(())
}

impl<'a> Lower<'a, '_> {
    /// Projects a pure library result in the caller's query. The library plan
    /// remains independently installed, and the caller retains the arguments'
    /// source influences while evaluating the result.
    pub(super) fn library_call(
        &mut self,
        f: &mut Frame,
        c: &'a CallExpression<'a>,
    ) -> Result<Value> {
        use commonfabric_core_ir::plan::Binding as Capture;
        if !f.pure {
            return Err(f.fail("apply the pattern in a derived value"));
        }
        let key = self
            .graph
            .facts
            .applications
            .get(&(f.file.clone(), c.span.start))
            .ok_or_else(|| f.fail("expected a static library pattern"))?;
        let Some(Expression::CallExpression(decl)) = self.graph.initializer(key) else {
            return Err(f.fail("expected a pattern declaration"));
        };
        let (file, body) = self.graph.resolved_callback(&key.0, decl)?;
        let [param] = body.params.items.as_slice() else {
            return Err(f.fail("use a pure library with one input record"));
        };
        let Some(Expression::ObjectExpression(record)) = c
            .arguments
            .first()
            .and_then(Argument::as_expression)
            .map(Expression::get_inner_expression)
        else {
            return Err(f.fail("pass an input record"));
        };
        let app = self
            .applications
            .remove(&c.span.start)
            .ok_or_else(|| f.fail("bind the library result to a constant"))?;
        let mut captures = Map::new();
        let mut values = Map::new();
        for prop in &record.properties {
            let ObjectPropertyKind::ObjectProperty(prop) = prop else {
                return Err(f.fail("name each library input"));
            };
            let name = prop
                .key
                .static_name()
                .filter(|_| !prop.computed)
                .ok_or_else(|| f.fail("expected a named input"))?
                .into_owned();
            let field = app
                .inputs
                .get(&name)
                .ok_or_else(|| f.fail("unknown library input"))?;
            if !field.attributes.is_empty() {
                return Err(f.fail("use an unscoped library input"));
            }
            let ty = self.scalar(&field.ty)?;
            let value = self.expected(f, &prop.value, ty)?;
            let capture = if let Some(Binding::Field(source)) = self.binding(f, &prop.value) {
                let slot = &self.state[&source];
                if slot.field.is_none() || self.plan.inputs[&slot.input].ty != ty {
                    return Err(f.fail("expected a scalar library input"));
                }
                Capture::Input { input: slot.input }
            } else if let Some(Operation::Constant { constant }) = value
                .id
                .0
                .checked_sub(f.block.parameters.len() as u32)
                .and_then(|index| f.block.instructions.get(index as usize))
                .map(|ins| &ins.operation)
            {
                Capture::Constant {
                    constant: *constant,
                }
            } else {
                return Err(f.fail("pass an input or a constant to a value library"));
            };
            let input =
                InputId(self.lock.exports.active[&format!("input:{}.{}", app.target, name)]);
            self.arguments
                .entry(input)
                .or_default()
                .extend(value.trace.iter().chain(&f.branch).cloned());
            captures.insert(input, capture);
            if values.insert(name, value).is_some() {
                return Err(f.fail("duplicate library input"));
            }
        }
        if values.len() != app.inputs.len() {
            return Err(f.fail("provide each library input"));
        }
        let site = self
            .lock
            .site_id(&app.site)
            .map_err(|_| f.fail("missing library site"))?;
        self.pending.insert(
            SubPlanUseId(self.lock.derived_sites.active[&app.site]),
            PendingUse {
                site,
                mode: SubPlanMode::Once,
                target: app.target,
                bindings: captures,
            },
        );
        let ty = self.scalar(&Ty::Record(app.inputs.into()))?;
        let input = self.value_record(f, ty, &values.into_values().collect::<Vec<_>>());
        let prior = std::mem::replace(&mut f.file, file);
        let env = std::mem::take(&mut f.env);
        self.bind_value(f, &param.pattern, input)?;
        let result = body
            .returned()
            .ok_or_else(|| f.fail("missing library output"))?;
        for st in &body.body.statements[..body.body.statements.len() - 1] {
            if !matches!(
                st,
                Statement::VariableDeclaration(_) | Statement::FunctionDeclaration(_)
            ) {
                return Err(f.fail("expected a pure library projection"));
            }
            self.statement(f, st)?;
        }
        let output = self.expr(f, result)?;
        f.file = prior;
        f.env = env;
        Ok(output)
    }
}
