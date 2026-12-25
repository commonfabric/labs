//! Names the sites of a pattern and its handlers that have an identifier: its
//! requests and searches, the integrity that it requires, and the instances
//! that it makes through a reference (PLAN-12). A `fetch` in a handler is one of
//! the requests.

use super::*;
use crate::{
    LockMode, ast_lib::AstKind, syntax_lib::identifier::is_identifier_part, types::SymbolId,
};

/// The pattern or the handler that contains sites.
pub(super) struct Owner<'a> {
    /// The path of the pattern or the handler, which starts every name.
    pub root: &'a str,

    pub file: &'a str,
    pub body: Span,

    /// The parameter that holds the state. A name leaves it out, so that its
    /// spelling does not matter.
    pub state: Option<SymbolId>,

    pub params: &'a FormalParameters<'a>,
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

/// The field of the state that `list` names in a handler with these parameters:
/// `items` for `s.items`, and for a variable that the second parameter or
/// `const { items } = s` takes from the state.
pub(super) fn state_field(
    graph: &Graph,
    file: &str,
    params: &FormalParameters,
    list: &Expression,
) -> Option<String> {
    let list = list.get_inner_expression();
    if let Some(member) = list.as_member_expression() {
        return member.static_property_name().map(str::to_owned);
    }
    let Expression::Identifier(id) = list else {
        return None;
    };
    let (_, variable) = graph.symbol(file, id)?;
    let taken = |pattern: &BindingPattern| {
        let BindingPattern::ObjectPattern(object) = pattern else {
            return None;
        };
        let property = object.properties.iter().find(|property| {
            let id = property.value.get_binding_identifier();
            id.is_some_and(|id| id.symbol_id.get() == Some(variable))
        });
        Some(property?.key.static_name()?.into_owned())
    };
    let parameter = params.items.get(1).and_then(|p| taken(&p.pattern));
    parameter.or_else(|| {
        let from = graph.sources[file].taken.get(&variable)?;
        if from.each || from.kind != VariableDeclarationKind::Const {
            return None;
        }
        let state = self::parameter(params, 1)?;
        match from.value.get_inner_expression() {
            Expression::Identifier(id) if graph.symbol(file, id)?.1 == state => taken(from.pattern),
            _ => None,
        }
    })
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

/// What a request calls. Only `once` and `every` name a handler.
pub(super) fn request_target<'a>(
    graph: &Graph<'a, '_>,
    owner: &Owner,
    call: &'a CallExpression<'a>,
    operation: &str,
) -> String {
    let verb = match operation {
        "once" => call.arguments.first(),
        "every" => call.arguments.get(1),
        _ => None,
    };
    let handler = verb
        .and_then(|verb| verb.as_expression())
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

    /// Whether this is only a name, which the name of a property can follow.
    name: bool,
}

impl Address {
    fn fixed(text: &str) -> Self {
        // A brace stands for a value, and `|` separates the sides of a choice.
        let text = coded(&escaped(text), &['{', '}', '|']);
        let parts = (!text.is_empty()).then_some(Part::Fixed(text));
        Self {
            parts: parts.into_iter().collect(),
            text: true,
            name: false,
        }
    }

    fn value(whole: String, shown: String) -> Self {
        Self {
            parts: vec![Part::Value { whole, shown }],
            ..Self::default()
        }
    }

    /// A value that has only a name. A state field starts with `.`, and a
    /// parameter with `@`, so that neither looks like the other.
    fn named(whole: &str, shown: &str) -> Self {
        Self {
            name: true,
            ..Self::value(format!("{{{whole}}}"), format!("{{{shown}}}"))
        }
    }

    /// The name of a property of this value, which has only a name itself.
    fn property(mut self, property: &str) -> Self {
        let property = name_part(property);
        for part in &mut self.parts {
            if let Part::Value { whole, shown } = part {
                for name in [whole, shown] {
                    name.pop();
                    let dot = if name.ends_with('.') { "" } else { "." };
                    *name += &format!("{dot}{property}}}");
                }
            }
        }
        self
    }

