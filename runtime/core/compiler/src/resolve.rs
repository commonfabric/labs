//! Lexical call targets and closure environments over the checked module graph.

use crate::{
    Analysis, CompileRequest, Diagnostic,
    ast_lib::{AstKind, ast::*},
    frontend::Origin,
    limits::Budget,
    spans::{GetSpan, Span},
    types::{Facts, Fields, Key, Source, Ty},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

pub(crate) type Result<T> = std::result::Result<T, Diagnostic>;

/// A lexical binding and its constant projections, before alias substitution.
pub(crate) type Path = (Key, Vec<String>);

type CallSite = (String, u32, u32);
type Site = (String, u32);
pub(crate) type PatternHandlers = BTreeMap<CallSite, BTreeSet<CallSite>>;

/// Effective storage for one binding of a handler. Standalone declarations
/// keep their own schema when no pattern supplies the state.
pub(crate) struct HandlerState {
    pub pattern: Option<CallSite>,
    pub fields: Rc<Fields>,
}

fn fields(ty: &Ty) -> Rc<Fields> {
    match ty {
        Ty::Record(fields) | Ty::Row(_, fields) => fields.clone(),
        Ty::Instance(inner) => fields(inner),
        _ => Rc::default(),
    }
}

/// Nested types are shared. Charge only the text a shallow clone owns.
fn copied_text(ty: &Ty) -> usize {
    match ty {
        Ty::Literal(text) => text.index_key().len(),
        Ty::Numeric(name)
        | Ty::Author(name)
        | Ty::Namespace(name)
        | Ty::Builtin(name)
        | Ty::Method(_, name) => name.len(),
        Ty::Row(key, _)
        | Ty::Ref(key)
        | Ty::Generic(key)
        | Ty::Parameter(key, _)
        | Ty::Writer(key)
        | Ty::ReviewedWriter(key, _)
        | Ty::Policy(key) => key.0.len(),
        _ => 0,
    }
}

/// Exported write policies apply to the corresponding stored columns.
/// Keep the checked input schema shared unless an export adds a policy.
fn pattern_fields(types: &[Ty], budget: &mut Budget, entry: &str) -> Result<Rc<Fields>> {
    let mut state = fields(&types[0]);
    for (name, output) in types.get(1).and_then(Ty::fields).into_iter().flatten() {
        budget.charge(entry, 1 + name.len() + output.attributes.len())?;
        if !state.contains_key(name) {
            continue;
        }
        for attr in output.write_attributes() {
            let attrs = &state[name].attributes;
            budget.charge(entry, 1 + attrs.len())?;
            if attrs.iter().any(|(role, _)| role == &attr.0) {
                continue;
            }
            if Rc::strong_count(&state) > 1 {
                for (key, field) in state.iter() {
                    budget.charge(entry, 128 + key.len() + copied_text(&field.ty))?;
                    for (role, ty) in &field.attributes {
                        budget
                            .charge(entry, 96 + role.len() + ty.as_ref().map_or(0, copied_text))?;
                    }
                }
            }
            budget.charge(
                entry,
                96 + attr.0.len() + attr.1.as_ref().map_or(0, copied_text),
            )?;
            let field = Rc::make_mut(&mut state).get_mut(name).unwrap();
            field.attributes.push(attr.clone());
        }
    }
    Ok(state)
}

/// Both narrowing and checked bodies recognize the same constant field paths.
pub(crate) fn path(
    mut e: &Expression,
    resolve: impl FnOnce(&IdentifierReference) -> Option<Key>,
) -> Option<Path> {
    let mut names = vec![];
    while let Some(m) = e.as_member_expression() {
        let n = m.static_property_name()?;
        #[cfg(feature = "oxc-0-158")]
        let n = n.as_str()?;
        names.push(n.to_string());
        e = m.object();
    }
    let Expression::Identifier(id) = e else {
        return None;
    };
    names.reverse();
    Some((resolve(id)?, names))
}

fn aliases_state(source: &Source, key: &Key, state: &Key, budget: &mut Budget) -> Result<bool> {
    let mut owner = key.1;
    while owner != state.1 {
        budget.charge(&key.0, 8)?;
        if !source.constant.contains(&owner) {
            return Ok(false);
        }
        let Some(AstKind::VariableDeclarator(decl)) = source.decls.get(&owner) else {
            return Ok(false);
        };
        let Some(Expression::Identifier(id)) =
            decl.init.as_ref().map(Expression::get_inner_expression)
        else {
            return Ok(false);
        };
        let Some(next) = source.refs.get(&id.span.start) else {
            return Ok(false);
        };
        owner = *next;
    }
    Ok(true)
}

pub(crate) struct Graph<'a, 'b> {
    pub request: &'b CompileRequest,
    pub sources: &'b BTreeMap<&'a str, Source<'a>>,
    pub facts: Facts<'a>,
    pub exports: &'b BTreeMap<String, crate::frontend::Exports>,
    pub analysis: &'b Analysis,
    pub budget: &'b mut Budget,
}

#[derive(Clone, Copy)]
pub(crate) struct Body<'a> {
    pub params: &'a FormalParameters<'a>,
    pub body: &'a FunctionBody<'a>,
    pub expression: bool,
}

