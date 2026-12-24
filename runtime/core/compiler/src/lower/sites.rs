//! Names the sites of a pattern and its handlers that have an identifier: its
//! requests and searches, the integrity that it requires, and the instances
//! that it makes through a reference (PLAN-12). A `fetch` in a handler is one of
//! the requests.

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

/// The length from which a digest stands for the text of an address.
const LONG_TEXT: usize = 4096;
/// The length of an address up to which the lock shows it.
const SHOWN_ADDRESS: usize = 120;

/// The start of the SHA-256 digest of `text`.
fn digest(text: &str) -> String {
    let hash = commonfabric_core_ir::bundle::content_hash(text.as_bytes());
    hash[..8].iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Returns `text` with the code of each of these characters.
fn coded(text: &str, characters: &[char]) -> String {
    let mut coded = String::with_capacity(text.len());
    for c in text.chars() {
        if characters.contains(&c) {
            coded += &format!("%{:02X}", u32::from(c));
        } else {
            coded.push(c);
        }
    }
    coded
}

/// A part of an address.
#[derive(Clone)]
enum Part {
    /// Text that the address always has.
    Fixed(String),

    /// A value in braces. `whole` tells it from others, and `shown` is what the
    /// lock can show of it.
    Value { whole: String, shown: String },
}

/// An address, or a value in it.
#[derive(Clone, Default)]
struct Address {
    parts: Vec<Part>,

    /// Whether this is certainly a text, which `+` joins to the other side.
    text: bool,
}

impl Address {
    fn fixed(text: &str) -> Self {
        // A brace stands for a value, and `|` separates the sides of a choice.
        let text = coded(&escaped(text), &['{', '}', '|']);
        let parts = (!text.is_empty()).then_some(Part::Fixed(text));
        Self {
            parts: parts.into_iter().collect(),
            text: true,
        }
    }

    fn value(whole: String, shown: String) -> Self {
        Self {
            parts: vec![Part::Value { whole, shown }],
            text: false,
        }
    }

    /// A value that is one of two.
    fn choice(first: &Self, second: &Self) -> Self {
        Self {
            text: first.text && second.text,
            ..Self::value(
                format!("{{{}|{}}}", first.whole(), second.whole()),
                format!("{{{}|{}}}", first.shown(), second.shown()),
            )
        }
    }

    /// A value that an operator, a function or a member gives. An operand that
    /// is a text begins with a quote, so that it differs from a number. A comma
    /// separates the operands, because [`escaped`] leaves none in a text.
    fn computed(operation: &str, operands: &[Self], shown: String) -> Self {
        let mut whole = operation.to_owned();
        for operand in operands {
            whole += if operand.text { ",\"" } else { "," };
            whole += &operand.whole();
        }
        Self::value(format!("{{{whole}}}"), shown)
    }

    /// The values that `...` takes from this list or record.
    fn spread(self) -> Self {
        Self::computed("...", &[self], "{}".into())
    }

    /// The text of this value and then of `next`.
    fn join(mut self, next: Self) -> Self {
        for part in next.parts {
            match (self.parts.last_mut(), part) {
                (Some(Part::Fixed(text)), Part::Fixed(more)) => text.push_str(&more),
                (_, part) => self.parts.push(part),
            }
        }
        self.text = true;
        self
    }

    /// The text that tells this address from others. It can hold a key.
    fn whole(&self) -> String {
        let parts = self.parts.iter().map(|part| match part {
            Part::Fixed(text) | Part::Value { whole: text, .. } => text.as_str(),
        });
        parts.collect()
    }

    /// The start of [`Self::whole`] that the lock can show. A query can hold a
    /// key, and a value can end in the middle of a query. So this ends at a
    /// character that separates the fields of a query, and at a fixed text that
    /// does not begin a path.
    fn shown(&self) -> String {
        let mut shown = String::new();
        for (index, part) in self.parts.iter().enumerate() {
            match part {
                Part::Fixed(text) => {
                    // A name and a password can stand before the host.
                    let host = index == 0 && text.starts_with("http") && !text.contains('@');
                    if !host && !text.starts_with("%2F") {
                        break;
                    }
                    let end = text.find(['?', '&', '=', '#']);
                    shown += &text[..end.unwrap_or(text.len())];
                    if end.is_some() {
                        break;
                    }
                }
                Part::Value {
                    whole,
                    shown: value,
                } => {
                    shown += value;
                    if whole != value {
                        break;
                    }
                }
            }
        }
        let end = shown.char_indices().nth(SHOWN_ADDRESS);
        if let Some((end, _)) = end {
            shown.truncate(end);
        }
        shown
    }
}

/// The name of the property that a member selects, or the expression that gives
/// the name.
fn property<'a>(
    member: &'a MemberExpression<'a>,
) -> std::result::Result<String, &'a Expression<'a>> {
    match (member.static_property_name(), member) {
        (None, MemberExpression::ComputedMemberExpression(member)) => Err(&member.expression),
        (name, _) => Ok(coded(
            &escaped(name.unwrap_or_default()),
            &['{', '}', '|', '?'],
        )),
    }
}