    /// A value that is one of two. `rule` is what decides, as it is written.
    fn choice(rule: &str, first: &Self, second: &Self) -> Self {
        Self {
            text: first.text && second.text,
            ..Self::value(
                format!("{{{}|{}|{}}}", digest(rule), first.whole(), second.whole()),
                format!("{{{}|{}}}", first.shown(), second.shown()),
            )
        }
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
        self.name = false;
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
                    // A value can also be all that stands before the host.
                    let all = index + 1 == self.parts.len();
                    let begins = index == 0 || text.starts_with("%2F");
                    if !begins || !shows_host(text, all) {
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

/// Whether an address can show the text that it starts with. A name and a
/// password can stand before the host, so the host must be complete. `all` is
/// whether nothing follows the text.
fn shows_host(text: &str, all: bool) -> bool {
    let host = ["https%3A%2F%2F", "http%3A%2F%2F", "%2F%2F"];
    match host.iter().find_map(|start| text.strip_prefix(start)) {
        Some(host) => {
            let ends = host.contains("%2F") || host.contains(['?', '#']);
            !text.contains('@') && (all || host.is_empty() || ends)
        }
        None => text.starts_with("%2F"),
    }
}

/// A name for use in an address.
fn name_part(name: &str) -> String {
    coded(&escaped(name), &['{', '}', '|', '?'])
}

/// The path of what the variable takes from the value that `pattern` declares,
/// such as `.to` in `{ to: address }`.
fn path_in(pattern: &BindingPattern, variable: SymbolId) -> Option<String> {
    let rest = |rest: &BindingRestElement| {
        let path = path_in(&rest.argument, variable)?;
        Some(format!("...{path}"))
    };
    match pattern {
        BindingPattern::BindingIdentifier(id) => {
            (id.symbol_id.get() == Some(variable)).then(String::new)
        }
        BindingPattern::ObjectPattern(object) => {
            let mut properties = object.properties.iter();
            let path = properties.find_map(|property| {
                let path = path_in(&property.value, variable)?;
                let name = property.key.static_name().unwrap_or_default();
                Some(format!(".{}{path}", name_part(&name)))
            });
            path.or_else(|| object.rest.as_deref().and_then(rest))
        }
        BindingPattern::ArrayPattern(array) => {
            let mut elements = array.elements.iter().enumerate();
            let path = elements.find_map(|(index, element)| {
                let path = path_in(element.as_ref()?, variable)?;
                Some(format!(".{index}{path}"))
            });
            path.or_else(|| array.rest.as_deref().and_then(rest))
        }
        BindingPattern::AssignmentPattern(pattern) => path_in(&pattern.left, variable),
    }
}

/// Whether a value of this type stays as it is while a handler runs. Only a list
/// that the handler made, a map and a set can change, also inside a record.
fn is_fixed(ty: &Ty) -> bool {
    match ty {
        Ty::Array(_, mode) => *mode != crate::types::Mode::Mutable,
        Ty::Map(..) | Ty::Set(_) => false,
        Ty::Optional(ty) | Ty::Nullable(ty) | Ty::Available(ty) => is_fixed(ty),
        Ty::Union(types) | Ty::AnyOf(types) | Ty::Tuple(types) => types.iter().all(is_fixed),
        Ty::Record(fields) => fields.values().all(|field| is_fixed(&field.ty)),
        _ => true,
    }
}

/// Reads the addresses in the source.
struct Reader<'g, 'a, 'r> {
    graph: &'g mut Graph<'a, 'r>,
    owner: &'g Owner<'g>,

    /// The calls in the handler that change a list, a map or a set of its own.
    changes: Vec<Span>,

    /// The variables so far.
    known: Map<Key, Address>,

    /// How many variables are being read, each for the one before it.
    depth: usize,

    /// How many expressions and variables are being read, each for the one
    /// before it.
    steps: usize,
}

/// A chain of constants can go through many files, so the size of a file does
/// not limit it.
const MAX_STEPS: usize = 256;

impl<'a> Reader<'_, 'a, '_> {
    /// The parameter that holds the state. Only the file of the handler has it.
    fn state(&self, file: &str) -> Option<SymbolId> {
        self.owner.state.filter(|_| file == self.owner.file)
    }

    fn step<V>(&mut self, file: &str, read: impl FnOnce(&mut Self) -> Result<V>) -> Result<V> {
        if self.steps >= MAX_STEPS {
            let message = "the address of a `fetch` follows too many constants";
            return Err(crate::Diagnostic::error(file, "D16", message));
        }
        self.steps += 1;
        let value = read(self);
        self.steps -= 1;
        value
    }

    /// Reads the address that `expr` gives. A constant counts by what it holds.
    /// A parameter and a field count by their name. Every expression that this
    /// function does not know counts as it is written, so two of them never look
    /// the same.
    fn read(&mut self, file: &str, expr: &'a Expression<'a>) -> Result<Address> {
        self.step(file, |reader| reader.read_expression(file, expr))
    }

    fn read_expression(&mut self, file: &str, expr: &'a Expression<'a>) -> Result<Address> {
        use Expression as E;
        let expr = expr.get_inner_expression();
        let address = match expr {
            E::StringLiteral(text) => Address::fixed(&text.value),
            E::NumericLiteral(number) => {
                let mut fuel = commonfabric_core_oplib::Fuel::new(4096);
                match commonfabric_core_oplib::numeric::to_decimal(number.value, &mut fuel) {
                    Ok(text) => Address {
                        text: false,
                        ..Address::fixed(&String::from_utf8_lossy(text.index_key()))
                    },
                    Err(_) => self.written_address(file, expr)?,
                }
            }
            E::BooleanLiteral(boolean) => Address {
                text: false,
                ..Address::fixed(&boolean.value.to_string())
            },
            E::ConditionalExpression(e) => {
                let rule = self.written(file, e.test.span())?;
                let first = self.read(file, &e.consequent)?;
                Address::choice(&rule, &first, &self.read(file, &e.alternate)?)
            }
            E::LogicalExpression(e) => {
                let first = self.read(file, &e.left)?;
                Address::choice(e.operator.as_str(), &first, &self.read(file, &e.right)?)
            }
            E::TemplateLiteral(template) => {
                let mut address = Address::fixed("");
                let mut values = template.expressions.iter();
                for quasi in &template.quasis {
                    let text = quasi.value.cooked.unwrap_or(quasi.value.raw);
                    address = address.join(Address::fixed(&text));
                    if let Some(value) = values.next() {
                        address = address.join(self.read(file, value)?);
                    }
                }
                address
            }
            E::BinaryExpression(e) if e.operator.as_str() == "+" => {
                let left = self.read(file, &e.left)?;
                let right = self.read(file, &e.right)?;
                if left.text || right.text {
                    left.join(right)
                } else {
                    self.written_address(file, expr)?
                }
            }
            E::Identifier(id) => self.identifier(file, id.span)?,
            _ => {
                let member = expr.get_member_expr();
                let property = member.and_then(|member| {
                    let property = member.static_property_name()?;
                    Some((member.object(), property))
                });
                let object = match property {
                    Some((object, _)) => Some(self.read(file, object)?),
                    None => None,
                };
                match (object, property) {
                    (Some(object), Some((_, property))) if object.name => object.property(property),
                    _ => self.written_address(file, expr)?,
                }
            }
        };
        let whole = address.whole();
        self.graph.budget.charge(file, 1 + whole.len())?;
        Ok(if whole.len() > LONG_TEXT {
            Address {
                text: address.text,
                ..Address::value(format!("#{}", digest(&whole)), address.shown())
            }
        } else {
            address
        })
    }

    /// What a name stands for.
    fn identifier(&mut self, file: &str, name: Span) -> Result<Address> {
        let sources = self.graph.sources;
        let source = &sources[file];
        let spelled = &source.program.source_text[name.start as usize..name.end as usize];
        let Some(&symbol) = source.refs.get(&name.start) else {
            let spelled = name_part(spelled);
            return Ok(Address::named(&spelled, &spelled));
        };
        if Some(symbol) == self.state(file) {
            return Ok(Address::named(".", "."));
        }
        if let Some(parameter) = source.parameters.get(&symbol) {
            // An inner function can use a name of an outer one again.
            let mut name = "@".repeat(parameter.functions);
            if let BindingPattern::BindingIdentifier(id) = parameter.pattern {
                name += &name_part(&id.name);
            } else {
                if parameter.index > 0 {
                    name += &parameter.index.to_string();
                }
                name += &path_in(parameter.pattern, symbol).unwrap_or_default();
            }
            return Ok(Address::named(&name, &name));
        }
        // The analysis follows a constant that only gives a value another name.
        // Here the constant itself matters.
        let key = if source.decls.contains_key(&symbol) || source.taken.contains_key(&symbol) {
            (file.to_owned(), symbol)
        } else {
            let target = self.graph.target_at(file, name.start);
            target.unwrap_or_else(|| (file.to_owned(), symbol))
        };
        if let Some(address) = self.step(file, |reader| reader.variable(&key))? {
            return Ok(address);
        }
        // A function and a constant record have only their name.
        let shown = name_part(match sources[key.0.as_str()].decls.get(&key.1) {
            Some(AstKind::Function(f)) => f.id.as_ref().map_or(spelled, |id| &id.name),
            Some(AstKind::VariableDeclarator(v)) => {
                let id = v.id.get_binding_identifier();
                id.map_or(spelled, |id| &id.name)
            }
            _ => spelled,
        });
        let whole = if key.0 == self.owner.file {
            shown.clone()
        } else {
            format!("{}:{shown}", name_part(&key.0))
        };
        Ok(Address::named(&whole, &shown))
    }

    /// What the source gives to a variable, or `None` for a function and a
    /// constant record.
    fn variable(&mut self, key: &Key) -> Result<Option<Address>> {
        if let Some(address) = self.known.get(key) {
            return Ok(Some(address.clone()));
        }
        let sources = self.graph.sources;
        let source = &sources[key.0.as_str()];
        let declared = match source.decls.get(&key.1) {
            Some(AstKind::VariableDeclarator(declared)) => Some(*declared),
            _ => None,
        };
        let taken = source.taken.get(&key.1);
        let constant = self.graph.initializer(key);
        if declared.is_none() && taken.is_none()
            || matches!(
                constant,
                Some(
                    Expression::ObjectExpression(_)
                        | Expression::ArrowFunctionExpression(_)
                        | Expression::FunctionExpression(_)
                )
            )
        {
            return Ok(None);
        }
        // The value of a variable can use the variable itself.
        self.depth += 1;
        let itself = format!("{{#{}}}", self.depth);
        self.known
            .insert(key.clone(), Address::value(itself.clone(), itself));
        let ids = match (taken, declared) {
            (Some(taken), _) => taken.pattern.get_binding_identifiers(),
            (None, declared) => declared.map_or_else(Default::default, |declared| {
                declared.id.get_binding_identifiers()
            }),
        };
        let id = ids.iter().find(|id| id.symbol_id.get() == Some(key.1));
        let shown = id.map_or_else(String::new, |id| format!("{{{}}}", name_part(&id.name)));
        let place = id.map(|id| (key.0.clone(), id.span.start));
        let fixed = place
            .and_then(|place| self.graph.facts.bindings.get(&place))
            .is_some_and(is_fixed);

        let mut whole = String::new();
        let mut address = None;
        if let Some(taken) = taken {
            let path = path_in(taken.pattern, key.1).unwrap_or_default();
            let each = if taken.each { "each " } else { "" };
            let value = self.written(&key.0, taken.value.span())?;
            whole += &format!("{each}{value} {path}");
        } else if let Some(value) = constant {
            let value = self.read(&key.0, value)?;
            whole += &value.whole();
            address = fixed.then_some(value);
        } else if let Some(declared) = declared {
            whole += &self.written(&key.0, declared.span)?;
        }
        for assignment in source.assignments(key.1) {
            whole += ";";
            whole += &self.written(&key.0, assignment)?;
        }
        if !fixed {
            // A list can have several names, so every list counts with all changes.
            for index in 0..self.changes.len() {
                whole += ";";
                whole += &self.written(self.owner.file, self.changes[index])?;
            }
        }
        let address =
            address.unwrap_or_else(|| Address::value(format!("{{#{}}}", digest(&whole)), shown));
        self.depth -= 1;
        self.known.insert(key.clone(), address.clone());
        Ok(Some(address))
    }

    /// A value that counts as it is written. The lock shows what it is about, or
    /// the function that it calls.
    fn written_address(&mut self, file: &str, expr: &'a Expression<'a>) -> Result<Address> {
        let whole = format!("{{#{}}}", digest(&self.written(file, expr.span())?));
        let about = last_name(self.graph, file, self.state(file), expr);
        let function = || match expr {
            Expression::CallExpression(call) => match &call.callee {
                Expression::Identifier(id) => Some(id.name.as_str()),
                callee => callee
                    .get_member_expr()
                    .and_then(MemberExpression::static_property_name),
            },
            _ => None,
        };
        let shown = match about {
            Some(about) => coded(&about, &['{', '}', '|', '?']),
            None => function().map_or_else(String::new, |name| format!("{}()", name_part(name))),
        };
        Ok(Address::value(whole, format!("{{{shown}}}")))
    }

    /// The source text of `span` without its layout and comments. Each variable
    /// is replaced by what it stands for.
    fn written(&mut self, file: &str, span: Span) -> Result<String> {
        let length = (span.end - span.start) as usize;
        self.graph.budget.charge(file, 1 + length)?;
        let sources = self.graph.sources;
        let source = &sources[file];
        let text = source.program.source_text;
        // What stands for a part of the text, by where that part is.
        let mut parts = Map::new();
        let comments = &source.program.comments;
        let first = comments.partition_point(|comment| comment.span.start < span.start);
        for comment in &comments[first..] {
            if comment.span.start >= span.end {
                break;
            }
            parts.insert(comment.span.start, (comment.span.end, None));
        }
        for (&start, &(end, value)) in source.literals.range(span.start..span.end) {
            let literal = value.map_or_else(
                || text[start as usize..end as usize].to_owned(),
                |value| format!("{value:?}"),
            );
            self.graph.budget.charge(file, 1 + literal.len())?;
            parts.insert(start, (end, Some(literal)));
        }
        for &start in source.refs.range(span.start..span.end).map(|(at, _)| at) {
            let length = text[start as usize..].find(|c: char| !is_identifier_part(c));
            let end = length.map_or(span.end, |length| start + length as u32);
            let address = self.identifier(file, Span::new(start, end))?;
            // `{ to }` is short for `{ to: to }`.
            let property = match source.holders.get(&start) {
                Some(AstKind::ObjectProperty(property)) if property.shorthand => {
                    format!("{}:", &text[start as usize..end as usize])
                }
                _ => String::new(),
            };
            let quote = if address.text { "\"" } else { "" };
            let value = format!("{property}{{{quote}{}}}", address.whole());
            self.graph.budget.charge(file, 1 + value.len())?;
            parts.insert(start, (end, Some(value)));
        }
        let mut written = String::new();
        let mut gap = Gap::None;
        let mut at = span.start;
        for (start, (end, part)) in parts.into_iter().chain([(span.end, (span.end, None))]) {
            for (index, c) in text[at as usize..start as usize].char_indices() {
                if c.is_whitespace() {
                    gap = gap.max(if c == '\n' { Gap::Line } else { Gap::Space });
                } else {
                    let rest = &text[at as usize + index..start as usize];
                    separate(&mut written, std::mem::take(&mut gap), rest);
                    written.push(c);
                }
            }
            match part {
                Some(part) => {
                    separate(&mut written, std::mem::take(&mut gap), &part);
                    written += &part;
                }
                None => gap = gap.max(Gap::Space),
            }
            at = end;
        }
        self.graph.budget.charge(file, 1 + written.len())?;
        Ok(written)
    }
}

/// What stands between two parts of the source.
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Gap {
    #[default]
    None,
    Space,
    Line,
}

/// Prepares `written` for `next`. A gap stays only where the source means
/// something else without it, as in `typeof id`, in `a - -b` and before a line
/// that starts with `++`. A comma before a closing bracket goes, because
/// formatting adds it.
fn separate(written: &mut String, gap: Gap, next: &str) {
    let Some(last) = written.chars().next_back() else {
        return;
    };
    if last == ',' && next.starts_with([')', ']', '}']) {
        written.pop();
        return;
    }
    let twice = next.starts_with("++") || next.starts_with("--");
    let words = is_identifier_part(last) && next.starts_with(is_identifier_part);
    let signs = matches!(last, '+' | '-') && next.starts_with(last);
    match gap {
        Gap::Line if words || twice => written.push('\n'),
        Gap::Space | Gap::Line if words || signs => written.push(' '),
        _ => {}
    }
}

/// The address that a `fetch` sends to, for its name in the lock. A digest
/// stands for what the lock does not show.
fn address<'a>(
    graph: &mut Graph<'a, '_>,
    owner: &Owner,
    url: &'a Expression<'a>,
) -> Result<String> {
    let (file, body) = (owner.file, owner.body);
    let calls = (file.to_owned(), body.start, 0)..(file.to_owned(), body.end, 0);
    let mut changes = Vec::new();
    for ((_, start, end), (_, ty, _)) in graph.facts.calls.range(calls) {
        graph.budget.charge(file, 1)?;
        if let Ty::Method(list, method) = ty
            && !is_fixed(list)
            && matches!(method.as_str(), "push" | "set" | "add" | "delete")
        {
            changes.push(Span::new(*start, *end));
        }
    }
    let address = Reader {
        graph,
        owner,
        changes,
        known: Map::new(),
        depth: 0,
        steps: 0,
    }
    .read(owner.file, url)?;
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
        file,
        body,
        state,
        params,
        ..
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
            // A handler can give a list of the state a name of its own.
            let list = member.object();
            let own = matches!(list.get_inner_expression(), Expression::Identifier(_));
            let name = (own && method == "push")
                .then(|| state_field(graph, file, params, list))
                .flatten()
                .map(|field| escaped(&field))
                .or_else(|| last_name(graph, file, state, list));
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