impl<'a> Body<'a> {
    pub(crate) fn function(f: &'a Function<'a>) -> Option<Self> {
        Some(Self {
            params: &f.params,
            body: f.body.as_deref()?,
            expression: false,
        })
    }

    pub fn arrow(f: &'a ArrowFunctionExpression<'a>) -> Self {
        Self {
            params: &f.params,
            body: &f.body,
            expression: f.expression,
        }
    }

    /// The value of each `return` in the body, without those of the functions
    /// inside it.
    pub fn return_values(self) -> Vec<&'a Expression<'a>> {
        let mut values = vec![];
        let mut pending: Vec<_> = self.body.statements.iter().collect();
        while let Some(statement) = pending.pop() {
            match statement {
                Statement::ReturnStatement(st) => values.extend(&st.argument),
                Statement::BlockStatement(st) => pending.extend(&st.body),
                Statement::IfStatement(st) => {
                    pending.push(&st.consequent);
                    pending.extend(&st.alternate);
                }
                Statement::SwitchStatement(st) => {
                    pending.extend(st.cases.iter().flat_map(|case| &case.consequent));
                }
                Statement::ForStatement(st) => pending.push(&st.body),
                Statement::ForOfStatement(st) => pending.push(&st.body),
                Statement::WhileStatement(st) => pending.push(&st.body),
                Statement::DoWhileStatement(st) => pending.push(&st.body),
                _ => {}
            }
        }
        values
    }

    /// The source of the parameters, whose defaults the function computes, and
    /// of the body.
    pub fn span(self) -> Span {
        Span::new(self.params.span.start, self.body.span.end)
    }

    /// The value of the `return` that ends the body, also inside a block.
    pub fn last_returned(self) -> Option<&'a Expression<'a>> {
        let mut statements = &self.body.statements;
        while let Some(Statement::BlockStatement(block)) = statements.last() {
            statements = &block.body;
        }
        match statements.last()? {
            Statement::ReturnStatement(st) => st.argument.as_ref(),
            _ => self.returned(),
        }
    }

    /// Every value that the body can return, and the number of statements in it.
    pub fn results(self) -> (Vec<&'a Expression<'a>>, usize) {
        let mut found = vec![];
        let mut count = 0;
        let mut rest: Vec<&'a Statement<'a>> = self.body.statements.iter().collect();
        while let Some(statement) = rest.pop() {
            count += 1;
            match statement {
                Statement::ExpressionStatement(st) if self.expression => found.push(&st.expression),
                Statement::ReturnStatement(st) => found.extend(&st.argument),
                Statement::BlockStatement(st) => rest.extend(&st.body),
                Statement::IfStatement(st) => {
                    rest.push(&st.consequent);
                    rest.extend(&st.alternate);
                }
                Statement::SwitchStatement(st) => {
                    rest.extend(st.cases.iter().flat_map(|case| &case.consequent))
                }
                Statement::ForStatement(st) => rest.push(&st.body),
                Statement::ForOfStatement(st) => rest.push(&st.body),
                Statement::WhileStatement(st) => rest.push(&st.body),
                Statement::DoWhileStatement(st) => rest.push(&st.body),
                _ => {}
            }
        }
        (found, count)
    }

    /// The value of a body that has only an expression or ends in a `return`.
    pub fn returned(self) -> Option<&'a Expression<'a>> {
        match self.body.statements.last()? {
            Statement::ExpressionStatement(st) if self.expression => Some(&st.expression),
            Statement::ReturnStatement(st) => st.argument.as_ref(),
            _ => None,
        }
    }
}