/// Reads the address that `expr` gives. A constant counts by what it holds, an
/// operator, a function, a member, a list or a record also by its operands, and
/// any other value by its name. `known` has the constants so far.
fn read_address<'a>(
    graph: &mut Graph<'a, '_>,
    owner: &Owner,
    file: &str,
    expr: &'a Expression<'a>,
    known: &mut Map<(String, SymbolId), Address>,
) -> Result<Address> {
    use Expression as E;
    let expr = expr.get_inner_expression();
    // The state is a parameter of the handler, so only its file has it.
    let state = owner.state.filter(|_| file == owner.file);
    let name_of = |graph: &Graph<'a, '_>, expr| {
        let name = last_name(graph, file, state, expr).unwrap_or_default();
        let name = format!("{{{}}}", coded(&name, &['{', '}', '|', '?']));
        Address::value(name.clone(), name)
    };
    let name = |graph: &Graph<'a, '_>| name_of(graph, expr);
    let mut read = |graph: &mut Graph<'a, '_>, expr| read_address(graph, owner, file, expr, known);
    let address = match expr {
        E::StringLiteral(text) => Address::fixed(&text.value),
        E::NumericLiteral(number) => {
            let mut fuel = commonfabric_core_oplib::Fuel::new(4096);
            match commonfabric_core_oplib::numeric::to_decimal(number.value, &mut fuel) {
                Ok(text) => Address {
                    text: false,
                    ..Address::fixed(&String::from_utf8_lossy(text.index_key()))
                },
                Err(_) => name(graph),
            }
        }
        E::BooleanLiteral(boolean) => Address {
            text: false,
            ..Address::fixed(&boolean.value.to_string())
        },
        E::ConditionalExpression(e) => {
            Address::choice(&read(graph, &e.consequent)?, &read(graph, &e.alternate)?)
        }
        E::LogicalExpression(e) => Address::choice(&read(graph, &e.left)?, &read(graph, &e.right)?),
        E::TemplateLiteral(template) => {
            let mut address = Address::fixed("");
            let mut values = template.expressions.iter();
            for quasi in &template.quasis {
                let text = quasi.value.cooked.unwrap_or(quasi.value.raw);
                address = address.join(Address::fixed(&text));
                if let Some(value) = values.next() {
                    address = address.join(read(graph, value)?);
                }
            }
            address
        }
        E::BinaryExpression(e) => {
            let left = read(graph, &e.left)?;
            let right = read(graph, &e.right)?;
            if e.operator.as_str() == "+" && (left.text || right.text) {
                left.join(right)
            } else {
                Address::computed(e.operator.as_str(), &[left, right], "{}".into())
            }
        }
        E::UnaryExpression(e) => {
            let operand = read(graph, &e.argument)?;
            Address::computed(e.operator.as_str(), &[operand], "{}".into())
        }
        E::CallExpression(call) => {
            let mut operands = vec![];
            let function = if let E::Identifier(id) = &call.callee {
                format!("{}()", id.name)
            } else if let Some(member) = call.callee.get_member_expr() {
                operands.push(read(graph, member.object())?);
                match property(member) {
                    Ok(property) => format!("{property}()"),
                    Err(computed) => {
                        operands.push(read(graph, computed)?);
                        "[]()".into()
                    }
                }
            } else {
                operands.push(read(graph, &call.callee)?);
                "()".into()
            };
            for argument in &call.arguments {
                operands.push(match argument {
                    Argument::SpreadElement(e) => read(graph, &e.argument)?.spread(),
                    argument => read(graph, argument.to_expression())?,
                });
            }
            let shown = match name(graph).shown() {
                none if none == "{}" => format!("{{{function}}}"),
                shown => shown,
            };
            Address::computed(&function, &operands, shown)
        }
        E::ArrayExpression(array) => {
            let mut operands = vec![];
            for element in &array.elements {
                operands.push(match element {
                    ArrayExpressionElement::SpreadElement(e) => read(graph, &e.argument)?.spread(),
                    ArrayExpressionElement::Elision(_) => Address::default(),
                    element => read(graph, element.to_expression())?,
                });
            }
            Address::computed("[]", &operands, name(graph).shown())
        }
        E::ObjectExpression(object) => {
            let mut operands = vec![];
            for property in &object.properties {
                match property {
                    ObjectPropertyKind::SpreadProperty(e) => {
                        operands.push(read(graph, &e.argument)?.spread());
                    }
                    ObjectPropertyKind::ObjectProperty(p) => {
                        operands.push(match (p.key.static_name(), p.key.as_expression()) {
                            (Some(key), _) => Address::fixed(&key),
                            (None, Some(key)) => read(graph, key)?,
                            (None, None) => Address::default(),
                        });
                        operands.push(read(graph, &p.value)?);
                    }
                }
            }
            Address::computed("{}", &operands, name(graph).shown())
        }
        E::Identifier(id) => {
            let key = graph.target(file, id);
            if let Some(address) = key.as_ref().and_then(|key| known.get(key)) {
                address.clone()
            } else if let Some(key) = key
                && let Some(
                    value @ (E::StringLiteral(_)
                    | E::NumericLiteral(_)
                    | E::BooleanLiteral(_)
                    | E::ConditionalExpression(_)
                    | E::LogicalExpression(_)
                    | E::TemplateLiteral(_)
                    | E::BinaryExpression(_)
                    | E::UnaryExpression(_)
                    | E::CallExpression(_)
                    | E::ChainExpression(_)
                    | E::ComputedMemberExpression(_)
                    | E::StaticMemberExpression(_)
                    | E::Identifier(_)),
                ) = graph.initializer(&key)
            {
                known.insert(key.clone(), name(graph));
                let address = read_address(graph, owner, &key.0, value, known)?;
                known.insert(key, address.clone());
                address
            } else {
                name(graph)
            }
        }
        _ => match expr.get_member_expr() {
            Some(member) => {
                let mut operands = vec![read(graph, member.object())?];
                let property = property(member);
                // The name of a member shows its object if that has only a name.
                let named = operands[0].whole() == name_of(graph, member.object()).whole();
                match property {
                    Ok(_) if named => name(graph),
                    Ok(property) => {
                        Address::computed(&format!(".{property}"), &operands, name(graph).shown())
                    }
                    Err(computed) => {
                        operands.push(read(graph, computed)?);
                        Address::computed("[]", &operands, name(graph).shown())
                    }
                }
            }
            None => name(graph),
        },
    };
    let whole = address.whole();
    graph.budget.charge(file, 1 + whole.len())?;
    Ok(if whole.len() > LONG_TEXT {
        Address {
            text: address.text,
            ..Address::value(format!("#{}", digest(&whole)), address.shown())
        }
    } else {
        address
    })
}

