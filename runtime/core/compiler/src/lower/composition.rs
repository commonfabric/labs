//! Collects durable declarations across the bundle before linking plan hashes.

use super::sites::{self, Owner, Site};
use super::*;
use crate::frontend::{Origin, called, member_of};

/// The authoring functions that make a request in a pattern body.
const REQUESTS: [&str; 9] = [
    "agent",
    "once",
    "embed",
    "generateText",
    "generateObject",
    "fetchText",
    "fetchJson",
    "fetch",
    "llmDialog",
];

#[derive(Clone)]
pub(super) struct Application {
    pub site: String,
    pub new_space: bool,
    pub target: String,
    pub inputs: Fields,
    pub contract: Option<Ty>,
    pub handler_fields: Set<String>,
    /// The interfaces of the stored rows that the target refers to.
    pub rows: Set<Key>,
    pub has_view: bool,
}

impl<'a> Graph<'a, '_> {
    /// Declaration and emission must agree on which maps expand in place.
    pub(super) fn static_length(
        &self,
        file: &str,
        source: &'a Expression<'a>,
    ) -> Result<Option<usize>> {
        let mut literal = source.get_inner_expression();
        for _ in 0..64 {
            literal = match literal {
                Expression::Identifier(id) => {
                    let Some(init) = self.symbol(file, id).and_then(|key| self.initializer(&key))
                    else {
                        break;
                    };
                    init.get_inner_expression()
                }
                Expression::CallExpression(call) if matches!(self.operation(file,call)?,Ty::Method(receiver, name) if matches!(receiver.as_ref(),Ty::Builtin(owner) if owner=="Array") && name=="from") => {
                    call.arguments[0]
                        .as_expression()
                        .ok_or_else(|| self.error(file, call.span, "PLAN-4", "expected an array"))?
                        .get_inner_expression()
                }
                Expression::CallExpression(call) if matches!(self.operation(file,call)?,Ty::Method(_,name) if matches!(name.as_str(),"toReversed"|"values"|"entries"|"keys"|"map")) => {
                    call.callee
                        .as_member_expression()
                        .ok_or_else(|| {
                            self.error(file, call.span, "PLAN-4", "expected array method")
                        })?
                        .object()
                        .get_inner_expression()
                }
                _ => break,
            };
        }
        if let Expression::ArrayExpression(a) = literal
            && !a
                .elements
                .iter()
                .any(|el| matches!(el, ArrayExpressionElement::SpreadElement(_)))
        {
            return Ok(Some(a.elements.len()));
        }
        Ok(None)
    }
}

// Preserve an existing single child's lock ID. The other positions depend
// only on their enclosing indices, even if a nested list grows.
pub(super) fn positioned_site(site: &str, positions: &[usize]) -> String {
    if positions.iter().all(|&i| i == 0) {
        return site.to_owned();
    }
    let mut key = format!("{site}/item");
    for i in positions {
        key.push_str(&format!("/{i}"));
    }
    key
}

type Handler<'a> = ((String, u32), String, Body<'a>, Vec<Ty>);

impl Field {
    /// Write policies on an exported column apply to its stored state.
    pub(crate) fn write_attributes(&self) -> impl Iterator<Item = &(String, Option<Ty>)> {
        self.attributes
            .iter()
            .filter(|(role, _)| schema::write_attribute(role))
    }
}

pub(super) struct Pattern<'a> {
    pub origin: (String, u32),
    pub body_file: String,
    pub body: Body<'a>,
    pub rows: Vec<schema::Row>,
    pub state: Fields,
    pub handlers: Vec<Handler<'a>>,
    pub sites: Map<(String, u32), String>,
    pub lists: Map<(String, u32), String>,
    pub regions: Map<(String, u32), Vec<[String; 2]>>,
    pub applications: Map<(String, u32), Application>,
    pub delegate: Option<&'a Expression<'a>>,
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

/// What `e` in a pattern's body reads: its whole state for `Some("")`, or the
/// field of the state with this name. `parameter` is the one of the body, with
/// the file that declares it.
fn state_field<'a>(
    graph: &Graph<'a, '_>,
    parameter: (&str, &BindingPattern<'a>),
    file: &str,
    e: &Expression<'a>,
    depth: usize,
) -> Option<String> {
    if depth > 64 {
        return None;
    }
    let field = |pattern, symbol| {
        let path = sites::path_in(pattern, symbol)?;
        Some(path.strip_prefix('.').unwrap_or_default().to_owned())
    };
    if let Some((object, name)) = member_of(e) {
        let whole = state_field(graph, parameter, file, object, depth + 1)?;
        return whole.is_empty().then(|| name.to_owned());
    }
    let Expression::Identifier(id) = e.get_inner_expression() else {
        return None;
    };
    let key = graph.symbol(file, id)?;
    let (file, symbol) = &key;
    // Each file numbers its symbols from the start.
    if file == parameter.0
        && let Some(field) = field(parameter.1, *symbol)
    {
        return Some(field);
    }
    if let Some(value) = graph.initializer(&key) {
        return state_field(graph, parameter, file, value, depth + 1);
    }
    // `const { mine } = s`
    let from = graph.sources[file.as_str()].taken.get(symbol);
    let from = from.filter(|v| !v.each && v.kind == VariableDeclarationKind::Const)?;
    let whole = state_field(graph, parameter, file, from.value, depth + 1)?;
    let name = field(from.pattern, *symbol)?;
    whole.is_empty().then_some(name)
}