impl<'a> Graph<'a, '_> {
    /// The name in the source of the interface that declares a row.
    pub(crate) fn interface_name(&self, (file, id): &Key) -> &'a str {
        match self.sources[file.as_str()].decls.get(id) {
            Some(AstKind::TSInterfaceDeclaration(row)) => row.id.name.as_str(),
            _ => "Row",
        }
    }

    pub fn error(
        &self,
        file: &str,
        span: Span,
        rule: &str,
        message: impl Into<String>,
    ) -> Diagnostic {
        self.sources[file].error(file, span, rule, message)
    }

    pub fn symbol(&self, file: &str, id: &IdentifierReference) -> Option<Key> {
        self.sources[file].symbol(file, id)
    }

    pub fn target(&self, file: &str, id: &IdentifierReference) -> Option<Key> {
        self.target_at(file, id.span.start)
    }

    /// The declaration of the name that starts here.
    pub fn target_at(&self, file: &str, start: u32) -> Option<Key> {
        let key = (file.into(), *self.sources[file].refs.get(&start)?);
        match self.sources[file].origins.get(&key.1) {
            Some(Origin::Local(module, s)) => Some((module.clone(), *s)),
            _ => Some(key),
        }
    }

    /// Whether a name comes from the pattern language. The compiler's own
    /// module imports nothing, so it has no analysis.
    pub fn author(&self, file: &str, span: Span, name: &str) -> bool {
        self.analysis.get(file).is_some_and(|analysis| {
            analysis
                .references
                .iter()
                .any(|r| r.start == span.start && r.end == span.end && r.export == name)
        })
    }

    pub fn initializer(&self, key: &Key) -> Option<&'a Expression<'a>> {
        let src = &self.sources[key.0.as_str()];
        if src.constant.contains(&key.1)
            && let AstKind::VariableDeclarator(v) = src.decls.get(&key.1)?
        {
            return v.init.as_ref().map(Expression::get_inner_expression);
        }
        None
    }

    /// Follows each pattern's lexical references and transitive handler captures.
    /// Full call keys preserve declaration order for plan allocation.
    pub(crate) fn pattern_handlers(&mut self) -> Result<PatternHandlers> {
        let entry = &self.request.entry;
        let reachable = crate::lock::reachable(self.analysis, entry);
        self.budget.charge(entry, self.facts.calls.len())?;
        let mut patterns = BTreeMap::new();
        for (site, (_, op, _)) in &self.facts.calls {
            if reachable.contains(site.0.as_str()) && matches!(op,Ty::Author(n) if n=="pattern") {
                self.budget.charge(entry, 64 + site.0.len())?;
                patterns.insert(site.clone(), BTreeSet::new());
            }
        }
        for (site, handlers) in &mut patterns {
            let call = self.facts.calls[site].0;
            let Ok((file, body)) = self.resolved_callback(&site.0, call) else {
                // Lowering diagnoses an unresolved pattern callback. Its
                // handlers can still be explained as standalone declarations.
                continue;
            };
            let mut pending = vec![(file, body.span())];
            while let Some((file, span)) = pending.pop() {
                let source = &self.sources[file.as_str()];
                for (_, symbol) in source.refs.range(span.start..span.end) {
                    let (module, id) = match source.origins.get(symbol) {
                        Some(Origin::Local(module, id)) => (module, *id),
                        _ => (&file, *symbol),
                    };
                    self.budget.charge(entry, 8 + 3 * module.len())?;
                    let Some(init) = self.initializer(&(module.clone(), id)) else {
                        continue;
                    };
                    let start = init.span().start;
                    if let Some((key, (call, Ty::Author(name), _))) = self
                        .facts
                        .calls
                        .range((module.clone(), start, 0)..=(module.clone(), start, u32::MAX))
                        .next()
                        && name == "handler"
                        && reachable.contains(module.as_str())
                    {
                        self.budget.charge(entry, 64 + 2 * module.len())?;
                        if handlers.insert(key.clone()) {
                            pending.push((module.clone(), call.span));
                        }
                    }
                }
            }
        }
        Ok(patterns)
    }

    /// Shares each pattern's declared inputs across its handlers. A field
    /// absent from those inputs may be an external capture with a live policy.
    pub(crate) fn handler_states(
        &mut self,
        owners: &PatternHandlers,
    ) -> Result<BTreeMap<Site, Vec<HandlerState>>> {
        let entry = &self.request.entry;
        let mut states = BTreeMap::<Site, Vec<HandlerState>>::new();
        for (site, handlers) in owners {
            if handlers.is_empty() {
                continue;
            }
            let state = pattern_fields(&self.facts.calls[site].2, self.budget, entry)?;
            for (file, start, _) in handlers {
                self.budget.charge(entry, 96 + site.0.len() + file.len())?;
                states
                    .entry((file.clone(), *start))
                    .or_default()
                    .push(HandlerState {
                        pattern: Some(site.clone()),
                        fields: state.clone(),
                    });
            }
        }
        for ((file, start, _), (_, op, types)) in &self.facts.calls {
            if matches!(op,Ty::Author(n) if n=="handler") {
                self.budget.charge(entry, 96 + file.len())?;
                states.entry((file.clone(), *start)).or_insert_with(|| {
                    vec![HandlerState {
                        pattern: None,
                        fields: types.get(1).map(fields).unwrap_or_default(),
                    }]
                });
            }
        }
        Ok(states)
    }

    // Only a write through the handler state needs a writable instance slot.
    // Follow the same state aliases and positional helper arguments as lowering.
    pub fn replaced_instances(&mut self, file: &str, body: Body<'a>) -> Result<BTreeSet<String>> {
        let mut fields = BTreeSet::new();
        if self.facts.instance_writes.is_empty() {
            return Ok(fields);
        }
        let mut pending = vec![(file.to_owned(), body, 1)];
        let mut visited = BTreeSet::new();
        while let Some((file, body, index)) = pending.pop() {
            let Some(param) = body
                .params
                .items
                .get(index)
                .and_then(|p| p.pattern.get_binding_identifier())
                .and_then(|p| p.symbol_id.get())
            else {
                continue;
            };
            let state = (file.clone(), param);
            if !visited.insert(state.clone()) {
                continue;
            }
            let span = body.span();
            let source = &self.sources[file.as_str()];
            for (_, (owner, name)) in self
                .facts
                .instance_writes
                .range((file.clone(), span.start)..(file.clone(), span.end))
            {
                self.budget.charge(&file, 16 + name.len())?;
                if aliases_state(source, owner, &state, self.budget)? {
                    fields.insert(name.clone());
                }
            }
            for (_, (call, ty, _)) in self
                .facts
                .calls
                .range((file.clone(), span.start, 0)..(file.clone(), span.end, 0))
            {
                self.budget.charge(&file, 8)?;
                if !matches!(ty, Ty::Function(..)) {
                    continue;
                }
                let Expression::Identifier(id) = call.callee.get_inner_expression() else {
                    continue;
                };
                let Some(target) = self.target(&file, id) else {
                    continue;
                };
                let Some(helper) = self.helper(&target) else {
                    continue;
                };
                for (position, arg) in call.arguments.iter().enumerate() {
                    if let Some(Expression::Identifier(id)) =
                        arg.as_expression().map(Expression::get_inner_expression)
                        && let Some(key) = self.symbol(&file, id)
                        && aliases_state(source, &key, &state, self.budget)?
                    {
                        self.budget.charge(&file, 64 + target.0.len())?;
                        pending.push((target.0.clone(), helper, position));
                    }
                }
            }
        }
        Ok(fields)
    }

    pub fn helper(&self, key: &Key) -> Option<Body<'a>> {
        if let Some(AstKind::Function(f)) = self.sources[key.0.as_str()].decls.get(&key.1) {
            return Body::function(f);
        }
        match self.initializer(key)? {
            Expression::ArrowFunctionExpression(f) => Some(Body::arrow(f)),
            Expression::FunctionExpression(f) => Body::function(f),
            _ => None,
        }
    }

    /// Finds captured bindings by symbol, including those reached through
    /// nested helper calls. The caller selects only values in its environment.
    pub fn captures(&mut self, key: &Key, span: Span) -> Result<BTreeSet<Key>> {
        self.free(&key.0, span, BTreeSet::from([key.clone()]))
    }

    /// Whether each use of a parameter in `body` reads one of its fields, or
    /// all of them for `principalOf`. The tests other than `isUnavailable` need
    /// the row that holds the field.
    pub fn reads_only_fields(&self, file: &str, body: &Body) -> bool {
        let source = &self.sources[file];
        let span = body.span();
        let calls = (file.to_owned(), span.start, 0)..(file.to_owned(), span.end, 0);
        let calls = self.facts.calls.range(calls);
        let principals = calls.clone().filter_map(|(_, (call, callee, _))| {
            let value = call.arguments.first()?.as_expression()?;
            let named = matches!(callee, Ty::Author(name) if name == "principalOf");
            named.then(|| value.get_inner_expression().span().start)
        });
        let principals = BTreeSet::from_iter(principals);
        if calls.clone().any(|(_, (_, callee, _))| {
            matches!(callee, Ty::Author(name)
                if matches!(name.as_str(), "isReady" | "isRefused" | "isSyncing"))
        }) {
            return false;
        }
        let parameters = body.params.items.iter().filter_map(|p| {
            let name = p.pattern.get_binding_identifier()?;
            name.symbol_id.get()
        });
        let parameters = BTreeSet::from_iter(parameters);
        source
            .refs
            .range(span.start..span.end)
            .filter(|(_, symbol)| parameters.contains(symbol))
            .all(|(at, _)| source.accesses.contains_key(at) || principals.contains(at))
    }

    /// Finds each symbol that a callback, or a helper it calls, refers to.
    pub fn callback_symbols(&mut self, file: &str, span: Span) -> Result<BTreeSet<Key>> {
        self.free(file, span, BTreeSet::new())
    }

    fn free(&mut self, file: &str, span: Span, mut seen: BTreeSet<Key>) -> Result<BTreeSet<Key>> {
        let mut free = BTreeSet::new();
        let mut todo = vec![(file.to_owned(), span)];
        while let Some((file, span)) = todo.pop() {
            let src = &self.sources[file.as_str()];
            for &s in src.refs.range(span.start..span.end).map(|(_, s)| s) {
                self.budget.charge(&file, file.len() + 1)?;
                let k = (file.clone(), s);
                if let Some(f) = self.helper(&k)
                    && seen.insert(k.clone())
                {
                    todo.push((file.clone(), f.span()))
                }
                free.insert(k);
            }
        }
        Ok(free)
    }

    /// The function that a call receives as its only argument. The options of a
    /// pattern can follow its function.
    fn callback_argument(
        &self,
        file: &str,
        call: &'a CallExpression<'a>,
    ) -> Option<&'a Expression<'a>> {
        let arg = match call.arguments.as_slice() {
            [arg] => arg,
            [arg, _] if matches!(self.operation(file, call), Ok(Ty::Author(n)) if n == "pattern") => {
                arg
            }
            _ => return None,
        };
        arg.as_expression().map(Expression::get_inner_expression)
    }

    /// Resolves a callback in its defining module, including a named re-export.
    pub fn resolved_callback(
        &self,
        file: &str,
        call: &'a CallExpression<'a>,
    ) -> Result<(String, Body<'a>)> {
        if let Some(Expression::Identifier(id)) = self.callback_argument(file, call)
            && let Some(key) = self.target(file, id)
            && let Some(body) = self.helper(&key)
        {
            return Ok((key.0, body));
        }
        Ok((file.into(), self.callback(file, call)?))
    }

    pub fn callback(&self, file: &str, call: &'a CallExpression<'a>) -> Result<Body<'a>> {
        match self.callback_argument(file, call) {
            Some(Expression::ArrowFunctionExpression(f)) => return Ok(Body::arrow(f)),
            Some(Expression::FunctionExpression(f)) => {
                if let Some(body) = Body::function(f) {
                    return Ok(body);
                }
            }
            _ => {}
        }
        Err(self.error(file, call.span, "PLAN-4", "use a single function callback"))
    }

    pub fn declaration(&self, file: &str, call: &CallExpression) -> String {
        self.sources[file]
            .decls
            .values()
            .find_map(|d| {
                if let AstKind::VariableDeclarator(v) = d
                    && v.init.as_ref()?.get_inner_expression().span() == call.span
                {
                    Some(v.id.get_binding_identifier()?.name.to_string())
                } else {
                    None
                }
            })
            .unwrap_or_else(|| "default".into())
    }

    /// Starts a call of a helper. From here on, the types in the body of a
    /// generic function are those of a call with these parameter types.
    pub fn enter(
        &mut self,
        key: &Key,
        parameters: &Rc<Vec<Ty>>,
        file: &str,
        call: Span,
    ) -> Result<()> {
        let work = self
            .facts
            .select(key, parameters)
            .ok_or_else(|| self.error(file, call, "PLAN-14", "missing checked type arguments"))?;
        self.budget.charge(file, work)
    }

    pub fn checked(&self, file: &str, span: Span) -> Result<&Ty> {
        self.facts
            .expressions
            .get(&(file.into(), span.start, span.end))
            .ok_or_else(|| self.error(file, span, "PLAN-14", "missing checked expression type"))
    }

    pub fn operation(&self, file: &str, call: &CallExpression) -> Result<&Ty> {
        self.facts
            .calls
            .get(&(file.into(), call.span.start, call.span.end))
            .map(|(_, t, _)| t)
            .ok_or_else(|| self.error(file, call.span, "PLAN-4", "unresolved call target"))
    }

    pub fn writes(&self, file: &str, call: &CallExpression) -> bool {
        self.facts.writes.contains(&(file.into(), call.span.start))
    }
}
