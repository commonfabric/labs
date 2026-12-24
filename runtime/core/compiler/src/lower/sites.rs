//! Names the sites of a pattern and its handlers that have an identifier: its
//! requests and searches, the integrity that it requires, and the instances
//! that it makes through a reference (PLAN-12).

use super::*;
use crate::{LockMode, ast_lib::AstKind, types::SymbolId};

/// The pattern or the handler that contains sites.
pub(super) struct Owner<'a> {
    /// The path of the pattern or the handler, which starts every name.
    pub root: &'a str,

    pub file: &'a str,
    pub body: Span,

    /// The parameter that holds the state. A name leaves it out, so that its
    /// spelling does not matter.
    pub state: Option<SymbolId>,
}

/// A call or an element that has an identifier in the lock.
pub(super) struct Site {
    /// The start of the call or the element.
    pub start: u32,

    /// Separates the kind of the site from its number in a lock that numbers
    /// sites by position.
    pub prefix: &'static str,

    pub number: usize,

    /// What the site calls or applies, which is the end of its name.
    pub target: String,
}

/// The parameter with this index, if it has a name of its own.
pub(super) fn parameter(params: &FormalParameters, index: usize) -> Option<SymbolId> {
    let id = params.items.get(index)?.pattern.get_binding_identifier()?;
    id.symbol_id.get()
}

/// Returns a property name for use in a path. A property name can hold any
/// character, so the characters that a path uses itself get their code, such as
/// `%2F`.
fn escaped(name: &str) -> String {
    let mut text = String::with_capacity(name.len());
    for c in name.chars() {
        if matches!(c, '/' | ':' | ',' | '.' | '[' | ']' | '%') {
            text += &format!("%{:02X}", u32::from(c));
        } else {
            text.push(c);
        }
    }
    text
}

/// The name of a member, such as `room.editor`. An index has the name of its
/// list.
fn member_name<'a>(
    graph: &Graph<'a, '_>,
    file: &str,
    state: Option<SymbolId>,
    member: &'a MemberExpression<'a>,
) -> Option<String> {
    let object = last_name(graph, file, state, member.object());
    let Some(property) = member.static_property_name() else {
        return object;
    };
    let property = escaped(property);
    Some(match object {
        Some(object) => format!("{object}.{property}"),
        None => property,
    })
}

/// The name that an expression is about, such as `tasks` for `s.tasks` and for
/// `s.tasks.filter(open)`. An expression that chooses or joins has the names of
/// all its sources. The state itself has no name.
fn last_name<'a>(
    graph: &Graph<'a, '_>,
    file: &str,
    state: Option<SymbolId>,
    expr: &'a Expression<'a>,
) -> Option<String> {
    let name = |expr| last_name(graph, file, state, expr);
    let all = |names: Vec<String>| (!names.is_empty()).then(|| names.join(","));
    let both = |a, b| all([a, b].into_iter().filter_map(name).collect());
    let symbol = |id| graph.symbol(file, id).map(|(_, symbol)| symbol);
    let expr = expr.get_inner_expression();
    if let Some(member) = expr.get_member_expr() {
        return member_name(graph, file, state, member);
    }
    let call = match expr {
        Expression::Identifier(id) => {
            let own = symbol(id).is_some_and(|id| Some(id) == state);
            return (!own).then(|| id.name.to_string());
        }
        Expression::ConditionalExpression(e) => return both(&e.consequent, &e.alternate),
        Expression::LogicalExpression(e) => return both(&e.left, &e.right),
        Expression::ArrayExpression(array) => {
            let spreads = array.elements.iter().filter_map(|element| match element {
                ArrayExpressionElement::SpreadElement(spread) => name(&spread.argument),
                _ => None,
            });
            return all(spreads.collect());
        }
        Expression::CallExpression(call) => call,
        _ => return None,
    };
    // A method is about its object. A function, such as one of `Array`, is about
    // its first argument.
    let object = call.callee.get_member_expr().map(|member| member.object());
    let object = object.filter(|object| {
        !matches!(object.get_inner_expression(), Expression::Identifier(id) if symbol(id).is_none())
    });
    name(match object {
        Some(object) => object,
        None => call.arguments.first()?.as_expression()?,
    })
}

/// What a call of a library function is about, such as `searchText:items`.
pub(super) fn call_target<'a>(
    graph: &Graph<'a, '_>,
    owner: &Owner,
    call: &'a CallExpression<'a>,
    operation: &str,
) -> String {
    let first = call.arguments.first().and_then(Argument::as_expression);
    match first.and_then(|first| last_name(graph, owner.file, owner.state, first)) {
        Some(name) => format!("{operation}:{name}"),
        None => operation.into(),
    }
}