/// The address that a `fetch` sends to, for its name in the lock. A digest
/// stands for what the lock does not show.
fn address<'a>(
    graph: &mut Graph<'a, '_>,
    owner: &Owner,
    url: &'a Expression<'a>,
) -> Result<String> {
    let address = read_address(graph, owner, owner.file, url, &mut Map::new())?;
    let (whole, shown) = (address.whole(), address.shown());
    Ok(if whole == shown {
        shown
    } else {
        format!("{shown}?{}", digest(&whole))
    })
}

/// The method and the address of a `fetch` in a handler, such as
/// `fetch:POST:%2Fsave`. The operator binds a sink to such a call, so another
/// address makes another call of it.
pub(super) fn fetch_target<'a>(
    graph: &mut Graph<'a, '_>,
    owner: &Owner,
    call: &'a CallExpression<'a>,
) -> Result<String> {
    let mut target = String::from("fetch");
    let request = call.arguments.first().and_then(Argument::as_expression);
    let Some(Expression::ObjectExpression(request)) = request.map(|e| e.get_inner_expression())
    else {
        return Ok(target);
    };
    let field = |name: &str| {
        request.properties.iter().find_map(|property| {
            let ObjectPropertyKind::ObjectProperty(p) = property else {
                return None;
            };
            (p.key.static_name()? == name).then_some(&p.value)
        })
    };
    if let Some(Expression::StringLiteral(method)) =
        field("method").map(|e| e.get_inner_expression())
    {
        target += &format!(":{}", method.value);
    }
    if let Some(url) = field("url") {
        target += &format!(":{}", address(graph, owner, url)?);
    }
    Ok(target)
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
            let (call, example) = match site.prefix {
                CALL | SLOT | DYNAMIC => (reference, String::new()),
                // The call has no result for a constant to hold.
                FETCH => (
                    call,
                    ", such as `const first = () => { fetch(...); };`, and call it as `first()`"
                        .into(),
                ),
                _ => (call, format!(", such as `const first = {call}(...)`")),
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
pub(super) const FETCH: &str = "/fetch/";