/// The lists that `source` takes from instances which can be absent, as
/// `topic.items`. Each needs a name, by which the server supplies it.
fn lists_of_optional_instances<'a>(
    graph: &mut Graph<'a, '_>,
    state: &Fields,
    parameter: (&str, &BindingPattern<'a>),
    (file, source): (&str, &'a Expression<'a>),
) -> Result<Vec<String>> {
    let mut found = vec![];
    let mut pending = vec![(file.to_owned(), source)];
    while let Some((file, e)) = pending.pop() {
        // A name can stand for a list more than once, also in itself.
        graph.budget.charge(&file, 1)?;
        if let Some((object, list)) = member_of(e) {
            if let Some(name) = state_field(graph, parameter, &file, object, 0)
                && let Some(field) = state.get(&name)
                && let Ty::Optional(instance) = &field.ty
                && let Ty::Instance(instance) = &**instance
                && schema::wish(field).is_none()
                && let Some(field) = instance.fields().and_then(|fields| fields.get(list))
                && matches!(field.ty.present(), Ty::Array(..))
            {
                found.push(format!("{name}.{list}"));
            }
            continue;
        }
        if let Some(call) = called(e) {
            // `a.concat(b)` and `Array.from(b)` take the rows of an argument.
            let arguments = call.arguments.iter().filter_map(|a| a.as_expression());
            pending.extend(arguments.map(|argument| (file.clone(), argument)));
            if let Some(member) = call.callee.as_member_expression() {
                pending.push((file, member.object()));
            }
            continue;
        }
        match e.get_inner_expression() {
            Expression::Identifier(id) => {
                if let Some(key) = graph.symbol(&file, id)
                    && let Some(init) = graph.initializer(&key)
                {
                    pending.push((key.0, init));
                }
            }
            Expression::ArrayExpression(items) => {
                for item in &items.elements {
                    if let ArrayExpressionElement::SpreadElement(spread) = item {
                        pending.push((file.clone(), &spread.argument));
                    }
                }
            }
            Expression::ConditionalExpression(choice) => {
                pending.push((file.clone(), &choice.consequent));
                pending.push((file, &choice.alternate));
            }
            Expression::LogicalExpression(either) => {
                pending.push((file.clone(), &either.left));
                pending.push((file, &either.right));
            }
            _ => {}
        }
    }
    Ok(found)
}