/// The reference that a handler makes an instance through. A conditional has
/// the names of all its references.
pub(super) fn instance_target<'a>(
    graph: &Graph<'a, '_>,
    owner: &Owner,
    call: &'a CallExpression<'a>,
) -> String {
    match last_name(graph, owner.file, owner.state, &call.callee) {
        Some(name) => format!("call:{name}"),
        None => "call".into(),
    }
}

/// The name of the handler that a verb runs, such as `save` for a constant that
/// binds `save(s)`.
fn handler_name<'a>(
    graph: &Graph<'a, '_>,
    file: &str,
    state: Option<SymbolId>,
    verb: &'a Expression<'a>,
) -> Option<String> {
    let verb = verb.get_inner_expression();
    let bound = match verb {
        Expression::Identifier(id) => graph
            .symbol(file, id)
            .and_then(|key| graph.initializer(&key)),
        verb => Some(verb),
    };
    let handler = match bound {
        Some(Expression::CallExpression(call)) => &call.callee,
        _ => verb,
    };
    last_name(graph, file, state, handler)
}

/// What a request calls. Only `once` names a handler.
pub(super) fn request_target<'a>(
    graph: &Graph<'a, '_>,
    owner: &Owner,
    call: &'a CallExpression<'a>,
    operation: &str,
) -> String {
    let handler = (operation == "once")
        .then(|| call.arguments.first()?.as_expression())
        .flatten()
        .and_then(|verb| handler_name(graph, owner.file, owner.state, verb));
    match handler {
        Some(handler) => format!("{operation}:{handler}"),
        None => operation.into(),
    }
}

/// The name of the reference that a call or an element applies. Reports an
/// expression that names no single reference, such as a conditional.
pub(super) fn reference_target(graph: &Graph, owner: &Owner, start: u32) -> Result<String> {
    let Owner { file, state, .. } = *owner;
    let calls = &graph.facts.calls;
    let mut calls = calls.range((file.into(), start, 0)..=(file.into(), start, u32::MAX));
    let slot = graph.facts.slots.get(&(file.into(), start));
    let name = match slot {
        Some(((_, symbol), Some(member))) if Some(*symbol) == state => Some(member.clone()),
        Some(_) => {
            let text = graph.sources[file].program.source_text;
            text.get(start as usize + 1..).map(|text| {
                let text = text.trim_start();
                let end = text.find(|c: char| c.is_whitespace() || c == '/' || c == '>');
                text[..end.unwrap_or(text.len())].to_owned()
            })
        }
        None => calls
            .find(|(_, (_, ty, _))| matches!(ty, Ty::Pattern(..)))
            .map(|(_, (call, _, _))| call.callee.get_inner_expression())
            .filter(|callee| {
                !matches!(
                    callee,
                    Expression::ConditionalExpression(_) | Expression::LogicalExpression(_)
                )
            })
            .and_then(|callee| last_name(graph, file, state, callee)),
    };
    let kind = if slot.is_some() { "slot" } else { "call" };
    match name {
        Some(name) => Ok(format!("{kind}:{name}")),
        None => Err(graph.error(
            file,
            Span::new(start, start),
            "PLAN-12",
            "The compiler cannot tell which pattern reference this applies. Apply one by its \
             name, such as `s.editor`. To choose between references, give each case its own \
             element, as in `ready ? <s.view/> : <s.editor/>`.",
        )),
    }
}

/// The constant, the property, the attribute or the field of the state whose
/// value contains `start`.
fn holder<'a>(
    graph: &Graph<'a, '_>,
    owner: &Owner,
    node: &AstKind<'a>,
    start: u32,
) -> Option<String> {
    match node {
        AstKind::AssignmentExpression(a) if a.right.span().start <= start => {
            let name = match &a.left {
                AssignmentTarget::AssignmentTargetIdentifier(id) => Some(id.name.to_string()),
                target => member_name(
                    graph,
                    owner.file,
                    owner.state,
                    target.as_member_expression()?,
                ),
            };
            Some(format!("/set:{}", name?))
        }
        AstKind::VariableDeclarator(v) => {
            v.init.as_ref().filter(|init| init.span().start <= start)?;
            let mut names: Vec<_> =
                v.id.get_binding_identifiers()
                    .iter()
                    .map(|id| id.name.to_string())
                    .collect();
            names.sort();
            (!names.is_empty()).then(|| format!("/const:{}", names.join(",")))
        }
        AstKind::ObjectProperty(p) if p.value.span().start <= start => {
            let name = match &p.key {
                PropertyKey::Identifier(id) if p.computed => format!("[{}]", id.name),
                PropertyKey::StaticMemberExpression(m) if p.computed => {
                    format!("[{}]", m.property.name)
                }
                key => escaped(&key.static_name()?),
            };
            Some(format!("/key:{name}"))
        }
        AstKind::JSXAttribute(a) => {
            let JSXAttributeName::Identifier(name) = &a.name else {
                return None;
            };
            Some(format!("/key:{}", name.name))
        }
        _ => None,
    }
}

