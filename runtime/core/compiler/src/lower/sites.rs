//! Names the sites of a pattern that keep stored state: its requests, and the
//! children that it applies through a reference (PLAN-12).

use super::*;
use crate::{LockMode, ast_lib::AstKind};

/// A call or an element that owns stored state.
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

/// What a lock shows about a request. A request does not continue one of
/// another group. The lock does not show which operation of `Other` it is.
#[derive(PartialEq, Eq)]
enum Request {
    Agent,
    Dialog,
    Other,
}

impl Request {
    fn of(target: &str) -> Self {
        match target {
            "agent" => Self::Agent,
            "llmDialog" => Self::Dialog,
            _ => Self::Other,
        }
    }

    fn locked(lock: &crate::PlanLock, path: &str) -> Self {
        let policy = format!("{path}:MaxConfidentiality");
        if lock.policies.active.contains_key(&policy) {
            Self::Agent
        } else if lock.handlers.active.contains_key(&format!("{path}/append")) {
            Self::Dialog
        } else {
            Self::Other
        }
    }
}

/// The name that an expression is about, without the variable it starts from.
/// With `follow` this is the handler that a constant such as `save(s)` binds.
/// Otherwise it is the collection at the start of a chain such as
/// `s.tasks.filter(open)`.
fn last_name<'a>(
    graph: &Graph<'a, '_>,
    file: &str,
    expr: &'a Expression<'a>,
    follow: bool,
) -> Option<String> {
    let mut expr = expr.get_inner_expression();
    for _ in 0..64 {
        expr = match expr {
            Expression::Identifier(id) => {
                let init = graph
                    .symbol(file, id)
                    .and_then(|key| graph.initializer(&key))
                    .filter(|init| follow && matches!(init, Expression::CallExpression(_)));
                let Some(init) = init else {
                    return Some(id.name.to_string());
                };
                init
            }
            Expression::StaticMemberExpression(member) => {
                let mut names = vec![member.property.name.as_str()];
                let mut object = member.object.get_inner_expression();
                while let Expression::StaticMemberExpression(member) = object {
                    names.push(member.property.name.as_str());
                    object = member.object.get_inner_expression();
                }
                names.reverse();
                return Some(names.join("."));
            }
            Expression::CallExpression(call) => match call.callee.get_inner_expression() {
                Expression::StaticMemberExpression(member) if !follow => {
                    member.object.get_inner_expression()
                }
                callee if follow => return last_name(graph, file, callee, false),
                _ => call
                    .arguments
                    .first()?
                    .as_expression()?
                    .get_inner_expression(),
            },
            _ => return None,
        };
    }
    None
}

/// What a request calls. Only `once` names a handler.
pub(super) fn request_target<'a>(
    graph: &Graph<'a, '_>,
    file: &str,
    call: &'a CallExpression<'a>,
    operation: &str,
) -> String {
    let handler = (operation == "once")
        .then(|| call.arguments.first()?.as_expression())
        .flatten()
        .and_then(|handler| last_name(graph, file, handler, true));
    match handler {
        Some(handler) => format!("{operation}:{handler}"),
        None => operation.into(),
    }
}

/// The name of the reference that a call or an element applies.
pub(super) fn reference_target(graph: &Graph, file: &str, start: u32) -> String {
    let calls = &graph.facts.calls;
    let mut calls = calls.range((file.into(), start, 0)..=(file.into(), start, u32::MAX));
    let slot = graph.facts.slots.get(&(file.into(), start));
    let name = match slot {
        Some((_, Some(member))) => Some(member.clone()),
        // The tag is the name of a variable.
        Some((_, None)) => {
            let text = graph.sources[file].program.source_text;
            text.get(start as usize + 1..).map(|text| {
                let end = text.find(|c: char| c.is_whitespace() || c == '/' || c == '>');
                text[..end.unwrap_or(text.len())].to_owned()
            })
        }
        None => calls
            .find(|(_, (_, ty, _))| matches!(ty, Ty::Pattern(..)))
            .and_then(|(_, (call, _, _))| last_name(graph, file, &call.callee, false)),
    };
    let kind = if slot.is_some() { "slot" } else { "call" };
    format!("{kind}:{}", name.unwrap_or_default())
}

/// The constant or the property whose value contains `start`.
fn holder(node: &AstKind, start: u32) -> Option<String> {
    match node {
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
                key => key.static_name()?.into_owned(),
            };
            Some(format!("/key:{name}"))
        }
        _ => None,
    }
}