pub(super) fn declarations<'a>(
    graph: &mut Graph<'a, '_>,
    mut owners: PatternHandlers,
    decl: &mut Declarations,
) -> Result<Map<String, Pattern<'a>>> {
    let req = graph.request;
    let file = &req.entry;
    let error = |rule: &str, msg: String| Error::error(file, rule, msg);
    let mut patterns = Map::new();
    let mut presentation_keys = Set::new();
    let mut application_sites = Set::new();
    let reachable = lock::reachable(graph.analysis, file);
    // A single-pattern plan reserves IDs and emits bodies for all reachable
    // declarations. This inventory includes actions without a lexical binding.
    if owners.len() == 1
        && let Some(handlers) = owners.values_mut().next()
    {
        for (site, (_, op, _)) in &graph.facts.calls {
            if matches!(op,Ty::Author(n) if n=="handler")
                && reachable.contains(site.0.as_str())
                && !handlers.contains(site)
            {
                graph.budget.charge(file, 64 + site.0.len())?;
                handlers.insert(site.clone());
            }
        }
    }
    // Each pattern inspects enclosing map calls.
    graph.budget.charge(
        file,
        graph
            .facts
            .calls
            .len()
            .saturating_mul(owners.len() + graph.facts.applications.len()),
    )?;
    for (site, used) in owners {
        let module = &site.0;
        let (call, _, types) = &graph.facts.calls[&site];
        let call = *call;
        let root = path(graph, module, call);
        let (body_file, body) = graph.resolved_callback(module, call)?;
        if graph
            .facts
            .record_policies
            .contains_key(&(module.clone(), call.span.start))
        {
            decl.policies.push(format!("{root}:Confidential"));
        }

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
        let mut delegate = None;
        let mut regions = Map::new();
        let mut lists = Map::new();
        let mut named = Set::new();
        for prop in &record.properties {
            let p = match prop {
                ObjectPropertyKind::ObjectProperty(p) => p,
                ObjectPropertyKind::SpreadProperty(spread) => {
                    if !matches!(
                        graph.checked(&body_file, spread.argument.span())?,
                        Ty::Instance(_)
                    ) {
                        return Err(graph.error(
                            &body_file,
                            spread.span,
                            "PLAN-61",
                            "name each data output",
                        ));
                    }
                    if delegate.replace(&spread.argument).is_some() {
                        return Err(graph.error(
                            &body_file,
                            spread.span,
                            "PLAN-61",
                            "spread one instance per pattern result",
                        ));
                    }
                    continue;
                }
            };
            let target = graph
                .facts
                .presentations
                .get(&(body_file.clone(), p.key.span().start));
            let name = if let Some(target) = target {
                presentation_keys.insert((body_file.clone(), p.key.span().start));
                target.name().into()
            } else if p.computed && graph.author(&body_file, p.key.span(), "UI") {
                "[UI]".into()
            } else if p.computed && graph.author(&body_file, p.key.span(), "TITLE") {
                "[TITLE]".into()
            } else if !p.computed
                && let Some(name) = p.key.static_name()
            {
                if name == "[UI]" || name.starts_with("[UI.") || name == "[TITLE]" {
                    return Err(graph.error(
                        &body_file,
                        p.span,
                        "PLAN-4",
                        "use the imported presentation or title key",
                    ));
                }
                name.into_owned()
            } else {
                return Err(graph.error(&body_file, p.span, "PLAN-4", "unresolved output key"));
            };
            let presentation = target.is_some() || name == "[UI]";
            let mut value = &p.value;
            if presentation {
                // A named view owns the slots in its JSX initializer.
                while let Expression::Identifier(id) = value.get_inner_expression()
                    && let Some(init) = graph
                        .symbol(&body_file, id)
                        .and_then(|k| graph.initializer(&k))
                    && matches!(graph.checked(&body_file, init.span()), Ok(Ty::View))
                {
                    graph.budget.charge(&body_file, 1)?;
                    value = init;
                }
            }
            if outputs.insert(name.clone(), value).is_some() {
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
            if presentation {
                decl.templates.push(path.clone());
                let span = value.span();
                let mut list_index = 0;
                let mut listed = vec![];
                for ((module, start, end), (call, method, _)) in graph
                    .facts
                    .calls
                    .range((body_file.clone(), span.start, 0)..(body_file.clone(), span.end, 0))
                {
                    let place = (module.clone(), *start, *end);
                    if matches!(method,Ty::Method(_,name) if name=="map")
                        && let Some(Ty::Array(item, _)) =
                            graph.facts.expressions.get(&place).map(Ty::present)
                        && (matches!(&*item, Ty::View)
                            || item.nullable_view()
                            || graph.facts.shown.contains(&place))
                    {
                        let list = format!("{path}/list/{list_index}");
                        list_index += 1;
                        decl.views.push(list.clone());
                        decl.templates.push(list.clone());
                        if let Some(member) = call.callee.as_member_expression() {
                            listed.push((module.clone(), member.object()));
                            let mut source = member.object().get_inner_expression();
                            for _ in 0..64 {
                                let Expression::Identifier(id) = source else {
                                    break;
                                };
                                let Some(init) = graph
                                    .symbol(module, id)
                                    .and_then(|key| graph.initializer(&key))
                                else {
                                    break;
                                };
                                source = init.get_inner_expression();
                            }
                            let mut pending = vec![(source, list.clone())];
                            while let Some((source, slot)) = pending.pop() {
                                if let Expression::ConditionalExpression(branch) = source {
                                    for (tag, arm) in [&branch.alternate, &branch.consequent]
                                        .into_iter()
                                        .enumerate()
                                    {
                                        let child = format!("{slot}/{tag}");
                                        decl.templates.push(format!("{child}/region"));
                                        if !matches!(
                                            arm.get_inner_expression(),
                                            Expression::ConditionalExpression(_)
                                        ) {
                                            decl.templates.push(child.clone());
                                            decl.views.push(child.clone());
                                        }
                                        pending.push((arm.get_inner_expression(), child));
                                    }
                                }
                            }
                        }
                        if lists
                            .insert((module.clone(), call.span.start), list)
                            .is_some()
                        {
                            return Err(graph.error(
                                &body_file,
                                span,
                                "PLAN-61",
                                "give each presentation its own list",
                            ));
                        }
                    }
                }
                if let Some(parameter) = body.params.items.first() {
                    let parameter = (body_file.as_str(), &parameter.pattern);
                    for (module, source) in &listed {
                        let source = (module.as_str(), *source);
                        for name in lists_of_optional_instances(graph, &state, parameter, source)? {
                            if named.insert(name.clone()) {
                                decl.exports.push(format!("member:{root}.{name}"));
                            }
                        }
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
                    if regions.insert(key.clone(), nodes).is_some() {
                        return Err(graph.error(
                            &body_file,
                            span,
                            "PLAN-61",
                            "give each presentation its own conditional",
                        ));
                    }
                }
            }
            decl.derived_sites.push(format!("{path}/apply"));
            if let Some(field) = output.get(&name) {
                // A direct export shares the stored column's write policy.
                // Output lowering checks the lexical binding before publication.
                for attr in field.write_attributes() {
                    let column = state.get_mut(&name).ok_or_else(|| {
                        graph.error(
                            &body_file,
                            p.span,
                            "PLAN-50",
                            "write policy requires a stored field",
                        )
                    })?;
                    if !column.merge_attribute(attr) {
                        column.attributes.push(attr.clone());
                    }
                }
            }
        }
        if let Some(source) = delegate {
            if !outputs.contains_key("[UI]") {
                let path = format!("{root}/delegate");
                decl.exports.push(format!("delegate:{root}"));
                decl.views.push(path.clone());
                decl.templates.push(path.clone());
                decl.derived_sites.push(format!("{path}/apply"));
            }
            let minimum = graph.checked(&body_file, source.span())?;
            let mut inherited = Declarations::default();
            for (name, field) in output.iter().chain(minimum.fields().into_iter().flatten()) {
                if !outputs.contains_key(name) {
                    schema::declare_policies(name, field, &mut inherited)?;
                }
            }
            if !inherited.policies.is_empty() {
                return Err(graph.error(
                    &body_file,
                    source.span(),
                    "PLAN-50",
                    "export a local projection to apply a policy to an inherited field",
                ));
            }
        }
        let mut applications = Map::new();
        let mut sites = Map::new();
        let mut references = Vec::new();
        let span = body.body.span;
        let body_owner = Owner {
            root: &root,
            file: &body_file,
            body: span,
            state: sites::parameter(body.params, 0),
            params: body.params,
        };
        let static_application = |position: &(String, u32)| {
            graph.facts.applications.get(position).is_some_and(|key| {
                let Some(Expression::CallExpression(call)) = graph.initializer(key) else {
                    return false;
                };
                matches!(graph.operation(&key.0,call),Ok(Ty::Author(n)) if n=="pattern")
            })
        };
        for ((file, start, _), (_, ty, _)) in graph
            .facts
            .calls
            .range((body_file.clone(), span.start, 0)..(body_file.clone(), span.end, 0))
        {
            let position = (file.clone(), *start);
            if !matches!(ty, Ty::Pattern(..)) || static_application(&position) {
                continue;
            }
            references.push((position, sites::CALL));
        }
        for (position, _) in graph
            .facts
            .slots
            .range((body_file.clone(), span.start)..(body_file.clone(), span.end))
        {
            if static_application(position) {
                continue;
            }
            references.push((position.clone(), sites::SLOT));
        }
        let named = references
            .iter()
            .enumerate()
            .map(|(number, ((_, start), prefix))| {
                Ok(Site {
                    start: *start,
                    prefix,
                    number,
                    target: sites::reference_target(graph, &body_owner, *start)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let paths = sites::paths(graph, &body_owner, &named, decl)?;
        for ((position, _), site) in references.into_iter().zip(paths) {
            decl.derived_sites.push(site.clone());
            sites.insert(position, site);
        }
        // A lock that numbers sites by their order counts each of these places
        // once.
        let mut counted: Set<(String, u32)> = sites.keys().cloned().collect();
        for ((_, start), key) in graph
            .facts
            .applications
            .range((body_file.clone(), span.start)..(body_file.clone(), span.end))
        {
            if sites.contains_key(&(body_file.clone(), *start)) {
                continue;
            }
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
            let mut dimensions = vec![];
            for ((module, begin, end), (call, _, _)) in graph
                .facts
                .calls
                .range((body_file.clone(), span.start, 0)..(body_file.clone(), *start, u32::MAX))
            {
                if *end > *start
                    && lists.contains_key(&(module.clone(), *begin))
                    && let Some(member) = call.callee.as_member_expression()
                {
                    if *start >= member.object().span().end
                        && let Some(count) = graph.static_length(module, member.object())?
                    {
                        dimensions.push(count);
                    }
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
            if dimensions.contains(&0) {
                continue;
            }
            let count = dimensions.iter().fold(1usize, |n, &d| n.saturating_mul(d));
            if count > 1 {
                graph.budget.charge(
                    &body_file,
                    count.saturating_mul(64 + site.len() + dimensions.len() * 12),
                )?;
                let mut positions = vec![0; dimensions.len()];
                for _ in 1..count {
                    for (index, length) in positions.iter_mut().zip(&dimensions).rev() {
                        *index += 1;
                        if *index < *length {
                            break;
                        }
                        *index = 0;
                    }
                    decl.derived_sites.push(positioned_site(&site, &positions));
                }
            }
            decl.derived_sites.push(site.clone());
            applications.insert(
                (body_file.clone(), *start),
                Application {
                    new_space: false,
                    has_view: false,
                    contract: None,
                    handler_fields: Set::new(),
                    rows: Set::new(),
                    site,
                    target,
                    inputs,
                },
            );
        }
        let mut handlers = vec![];
        let mut named = Vec::new();
        let mut requests = 0;
        for ((module, start, _), (call, op, _)) in graph
            .facts
            .calls
            .range((body_file.clone(), span.start, 0)..(body_file.clone(), span.end, 0))
        {
            let position = (module.clone(), *start);
            let name = match op {
                Ty::Author(name) => name,
                // A slice allocates nothing. An earlier compiler gave each one
                // that counts from the end of a list a number.
                Ty::Method(_, name) if name == "slice" => {
                    let from_end = |arg: &Argument| match arg {
                        Argument::UnaryExpression(u) => u.operator.as_str() == "-",
                        _ => false,
                    };
                    if call.arguments.iter().any(from_end) {
                        counted.insert(position);
                    }
                    continue;
                }
                _ => continue,
            };
            let (prefix, number) = match name.as_str() {
                "requireIntegrity" => (sites::INTEGRITY, counted.len()),
                "searchText" => (sites::SEARCH, counted.len()),
                "nearest" => (sites::NEAREST, counted.len()),
                request if REQUESTS.contains(&request) => {
                    requests += 1;
                    (sites::REQUEST, requests - 1)
                }
                _ => continue,
            };
            let target = match prefix {
                sites::REQUEST => sites::request_target(graph, &body_owner, call, name),
                _ => sites::call_target(graph, &body_owner, call, name),
            };
            let site = Site {
                start: *start,
                prefix,
                number,
                target,
            };
            counted.insert(position);
            named.push((name.clone(), site));
        }
        let (names, named): (Vec<_>, Vec<_>) = named.into_iter().unzip();
        let paths = sites::paths(graph, &body_owner, &named, decl)?;
        for ((name, site), path) in names.into_iter().zip(named).zip(paths) {
            sites.insert((body_file.clone(), site.start), path.clone());
            match site.prefix {
                sites::INTEGRITY => decl.policies.push(format!("{path}:requirement")),
                sites::REQUEST => {
                    decl.derived_sites.push(path.clone());
                    decl.relations.push((path.clone(), vec![]));
                    decl.handlers
                        .extend([path.clone(), format!("{path}/receive")]);
                    decl.views.push(path.clone());
                    if name == "agent" {
                        decl.policies.push(format!("{path}:MaxConfidentiality"));
                    }
                    // Only a dialog has an input for its response. A lock can list one
                    // for another request, made by an earlier compiler. Its number
                    // stays taken while the request is there, so that the author has
                    // no decision to make about a name that is not in the source.
                    let response = format!("response:{path}");
                    if name == "llmDialog"
                        || req
                            .lock
                            .as_ref()
                            .is_some_and(|lock| lock.exports.active.contains_key(&response))
                    {
                        decl.exports.push(response);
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
                }
                _ => decl.derived_sites.push(path),
            }
        }
        for key in &used {
            let (module, start, _) = key;
            let (call, _, ts) = &graph.facts.calls[key];
            if let Some(fields) = ts[1].fields() {
                for (name, field) in fields {
                    if field
                        .attributes
                        .iter()
                        .any(|attr| state.get_mut(name).is_none_or(|f| !f.merge_attribute(attr)))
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
                // An event can be the only use of an instance interface.
                interface::declare(&ts[0], decl)?;
                for (n, field) in ts[0].fields().into_iter().flatten() {
                    if schema::attribute(field, "RequiresMemberIntegrity").is_some() {
                        decl.policies.push(format!("{name}.{n}:requirement"));
                    }
                    if schema::attribute(field, "Confidential").is_some() {
                        schema::declare_policies(&format!("{name}.{n}"), field, decl)?;
                    }
                }
                if graph
                    .facts
                    .record_policies
                    .contains_key(&(module.clone(), *start))
                {
                    decl.policies.push(format!("{name}:uiContract"));
                }
            }
            for (label, field) in ts[1].fields().into_iter().flatten() {
                if !state.contains_key(label) && matches!(field.ty, Ty::Row(..)) {
                    decl.exports.push(format!("capture:{name}.{label}"));
                }
            }
            let callback = graph.callback(module, call)?;
            let owner = Owner {
                root: &name,
                file: module,
                body: callback.body.span,
                state: sites::parameter(callback.params, 1),
                params: callback.params,
            };
            let mut instances = Vec::new();
            let mut fetches = Vec::new();
            for (key, (site, ty, _)) in graph.facts.calls.range(
                (module.clone(), callback.body.span.start, 0)
                    ..(module.clone(), callback.body.span.end, 0),
            ) {
                if let Ty::Pattern(i, o) = ty
                    && !graph
                        .facts
                        .applications
                        .contains_key(&(module.clone(), key.1))
                {
                    instances.push(Site {
                        start: key.1,
                        prefix: sites::DYNAMIC,
                        number: counted.len(),
                        target: sites::instance_target(graph, &owner, site),
                    });
                    counted.insert((module.clone(), key.1));
                    interface::declare(&Ty::Pattern(i.clone(), o.clone()), decl)?;
                    interface::declare(&Ty::Instance(o.clone()), decl)?;
                }
                if let Some(target) = graph.facts.applications.get(&(module.clone(), key.1))
                    && (matches!(ty, Ty::Pattern(..))
                        || matches!(ty,Ty::Method(_,n) if n=="bind")
                        || matches!(ty, Ty::Author(n) if n == "createSpace"))
                {
                    let Some(Expression::CallExpression(declaration)) = graph.initializer(target)
                    else {
                        return Err(graph.error(
                            module,
                            site.span,
                            "PLAN-4",
                            "The compiler cannot tell which pattern this name holds. Use the \
                             pattern's own name, or a field that holds a reference, such as \
                             `s.make`.",
                        ));
                    };
                    let target = path(graph, &target.0, declaration);
                    let arguments = site.arguments.as_slice();
                    // The entry holds only the pattern, and each place has its
                    // inputs in the plan, so all places share the entry.
                    let new_space = matches!(ty, Ty::Author(n) if n == "createSpace");
                    let site = if new_space {
                        format!("{name}/space:{target}")
                    } else {
                        format!("{name}/instance:{target}")
                    };
                    if !decl.derived_sites.contains(&site) {
                        decl.derived_sites.push(site.clone());
                    }
                    let inputs = match ty {
                        Ty::Author(_) => Fields::default(),
                        Ty::Pattern(i, _) => i
                            .fields()
                            .ok_or_else(|| error("PLAN-14", "expected a record".into()))?
                            .clone(),
                        Ty::Method(receiver, _) => {
                            let Ty::Pattern(i, _) = receiver.as_ref() else {
                                return Err(error("PLAN-14", "expected pattern".into()));
                            };
                            i.fields()
                                .ok_or_else(|| error("PLAN-14", "expected a record".into()))?
                                .clone()
                        }
                        _ => unreachable!(),
                    };
                    let mut contract = None;
                    if let Some(out) = graph.facts.instance_args.get(&(module.clone(), key.1)) {
                        let instance = Ty::Instance(out.clone().into());
                        interface::declare(&instance, decl)?;
                        contract = Some(instance);
                    }
                    if let Some((i, o)) = graph.facts.bound_contracts.get(&(module.clone(), key.1))
                    {
                        let mut full = i
                            .fields()
                            .ok_or_else(|| error("PLAN-14", "expected a record".into()))?
                            .clone();
                        let [Argument::ObjectExpression(args)] = arguments else {
                            return Err(error("PLAN-14", "name each bound input".into()));
                        };
                        for prop in &args.properties {
                            let ObjectPropertyKind::ObjectProperty(p) = prop else {
                                return Err(error("PLAN-14", "expected bound input".into()));
                            };
                            let k = p
                                .key
                                .static_name()
                                .ok_or_else(|| error("PLAN-14", "name each bound input".into()))?
                                .into_owned();
                            let field = inputs
                                .get(&k)
                                .ok_or_else(|| error("PLAN-14", "unknown input".into()))?;
                            if full.insert(k, field.clone()).is_some() {
                                return Err(error("PLAN-14", "input already bound".into()));
                            }
                        }
                        let pattern = Ty::Pattern(Ty::Record(full.into()).into(), o.clone().into());
                        interface::declare(&pattern, decl)?;
                        contract = Some(pattern);
                    }
                    applications.insert(
                        (module.clone(), key.1),
                        Application {
                            new_space,
                            site,
                            target,
                            inputs,
                            contract,
                            handler_fields: Set::new(),
                            rows: Set::new(),
                            has_view: false,
                        },
                    );
                }
                if matches!(ty, Ty::Author(n) if n == "fetch") {
                    fetches.push((key.1, *site));
                    counted.insert((module.clone(), key.1));
                }
                if matches!(ty, Ty::Method(receiver, n) if n == "push"
                    && matches!(receiver.as_ref(), Ty::Array(_, crate::types::Mode::Collection)))
                    && graph.writes(module, site)
                {
                    let list = site.callee.as_member_expression();
                    let target = list
                        .and_then(|m| {
                            sites::state_field(graph, module, callback.params, m.object())
                        })
                        .ok_or_else(|| {
                            graph.error(
                                module,
                                site.span,
                                "PLAN-12",
                                "Add the row to a list of the state, as in `s.items.push(...)`, or \
                                 as in `items.push(...)` in a handler that starts with \
                                 `({ title }, { items }) =>`. A constant such as \
                                 `const items = s.items` holds the rows that the list had then",
                            )
                        })?;
                    // Each row takes the next number of the site (DATA-17),
                    // so all places that add to one list can share it.
                    let path = format!("{name}/row-create:{target}");
                    if !decl.derived_sites.contains(&path) {
                        decl.derived_sites.push(path.clone());
                    }
                    counted.insert((key.0.clone(), key.1));
                    sites.insert((key.0.clone(), key.1), path);
                }
            }
            let types = ts.clone();
            let paths = sites::paths(graph, &owner, &instances, decl)?;
            for (site, path) in instances.into_iter().zip(paths) {
                // Another pattern can run the same handler.
                if !decl.derived_sites.contains(&path) {
                    decl.derived_sites.push(path.clone());
                }
                sites.insert((module.clone(), site.start), path);
            }
            let mut requests = Vec::new();
            for (number, (start, call)) in fetches.into_iter().enumerate() {
                requests.push(Site {
                    start,
                    prefix: sites::FETCH,
                    number,
                    target: sites::fetch_target(graph, &owner, call)?,
                });
            }
            let paths = sites::paths(graph, &owner, &requests, decl)?;
            for (site, path) in requests.into_iter().zip(paths) {
                if !decl.derived_sites.contains(&path) {
                    decl.derived_sites.push(path.clone());
                    decl.relations.push((path.clone(), vec![]));
                    decl.handlers.push(format!("{path}/receive"));
                }
                sites.insert((module.clone(), site.start), path);
            }
            handlers.push(((module.clone(), *start), name, callback, types));
        }

        let pattern = Pattern {
            origin: (module.clone(), call.span.start),
            body_file,
            body,
            state,
            rows: vec![],
            handlers,
            sites,
            lists,
            regions,
            applications,
            delegate,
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
    for (file, offset) in graph.facts.presentations.keys() {
        if reachable.contains(file.as_str())
            && !presentation_keys.contains(&(file.clone(), *offset))
        {
            return Err(graph.error(
                file,
                Span::new(*offset, *offset),
                "PLAN-61",
                "write a named presentation only on a pattern result",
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
            let has_view = p.outputs.contains_key("[UI]")
                || p.outputs.contains_key(UiTarget::WEB)
                || p.delegate.is_some();
            (root.clone(), (has_view, fields))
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
    graph: &Graph,
) -> Result<()> {
    let mut owners = Map::<String, schema::Owners>::new();
    let mut given = Map::<String, Set<String>>::new();
    for root in sequence.iter().rev() {
        let pattern = patterns.get_mut(root).unwrap();
        let sources = owners.remove(root).unwrap_or_default();
        let needs_owner = pattern
            .applications
            .keys()
            .any(|key| graph.facts.instance_args.contains_key(key));
        pattern.rows = schema::inventory(
            &sources,
            root,
            &pattern.state,
            decl,
            &given.remove(root).unwrap_or_default(),
            needs_owner,
        )
        .map_err(|message| {
            let (file, start) = &pattern.origin;
            graph.error(file, Span::new(*start, *start), "PLAN-50", message)
        })?;
        for (place, app) in &pattern.applications {
            let all = given.entry(app.target.clone()).or_default();
            all.extend(graph.facts.given.get(place).into_iter().flatten().cloned());
            // Whoever gets a bound pattern gives the inputs that `bind` leaves out,
            // and only those that the contract names.
            if let Some(Ty::Pattern(inputs, _)) = &app.contract {
                let names = inputs.fields().into_iter().flat_map(|f| f.keys().cloned());
                all.extend(names);
            }
            owners
                .entry(app.target.clone())
                .or_default()
                .inherit(&pattern.rows);
        }
    }
    let rows: Map<_, Set<_>> = patterns
        .iter()
        .map(|(root, p)| {
            (
                root.clone(),
                p.rows.iter().filter_map(|r| r.key.clone()).collect(),
            )
        })
        .collect();
    for app in patterns
        .values_mut()
        .flat_map(|p| p.applications.values_mut())
    {
        app.rows.clone_from(&rows[&app.target]);
    }
    Ok(())
}

/// Declares the policies of the outputs, after those of the stored fields.
///
/// A stored field and an output of the same name can each have a policy, and
/// the two can differ. The output's policy then has a name of its own. A lock
/// can hold the shorter name for an output, from before the stored field had a
/// policy or from an earlier compiler. The output keeps that name, because a
/// lock never gives a name to another ID (LIFE-2).
///
/// One case is an exception to LIFE-2. A lock from an earlier compiler can hold
/// the shorter name for an output beside a public field. If the field then
/// becomes private, it takes the name with the output's ID, and the output gets
/// a new ID. The lock does not say which of the two has the name, and it would
/// be the same if the field had been private and the output public. This
/// compiler gives an output beside a field of the same name its own name, so
/// new locks do not reach the case.
pub(super) fn output_policies(
    graph: &Graph,
    patterns: &Map<String, Pattern>,
    decl: &mut Declarations,
) -> Result<()> {
    let lock = graph.request.lock.as_ref();
    let held = |name: &str| lock.is_some_and(|l| l.policies.active.contains_key(name));
    let stored: Set<_> = decl.policies.iter().cloned().collect();
    for (root, pattern) in patterns {
        for (name, field) in &pattern.output {
            let Some(value) = pattern.outputs.get(name) else {
                continue;
            };
            // The stored column has the write policies of a direct export.
            let mut field = field.clone();
            field
                .attributes
                .retain(|(role, _)| !schema::write_attribute(role));
            let path = format!("{root}.{name}");
            let own = schema::own_output_path(&path);
            let mut output = Declarations::default();
            schema::declare_policies(&path, &field, &mut output)?;
            for policy in output.policies {
                let role = &policy[path.len() + 1..];
                let shared = held(&schema::policy_path(lock, &path, role));
                let path = if held(&schema::policy_path(lock, &own, role)) {
                    &own
                } else if stored.contains(&policy) {
                    // Without the stored field, the shorter name was the
                    // output's.
                    if shared
                        && lock.is_some_and(|l| {
                            !l.exports.active.contains_key(&format!("input:{path}"))
                        })
                    {
                        return Err(graph.error(
                            &pattern.body_file,
                            value.span(),
                            "PLAN-10",
                            format!(
                                "the lock keeps the policy of the output `{name}` under the name that the new stored field `{name}` needs. Give the stored field another name"
                            ),
                        ));
                    }
                    &own
                } else if pattern.state.contains_key(name) && !shared {
                    &own
                } else {
                    &path
                };
                decl.policies.push(format!("{path}:{role}"));
            }
        }
    }
    Ok(())
}

impl<'a> Lower<'a, '_> {
    /// Removes each application whose site has an entry in `pending`. No code
    /// used the others.
    pub(super) fn drop_used_applications(&mut self) {
        let sites = &self.lock.derived_sites.active;
        self.applications
            .retain(|_, app| !self.pending.contains_key(&SubPlanUseId(sites[&app.site])));
    }

    /// Projects a pure library result in the caller's query. The library plan
    /// remains independently installed, and the caller retains the arguments'
    /// source influences while evaluating the result.
    pub(super) fn library_call(
        &mut self,
        f: &mut Frame,
        c: &'a CallExpression<'a>,
        title: bool,
    ) -> Result<Value> {
        use commonfabric_core_ir::plan::Binding as Capture;
        if !f.pure {
            return self.instantiate(f, c, None);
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
        let key = (f.file.clone(), c.span.start);
        // A function that is called again reads the same application.
        let app = self.applications.get(&key).cloned().ok_or_else(|| {
            f.fail(
                "A function outside the pattern cannot use a pattern to compute a value, and \
                     neither can another pattern that only computes one. Use it in the pattern or \
                     the handler that needs the value, or in a function declared there.",
            )
        })?;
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
            let input = InputId(
                *self
                    .lock
                    .exports
                    .active
                    .get(&format!("input:{}.{}", app.target, name))
                    .ok_or_else(|| f.fail("unknown pattern input"))?,
            );
            self.pass(f, input, &value)?;
            captures.insert(input, capture);
            if values.insert(name, value).is_some() {
                return Err(f.fail("duplicate library input"));
            }
        }
        if values.len() != app.inputs.len() {
            return Err(f.fail("provide each library input"));
        }
        let positioned = positioned_site(&app.site, &self.positions);
        let path = if title && self.lock.derived_sites.active.contains_key(&positioned) {
            positioned
        } else {
            app.site
        };
        let site = self
            .lock
            .site_id(&path)
            .map_err(|_| f.fail("missing library site"))?;
        let sub_plan = SubPlanUseId(self.lock.derived_sites.active[&path]);
        // A title is a projection of the same child. Its captures must not
        // replace the bindings of an already mounted application.
        let used = self.pending.entry(sub_plan).or_insert_with(|| PendingUse {
            site,
            mode: SubPlanMode::Once,
            target: app.target,
            bindings: captures.clone(),
            element: None,
            stored: vec![],
        });
        // Several places in a handler can share the entry. If their inputs
        // differ, it has none, as for an instance that a handler creates.
        if !title && used.bindings != captures {
            used.bindings.clear();
        }
        let ty = self.scalar(&Ty::Record(app.inputs.into()))?;
        self.separate(&f.file, values.values().map(|value| &value.trace))?;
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
        let result = if title {
            let Expression::ObjectExpression(record) = result.get_inner_expression() else {
                return Err(f.fail("expected a pattern result"));
            };
            record
                .properties
                .iter()
                .find_map(|prop| {
                    let ObjectPropertyKind::ObjectProperty(prop) = prop else {
                        return None;
                    };
                    (prop.computed && self.graph.author(&f.file, prop.key.span(), "TITLE"))
                        .then_some(&prop.value)
                })
                .ok_or_else(|| f.fail("expected a child title"))?
        } else {
            result
        };
        let output = self.expr(f, result)?;
        f.file = prior;
        f.env = env;
        Ok(output)
    }
}

impl<'a> Lower<'a, '_> {
    /// A handler creates an instance or captures arguments in a portable reference.
    pub(super) fn instantiate(
        &mut self,
        f: &mut Frame,
        c: &'a CallExpression<'a>,
        remaining: Option<TypeId>,
    ) -> Result<Value> {
        if let Some(path) = self.sites.get(&(f.file.clone(), c.span.start)).cloned()
            && matches!(self.graph.operation(&f.file, c)?, Ty::Pattern(..))
        {
            let r = self.expr(f, &c.callee)?;
            let TypeDef::Reference {
                kind: RefKind::PatternRef { interface },
            } = self.plan.types[r.ty.0 as usize]
            else {
                return Err(f.fail("expected a pattern reference"));
            };
            let target = SubPlanTarget::Reference { interface };
            let sub_plan = SubPlanUseId(self.lock.derived_sites.active[&path]);
            let site = self
                .lock
                .site_id(&path)
                .map_err(|_| f.fail("missing instance site"))?;
            self.plan.sub_plans.insert(
                sub_plan,
                SubPlanUse {
                    target,
                    site,
                    mode: SubPlanMode::Once,
                    bindings: Map::new(),
                },
            );
            let [Argument::ObjectExpression(args)] = c.arguments.as_slice() else {
                return Err(f.fail("expected instance arguments"));
            };
            let mut bindings = Map::new();
            let mut trace = r.trace;
            for prop in &args.properties {
                let ObjectPropertyKind::ObjectProperty(p) = prop else {
                    return Err(f.fail("name each input"));
                };
                let key = p
                    .key
                    .static_name()
                    .ok_or_else(|| f.fail("expected a named input"))?;
                let (&id, field) = self.plan.interface.requires[&interface]
                    .inputs
                    .iter()
                    .find(|(_, f)| f.name.current.index_key() == key.as_bytes())
                    .ok_or_else(|| f.fail("unknown instance input"))?;
                let ty = field.ty.ty;
                let v = if let Expression::CallExpression(bind) = p.value.get_inner_expression()
                    && matches!(self.graph.operation(&f.file, bind)?, Ty::Handler(..))
                {
                    let Expression::Identifier(name) = bind.callee.get_inner_expression() else {
                        return Err(f.fail("expected a handler"));
                    };
                    let key = self
                        .graph
                        .target(&f.file, name)
                        .ok_or_else(|| f.fail("unknown handler"))?;
                    let start = self
                        .graph
                        .initializer(&key)
                        .ok_or_else(|| f.fail("expected declared handler"))?
                        .span()
                        .start;
                    let handler = *self
                        .handlers
                        .get(&(key.0, start))
                        .ok_or_else(|| f.fail("unlinked handler"))?;
                    let [Argument::ObjectExpression(state)] = bind.arguments.as_slice() else {
                        return Err(f.fail("name the captured state"));
                    };
                    let mut row = None;
                    for p in &state.properties {
                        let ObjectPropertyKind::ObjectProperty(p) = p else {
                            return Err(f.fail("expected named capture"));
                        };
                        let label = p
                            .key
                            .static_name()
                            .ok_or_else(|| f.fail("name the captured input"))?;
                        if self.state.contains_key(label.as_ref()) {
                            if !matches!(self.binding(f,&p.value),Some(Binding::Field(n)) if n==label)
                            {
                                return Err(f.fail("capture the original state binding"));
                            }
                        } else {
                            if row.is_some() {
                                return Err(f.fail("capture a single row"));
                            }
                            let owner = self
                                .lock
                                .handlers
                                .active
                                .iter()
                                .find(|(_, id)| **id == handler.0)
                                .ok_or_else(|| f.fail("unknown handler"))?
                                .0
                                .clone();
                            let input = InputId(
                                *self
                                    .lock
                                    .exports
                                    .active
                                    .get(&format!("capture:{owner}.{label}"))
                                    .ok_or_else(|| f.fail("unknown capture"))?,
                            );
                            self.plan
                                .interface
                                .verb_captures
                                .entry(sub_plan)
                                .or_default()
                                .insert(InputId(id.0), VerbCapture { handler, input });
                            let value = self.expr(f, &p.value)?;
                            row = Some(self.present(f, value)?);
                        }
                    }
                    row.ok_or_else(|| f.fail("capture a row"))?
                } else {
                    self.expected(f, &p.value, ty)?
                };
                trace.extend(v.trace);
                bindings.insert(InputId(id.0), v.id);
            }
            let Ty::Pattern(_, output) = self.graph.operation(&f.file, c)? else {
                return Err(f.fail("expected a pattern"));
            };
            let ty = self.scalar(&Ty::Instance(output.clone()))?;
            self.sink(
                f,
                c.span,
                "instance",
                trace.clone(),
                &RelationPolicies::default(),
                None,
            )?
            .dynamic = true;
            return Ok(f.push(
                ty,
                Operation::InstanceCreateRef {
                    sub_plan,
                    reference: r.id,
                    bindings,
                },
                trace,
            ));
        }
        // Each call of a function in the handler lowers its body again.
        let app = self
            .applications
            .get(&(f.file.clone(), c.span.start))
            .cloned()
            .ok_or_else(|| {
                self.graph.error(
                    &f.file,
                    c.span,
                    "PLAN-61",
                    "A function outside a handler cannot create an instance or bind a pattern. \
                     Declare the function in the handler.",
                )
            })?;
        let contract = app
            .contract
            .ok_or_else(|| f.fail("declare the remaining or created interface"))?;
        if let Ty::Pattern(inputs, _) = &contract {
            self.portable_inputs(f, &app.target, inputs, c.span)?;
        }
        let ty = self.scalar(&contract)?;
        let sub_plan = SubPlanUseId(self.lock.derived_sites.active[&app.site]);
        let site = self
            .lock
            .site_id(&app.site)
            .map_err(|_| f.fail("missing instance site"))?;
        let (mode, properties) = match c.arguments.as_slice() {
            [_] if app.new_space => (SubPlanMode::NewSpace, &[][..]),
            [Argument::ObjectExpression(args)] => (SubPlanMode::Once, args.properties.as_slice()),
            _ => return Err(f.fail("expected named arguments")),
        };
        let mut bindings = Map::new();
        let mut trace = Trace::new();
        for property in properties {
            let ObjectPropertyKind::ObjectProperty(p) = property else {
                return Err(f.fail("expected a named input"));
            };
            let name = p
                .key
                .static_name()
                .ok_or_else(|| f.fail("expected an input"))?
                .into_owned();
            let field = app
                .inputs
                .get(&name)
                .ok_or_else(|| f.fail("unknown pattern input"))?;
            let input = if let Ty::Pattern(..) = &contract {
                InputId(interface::contract_input(&name).0)
            } else {
                InputId(
                    *self
                        .lock
                        .exports
                        .active
                        .get(&format!("input:{}.{}", app.target, name))
                        .ok_or_else(|| f.fail("unknown pattern input"))?,
                )
            };
            let v = if let Some(Binding::Field(source)) = self.binding(f, &p.value)
                && self.state[&source].field.is_none()
            {
                let span = p.value.span();
                self.lent_collection(f, &app.target, &name, &field.ty, &source, span)?
            } else if let Some(value) = self.first_rows(f, &app.target, &name, &p.value)? {
                value
            } else {
                let want = self.scalar(&field.ty)?;
                self.expected(f, &p.value, want)?
            };
            trace.extend(v.trace);
            if bindings.insert(input, v.id).is_some() {
                return Err(f.fail("duplicate input"));
            }
        }
        self.pending.insert(
            sub_plan,
            PendingUse {
                site,
                target: app.target,
                bindings: Map::new(),
                mode,
                element: None,
                stored: vec![],
            },
        );
        if let Some(remaining) = remaining {
            let reference = f.push(ty, Operation::PatternRef { sub_plan }, Trace::new());
            Ok(f.push(
                remaining,
                Operation::PatternBind {
                    reference: reference.id,
                    bindings,
                },
                trace,
            ))
        } else {
            self.sink(
                f,
                c.span,
                "instance",
                trace.clone(),
                &RelationPolicies::default(),
                None,
            )?
            .dynamic = true;
            Ok(f.push(ty, Operation::InstanceCreate { sub_plan, bindings }, trace))
        }
    }
}