/// Where a site is in its pattern or handler: every constant, property,
/// attribute and field that holds it, every list whose `map` callback contains
/// it, and every list that a `push` adds it to, from the outside to the inside.
/// A list without a name leaves the name out.
fn place(graph: &mut Graph, owner: &Owner, start: u32) -> Result<String> {
    let Owner {
        file, body, state, ..
    } = *owner;
    let mut parts = Vec::new();
    let mut work = 0;
    for ((_, from, end), (call, operation, _)) in graph
        .facts
        .calls
        .range((file.into(), body.start, 0)..(file.into(), start, 0))
    {
        work += 1;
        if *end > start
            && let Ty::Method(_, method) = operation
            && matches!(method.as_str(), "map" | "push")
            && let Some(member) = call.callee.as_member_expression()
            && start >= member.span().end
        {
            let name = last_name(graph, file, state, member.object());
            parts.push((*from, format!("/{method}:{}", name.unwrap_or_default())));
        }
    }
    let holders = &graph.sources[file].holders;
    for (&from, node) in holders.range(body.start..=start) {
        work += 1;
        if node.span().end > start
            && let Some(name) = holder(graph, owner, node, start)
        {
            parts.push((from, name));
        }
    }
    graph.budget.charge(file, work)?;
    parts.sort_by_key(|(from, _)| *from);
    Ok(parts.into_iter().map(|(_, name)| name).collect())
}

/// Returns the path of each site in the lock. A path has the place of the site
/// and what the site calls, so no other site changes it.
///
/// A lock can also number the sites by their order. Only the source that the
/// lock was made from shows which site has which number. Without it, the author
/// decides about each entry.
pub(super) fn paths(
    graph: &mut Graph,
    owner: &Owner,
    sites: &[Site],
    decl: &mut Declarations,
) -> Result<Vec<String>> {
    let root = owner.root;
    let mut names = Vec::new();
    for site in sites {
        let place = place(graph, owner, site.start)?;
        names.push(format!("{root}{place}/{}", site.target));
    }
    let mut uses = Map::<&String, usize>::new();
    for name in &names {
        *uses.entry(name).or_default() += 1;
    }
    let mode = graph.request.lock_mode;
    let locked = |path: &String| {
        let lock = graph.request.lock.as_ref();
        lock.is_some_and(|lock| lock.has_site(path))
    };
    let mut paths = Vec::new();
    for (site, name) in sites.iter().zip(&names) {
        // Only the source that the lock was made from shows which site a number
        // stands for. In the other modes, a number is a removed site.
        let old = matches!(mode, LockMode::Stored | LockMode::NameSites)
            .then(|| format!("{root}{}{}", site.prefix, site.number))
            .filter(|path| locked(path) && !locked(name));
        if uses[name] > 1 && old.is_none() {
            let error = |start, message| {
                graph.error(owner.file, Span::new(start, start), "PLAN-12", message)
            };
            let other = sites
                .iter()
                .zip(&names)
                .find(|(other, used)| *used == name && other.start != site.start)
                .map_or(site.start, |(other, _)| other.start);
            let other = error(other, String::new());
            let (call, reference) = site.target.split_once(':').unwrap_or((&site.target, ""));
            let (call, example) = if matches!(call, "call" | "slot") {
                (reference, String::new())
            } else {
                (call, format!(", such as `const first = {call}(...)`"))
            };
            let hint = match site.prefix {
                // Other JSX cannot show a constant that holds an element.
                SLOT => {
                    " A child in a view has the name of the constant for its reference, such as \
                     `First` in `const First = s.editor` and `<First/>`."
                }
                // A constant outside a conditional would make both instances.
                DYNAMIC => {
                    " To make only one of them, use `if` and `else`, with the constant inside \
                     each branch."
                }
                _ => "",
            };
            return Err(error(
                site.start,
                format!(
                    "The compiler cannot tell `{call}` here from the one at line {}, column {}. \
                     Give each one a constant with its own name{example}.{hint}",
                    other.line, other.column
                ),
            ));
        }
        if let Some(old) = &old
            && mode == LockMode::NameSites
            && uses[name] == 1
        {
            decl.renames.push((old.clone(), name.clone()));
        }
        paths.push(old.unwrap_or_else(|| name.clone()));
    }
    Ok(paths)
}

pub(super) const REQUEST: &str = "/request/";
pub(super) const CALL: &str = "/call:";
pub(super) const SLOT: &str = "/slot:";
pub(super) const SEARCH: &str = "/searchText/";
pub(super) const NEAREST: &str = "/nearest/";
pub(super) const INTEGRITY: &str = "/integrity/";
pub(super) const DYNAMIC: &str = "/dynamic:";