/// Where a site is in the pattern body, from the outside to the inside: the
/// lists whose `map` callback contains it, the nearest constant that holds it,
/// and the properties inside that constant. A list without a name leaves the
/// name out.
fn place(graph: &mut Graph, file: &str, body: Span, start: u32) -> Result<String> {
    let mut parts = Vec::new();
    let mut work = 0;
    for ((_, from, end), (call, operation, _)) in graph
        .facts
        .calls
        .range((file.into(), body.start, 0)..(file.into(), start, 0))
    {
        work += 1;
        if *end > start
            && matches!(operation, Ty::Method(_, name) if name == "map")
            && let Some(member) = call.callee.as_member_expression()
            && start >= member.span().end
        {
            let name = last_name(graph, file, member.object(), false);
            parts.push((*from, format!("/map:{}", name.unwrap_or_default())));
        }
    }
    let holders = &graph.sources[file].holders;
    for (&from, node) in holders.range(body.start..=start).rev() {
        work += 1;
        if node.span().end > start
            && let Some(name) = holder(node, start)
        {
            parts.push((from, name));
            if matches!(node, AstKind::VariableDeclarator(_)) {
                break;
            }
        }
    }
    graph.budget.charge(file, work)?;
    parts.sort_by_key(|(from, _)| *from);
    Ok(parts.into_iter().map(|(_, name)| name).collect())
}

/// Returns true if the lock names a site of this kind in the pattern. The lock
/// was then made from a source whose sites have names.
fn names_some(lock: &crate::PlanLock, root: &str, prefix: &str) -> bool {
    let kind = prefix.trim_start_matches('/');
    let start = format!("{root}/");
    let mut paths = lock.derived_sites.active.keys();
    paths.any(|path| {
        path.starts_with(&start)
            && !crate::lock::is_numbered(path)
            && if prefix == REQUEST {
                lock.relations.active.contains_key(path)
            } else {
                path.rsplit('/').next().is_some_and(|n| n.starts_with(kind))
            }
    })
}

/// Returns the path of each site in the lock. A path has the place of the site
/// and what the site calls, so no other site changes it.
///
/// A lock can also number the sites by their order. Only the source that the
/// lock was made from shows which site has which number. Without it, one site
/// continues the only entry of its kind, and the author decides about several.
pub(super) fn paths(
    graph: &mut Graph,
    root: &str,
    file: &str,
    body: Span,
    sites: &[Site],
    decl: &mut Declarations,
) -> Result<Vec<String>> {
    let request = graph.request;
    let numbers = |prefix: &str| {
        let locked = request
            .lock
            .iter()
            .flat_map(|l| l.derived_sites.active.keys());
        let start = format!("{root}{prefix}");
        locked
            .filter(|path| {
                path.strip_prefix(&start)
                    .is_some_and(|n| n.parse::<u32>().is_ok())
            })
            .cloned()
            .collect::<Set<_>>()
    };
    let mut locked = Map::new();
    let mut names = Vec::new();
    for site in sites {
        locked
            .entry(site.prefix)
            .or_insert_with(|| numbers(site.prefix));
        let place = place(graph, file, body, site.start)?;
        names.push(format!("{root}{place}/{}", site.target));
    }
    let mut uses = Map::<&String, usize>::new();
    for name in &names {
        *uses.entry(name).or_default() += 1;
    }
    let mut paths = Vec::new();
    for (site, name) in sites.iter().zip(&names) {
        let numbered = &locked[site.prefix];
        let of_kind = sites.iter().filter(|s| s.prefix == site.prefix).count();
        let old = match request.lock_mode {
            LockMode::Stored | LockMode::NameSites => {
                Some(format!("{root}{}{}", site.prefix, site.number))
                    .filter(|path| numbered.contains(path))
            }
            LockMode::Check | LockMode::Update if of_kind == 1 && numbered.len() == 1 => {
                numbered.first().cloned().filter(|path| {
                    request.lock.as_ref().is_some_and(|lock| {
                        let same = Request::locked(lock, path) == Request::of(&site.target);
                        (site.prefix != REQUEST || same) && !names_some(lock, root, site.prefix)
                    })
                })
            }
            _ => None,
        };
        let named = |lock: &crate::PlanLock| lock.derived_sites.active.contains_key(name);
        let old = old.filter(|_| !request.lock.as_ref().is_some_and(named));
        let unclear = uses[name] > 1 || name.ends_with(':');
        if unclear && old.is_none() {
            return Err(graph.error(
                file,
                Span::new(site.start, site.start),
                "PLAN-12",
                "The compiler cannot tell this request or child from another one here. Give each \
                 one a constant with its own name.",
            ));
        }
        let Some(old) = old else {
            paths.push(name.clone());
            continue;
        };
        let update = request.lock_mode == LockMode::Update;
        if update || (request.lock_mode == LockMode::NameSites && uses[name] == 1) {
            decl.renames.push((old.clone(), name.clone()));
        }
        paths.push(if update { name.clone() } else { old });
    }
    Ok(paths)
}

pub(super) const REQUEST: &str = "/request/";
pub(super) const CALL: &str = "/call:";
pub(super) const SLOT: &str = "/slot:";
