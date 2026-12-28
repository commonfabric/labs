//! Source-order checking with one flow environment per function.
use super::*;

impl Ty {
    fn without_local_effect(self) -> Self {
        match self {
            T::Function(args, result, effect) => {
                T::Function(args, result, effect.without(Effect::LOCAL))
            }
            ty => ty,
        }
    }

    fn contains_local_collection(&self) -> bool {
        match self {
            T::Map(..) | T::Set(_) => true,
            T::Record(fields) | T::Row(_, fields) => fields
                .values()
                .any(|field| field.ty.contains_local_collection()),
            T::Tuple(items) | T::Union(items) | T::AnyOf(items) => {
                items.iter().any(T::contains_local_collection)
            }
            T::Array(item, _)
            | T::Optional(item)
            | T::Nullable(item)
            | T::Writable(item)
            | T::Available(item)
            | T::Vector(item)
            | T::Verb(item)
            | T::AdmitsSender(item)
            | T::RequiresOwner(item)
            | T::Instance(item)
            | T::Guest(_, item)
            | T::Method(item, _) => item.contains_local_collection(),
            T::Function(args, result, _) => {
                args.iter().any(T::contains_local_collection) || result.contains_local_collection()
            }
            T::Handler(a, b) | T::Pattern(a, b) => {
                a.contains_local_collection() || b.contains_local_collection()
            }
            _ => false,
        }
    }
}

impl<'a> Checker<'a, '_> {
    pub(super) fn identifier(&mut self, id: &IdentifierReference) -> Result<Ty> {
        let s = id.span;
        if let Some((_, symbol)) = self.symbol(id)
            && self.source().type_only.contains(&symbol)
        {
            return Err(self.error(s, "type-only import used as a value"));
        }
        if let Some(o) = self.origin(id) {
            return self.value(o, s);
        }
        match id.name.as_str() {
            "undefined" => Ok(T::Undefined),
            "NaN" | "Infinity" => Ok(T::Number),
            "Math" | "JSON" | "Object" | "Array" | "Number" | "String" | "Boolean" | "BigInt"
            | "Uint8Array" | "Temporal" => Ok(T::Builtin(id.name.to_string())),
            n => Err(self.bad(s, &format!("unresolved name {n}"))),
        }
    }
    pub(super) fn value(&mut self, o: Origin, s: Span) -> Result<Ty> {
        match o {
            Origin::Author(n)
                if self
                    .table
                    .exports
                    .get(n.as_str())
                    .is_some_and(|e| !e.type_only) =>
            {
                Ok(T::Author(n))
            }
            Origin::Namespace(f) => Ok(T::Namespace(f)),
            Origin::Local(f, id) => self.at(&f, |c| {
                let key = (f.clone(), id);
                c.recursive(&key, s)?;
                if let Some(t) = c.values.get(&key) {
                    return Ok(t.clone());
                }
                if c.active.contains(&key) {
                    return Err(c.bad(s, "write an explicit return type for recursion"));
                }
                c.once(|c| match c.source().decls.get(&id).copied() {
                    Some(AstKind::Function(func)) => c.function(func),
                    Some(AstKind::VariableDeclarator(v)) => c.variable(v),
                    _ => Err(c.bad(s, "unresolved value declaration")),
                })
            }),
            _ => Err(self.bad(s, "expected a value export")),
        }
    }
    /// Checks a declaration at its first use. The result serves every use, so
    /// it depends on nothing that is known at this one, and errors are final.
    pub(super) fn once(&mut self, check: impl FnOnce(&mut Self) -> Result<Ty>) -> Result<Ty> {
        let flow = std::mem::take(&mut self.flow);
        let loops = std::mem::take(&mut self.loops);
        let comparisons = std::mem::take(&mut self.comparisons);
        let ty = check(self);
        self.flow = flow;
        self.loops = loops;
        self.comparisons = comparisons;
        ty
    }
    fn bind(&mut self, p: &'a BindingPattern<'a>, ty: Ty) -> Result<()> {
        self.step(|c| {
            match p {
                BindingPattern::BindingIdentifier(id) => {
                    c.save(id.span, &ty)?;
                    let place = (c.file.clone(), id.span.start);
                    c.facts.bindings.insert(place, ty.clone());
                    c.values.insert(c.key(id)?, ty);
                }
                BindingPattern::ObjectPattern(o) => {
                    for f in &o.properties {
                        let k = c.property_key(&f.key)?;
                        let reads = c.session_reads;
                        let value = c.member(ty.clone(), &k, f.span)?;
                        if reads != c.session_reads {
                            // Only a use of this binding reads the session field.
                            c.session_reads = reads;
                            for id in f.value.get_binding_identifiers() {
                                c.session_bindings.insert(c.key(id)?);
                            }
                        }
                        c.bind(&f.value, value)?
                    }
                    if let Some(r) = &o.rest {
                        let mut fs = ty
                            .fields()
                            .ok_or_else(|| c.bad(o.span, "expected a record"))?
                            .clone();
                        for f in &o.properties {
                            fs.remove(&c.property_key(&f.key)?);
                        }
                        let others = T::Record(fs.into());
                        c.record_at(r.argument.span(), &others);
                        c.bind(&r.argument, others)?
                    }
                }
                BindingPattern::ArrayPattern(a) => {
                    for (i, p) in a.elements.iter().enumerate() {
                        if let Some(p) = p {
                            let x = c.index(ty.clone(), T::Numeric(i.to_string()), p.span())?;
                            c.bind(p, x)?
                        }
                    }
                    if let Some(r) = &a.rest {
                        let T::Array(item, _) = &ty else {
                            return Err(c.bad(r.span, "only an array has a rest here"));
                        };
                        c.bind(&r.argument, (**item).clone().array())?
                    }
                }
                BindingPattern::AssignmentPattern(a) => {
                    // A default replaces `undefined` and keeps `null`.
                    let base = ty.without_absence();
                    c.checked(&a.right, &base)?;
                    c.record_at(a.span, &base);
                    c.bind(&a.left, base)?
                }
            }
            Ok(())
        })
    }
    /// The type of an array literal that a pattern takes apart, as in
    /// `const [a, b] = [1, "x"]`. As in TypeScript it is a tuple, so each
    /// variable has the type of its own element.
    fn taken_apart(
        &mut self,
        pattern: &'a BindingPattern<'a>,
        e: &'a Expression<'a>,
    ) -> Result<Option<Ty>> {
        let pattern = match pattern {
            BindingPattern::AssignmentPattern(a) => &a.left,
            pattern => pattern,
        };
        let (BindingPattern::ArrayPattern(parts), Expression::ArrayExpression(list)) =
            (pattern, e.get_inner_expression())
        else {
            return Ok(None);
        };
        if parts.rest.is_some()
            || parts.elements.len() > list.elements.len()
            || list.elements.iter().any(|item| !item.is_expression())
        {
            return Ok(None);
        }
        self.step(|c| {
            let mut types = vec![];
            for (i, item) in list.elements.iter().enumerate() {
                let item = item.to_expression();
                let part = parts.elements.get(i).and_then(|part| part.as_ref());
                let nested = match part {
                    Some(part) => c.taken_apart(part, item)?,
                    None => None,
                };
                types.push(match nested {
                    Some(tuple) => tuple,
                    None => c.expr(item, None)?.wide(),
                });
            }
            Ok(Some(T::Tuple(types.into())))
        })
    }

    fn variable(&mut self, v: &'a VariableDeclarator<'a>) -> Result<Ty> {
        let key =
            v.id.get_binding_identifier()
                .map(|i| self.key(i))
                .transpose()?;
        if let Some(k) = &key {
            if let Some(t) = self.values.get(k) {
                return Ok(t.clone());
            }
            if !self.active.insert(k.clone()) {
                return Err(self.bad(v.span, "write a result type for recursion"));
            }
        }
        let expected = v
            .type_annotation
            .as_ref()
            .map(|a| self.annotation(&a.type_annotation))
            .transpose()?;
        if let (Some(k), Some(Expression::ArrowFunctionExpression(f))) = (&key, &v.init)
            && let Some(ret) = &f.return_type
        {
            let ty = self.once(|c| {
                let args = c.parameters(&f.params, &[])?;
                let result = c.annotation(&ret.type_annotation)?;
                Ok(T::Function(args.into(), result.into(), Effect::STATE))
            })?;
            self.values.insert(k.clone(), ty);
        }
        let reads = self.session_reads;
        let arrow = matches!(v.init, Some(Expression::ArrowFunctionExpression(_)));
        if let (true, Some(k)) = (arrow, &key) {
            self.defining.push(k.clone());
        }
        let t = match (&v.init, expected) {
            (None, None) => return Err(self.bad(v.span, "write a type or initializer")),
            (None, Some(t)) => t,
            (Some(e), Some(t)) => {
                let actual = self.checked(e, &t)?;
                if let T::Instance(output) = &t
                    && let Expression::CallExpression(call) = e.get_inner_expression()
                    && self
                        .facts
                        .applications
                        .contains_key(&(self.file.clone(), call.span.start))
                {
                    self.facts
                        .instance_args
                        .insert((self.file.clone(), call.span.start), (**output).clone());
                }
                if matches!(actual, T::Handler(..)) {
                    actual
                } else {
                    if let Some(k) = &key
                        && matches!(t, T::Union(_))
                        && matches!(actual, T::Record(_) | T::Literal(_))
                    {
                        self.flow.facts.insert((k.clone(), vec![]), actual);
                    }
                    t
                }
            }
            (Some(e), None) => {
                let t = match self.taken_apart(&v.id, e)? {
                    Some(tuple) => self.checked(e, &tuple)?,
                    None => self.expr(e, None)?,
                };
                if v.kind == VariableDeclarationKind::Const {
                    t
                } else {
                    t.wide()
                }
            }
        };
        if arrow && key.is_some() {
            self.defining.pop();
        }
        let t = if key
            .as_ref()
            .is_some_and(|key| self.source().module.contains(&key.1))
        {
            t.without_local_effect()
        } else {
            t
        };
        if let Some(k) = key {
            self.active.remove(&k);
        }
        if reads != self.session_reads {
            for id in v.id.get_binding_identifiers() {
                self.session_bindings.insert(self.key(id)?);
            }
        }
        if matches!(t, T::Function(..)) && v.type_annotation.is_some() {
            return Err(self.bad(v.span, "use a function declaration or a query input"));
        }
        if self.bodies.is_empty() && matches!(t, T::Set(_) | T::Map(..)) {
            return Err(self.error(v.span, "Map and Set are local to a function"));
        }
        self.bind(&v.id, t.clone())?;
        Ok(t)
    }
    pub(super) fn parameters(
        &mut self,
        p: &'a FormalParameters<'a>,
        context: &[Ty],
    ) -> Result<Vec<Ty>> {
        if p.rest.is_some() {
            return Err(self.bad(p.span, "write fixed parameters"));
        }
        let mut types = vec![];
        for (i, param) in p.items.iter().enumerate() {
            let mut t = if let Some(a) = &param.type_annotation {
                let ty = self.annotation(&a.type_annotation)?;
                if let Some(expected) = context.get(i) {
                    let expected = match &param.initializer {
                        Some(_) => expected.without_absence(),
                        None => expected.clone(),
                    };
                    self.require(&expected, &ty, param.span)?
                }
                ty
            } else if let (None, Some(e)) = (context.get(i), &param.initializer) {
                let ty = self.expr(e, None)?.wide();
                if matches!(ty, T::Undefined | T::Null | T::Void) {
                    return Err(self.bad(
                        param.span,
                        "write the type of the parameter, because its default names none, as in \
                         `value?: string` or `value: string | null = null`",
                    ));
                }
                widened(ty, e)
            } else {
                context
                    .get(i)
                    .cloned()
                    .ok_or_else(|| self.bad(param.span, "write a parameter type"))?
            };
            if (param.optional || param.initializer.is_some())
                && matches!(t, T::Undefined | T::Void)
            {
                return Err(self.bad(
                    param.span,
                    "give the parameter a type with a value, as in `value?: string`",
                ));
            }
            if param.optional {
                t = t.optional()
            }
            // A default stands for `undefined`, so the body never finds that,
            // and a caller can leave the argument out.
            if let Some(e) = &param.initializer {
                let inner = t.without_absence();
                self.checked(e, &inner)?;
                if param.type_annotation.is_some() {
                    let place = (self.file.clone(), param.pattern.span().start);
                    self.facts.bindings.insert(place, inner.clone());
                }
                self.bind(&param.pattern, inner)?;
                t = t.optional();
            } else {
                self.bind(&param.pattern, t.clone())?;
            }
            types.push(t);
        }
        Ok(types)
    }
    pub(super) fn function(&mut self, f: &'a Function<'a>) -> Result<Ty> {
        Ok(self.function_with_write(f, &[])?.0)
    }

    /// Returns the first mutation when checking the body of an inline callback.
    pub(super) fn function_with_write(
        &mut self,
        f: &'a Function<'a>,
        context: &[Ty],
    ) -> Result<(Ty, Option<(Effect, Span)>)> {
        let body = f.body.as_ref().ok_or_else(|| {
            self.bad(
                f.span,
                "write one function implementation without overloads",
            )
        })?;
        if f.r#async || f.generator || f.declare {
            return Err(self.bad(f.span, "write a synchronous function"));
        }
        let unused = std::mem::take(&mut self.result_unused);
        let key = f.id.as_ref().map(|id| self.key(id)).transpose()?;
        if f.type_parameters.is_some() && (key.is_none() || f.is_expression()) {
            return Err(self.bad(f.span, "write a named generic function declaration"));
        }
        if let Some(k) = &key {
            if let Some(params) = &f.type_parameters
                && !self.active.contains(k)
            {
                // Check the body before any call supplies concrete arguments.
                // A particular call could make an invalid return type fit.
                if !self.facts.generic.contains_key(k) {
                    let types = self.open_parameters(Some(params))?;
                    self.instantiate(k, f, params, types, f.span)?;
                }
                return Ok((T::Generic(k.clone()), None));
            }
            if let Some(t) = self.values.get(k) {
                return Ok((t.clone(), None));
            }
            self.active.insert(k.clone());
        }
        let reads = self.session_reads;
        let prior = self.enter(key.is_none() && !unused);
        let args = self.parameters(&f.params, context)?;
        let result = f
            .return_type
            .as_ref()
            .map(|t| self.annotation(&t.type_annotation))
            .transpose()?;
        if let (Some(k), Some(t)) = (&key, &result) {
            self.values.insert(
                k.clone(),
                T::Function(args.clone().into(), t.clone().into(), Effect::STATE),
            );
        }
        if let Some(k) = &key {
            self.functions.push((k.clone(), result.is_some()));
            self.defining.push(k.clone());
        }
        let whole = Span::new(f.params.span.start, body.span.end);
        let (mut ty, mut write) = self.body(prior, whole, body, args, result, false)?;
        // A caller cannot see the local values of a function at module scope.
        if key
            .as_ref()
            .is_some_and(|key| self.source().module.contains(&key.1))
        {
            ty = ty.without_local_effect();
            write = write.map(|(effect, site)| (effect.without(Effect::LOCAL), site));
            write = write.filter(|(effect, _)| *effect != Effect::PURE);
        }
        if key.is_some() {
            self.functions.pop();
            self.defining.pop();
        }
        if let Some(k) = key {
            self.active.remove(&k);
            if reads != self.session_reads {
                self.session_bindings.insert(k.clone());
            }
            self.values.insert(k, ty.clone());
        }
        self.save(f.id.as_ref().map_or(f.span, |id| id.span), &ty)?;
        Ok((ty, write))
    }

    pub(super) fn arrow(
        &mut self,
        f: &'a ArrowFunctionExpression<'a>,
        ctx: &[Ty],
        result: Option<Ty>,
    ) -> Result<(Ty, Option<(Effect, Span)>)> {
        if f.r#async || f.type_parameters.is_some() {
            return Err(self.bad(f.span, "write a synchronous arrow with concrete parameters"));
        }
        if f.params.items.len() > ctx.len() && !ctx.is_empty() {
            return Err(self.error(f.span, "too many callback parameters"));
        }
        let inline = !std::mem::take(&mut self.result_unused) && !ctx.is_empty();
        let prior = self.enter(inline);
        let args = self.parameters(&f.params, ctx)?;
        let expected = if let Some(a) = &f.return_type {
            Some(self.annotation(&a.type_annotation)?)
        } else {
            result.clone()
        };
        let (t, write) = self.body(prior, f.span, &f.body, args, expected, f.expression)?;
        if let (Some(want), T::Function(_, actual, _)) = (result, &t) {
            self.require(actual, &want, f.span)?
        }
        Ok((t, write))
    }
    /// Starts the checks of a function, which has its own flow, and returns that
    /// of the code around it. A default of a parameter runs in each call that
    /// needs it, so what it writes and calls belongs to the function.
    fn enter(&mut self, inline: bool) -> (Flow, bool) {
        let outer = std::mem::replace(&mut self.gives_no_change, !inline);
        let prior = std::mem::take(&mut self.flow);
        for (path, ty) in prior.facts.iter() {
            let (root, fields) = path;
            if fields.is_empty() && self.sources[root.0.as_str()].stable.contains(&root.1)
                || self.fixed(path)
            {
                self.flow.facts.insert(path.clone(), ty.clone());
            }
        }
        (prior, outer)
    }

    /// Checks the statements of a function that `enter` started. The function
    /// covers `whole`, with its parameters.
    fn body(
        &mut self,
        (prior, outer): (Flow, bool),
        whole: Span,
        body: &'a FunctionBody<'a>,
        args: Vec<Ty>,
        expected: Option<Ty>,
        expression: bool,
    ) -> Result<(Ty, Option<(Effect, Span)>)> {
        self.bodies.push(body.span);
        let mut results = vec![];
        let ends = if expression
            && let [Statement::ExpressionStatement(st)] = body.statements.as_slice()
        {
            let ty = self.expr(&st.expression, expected.as_ref())?;
            let ty = self.given(&st.expression, ty, expected.as_ref());
            results.push((ty, st.expression.span(), in_place(&st.expression)));
            true
        } else {
            self.block(&body.statements, expected.as_ref(), &mut results)?
        };
        self.bodies.pop();
        self.gives_no_change = outer;
        let write = std::mem::replace(&mut self.flow, prior).effect;
        // A callback can assign the variables of the code around it.
        self.forget_assigned(whole);
        if !ends {
            if let Some(t) = &expected
                && !self.assignable(&T::Undefined, t)?
            {
                return Err(self.error(
                    body.span,
                    "The function can end without a `return`, but its declared result \
                     cannot be `undefined`. Return a value on every path.",
                ));
            }
            results.push((T::Undefined, body.span, vec![]))
        }
        if results.len() > 1 {
            self.facts
                .several_ends
                .insert((self.file.clone(), body.span.start));
        }
        let result = if let Some(t) = expected {
            for (x, ..) in results {
                self.require(&x, &t, body.span)?
            }
            t
        } else {
            let opens = results.iter().any(|(_, at, _)| {
                let key = (self.file.clone(), at.start, at.end);
                self.facts.handler_returns.get(&key) == Some(&true)
            });
            // A `return` of a call without a result gives nothing, as an end
            // without a `return` does.
            if results
                .iter()
                .any(|(ty, ..)| !matches!(ty, T::Undefined | T::Void))
            {
                for (ty, ..) in &mut results {
                    if *ty == T::Void {
                        *ty = T::Undefined;
                    }
                }
            }
            let mut it = results.into_iter();
            let (first, _, mut all) = it.next().unwrap_or((T::Void, body.span, vec![]));
            let mut t = first.wide();
            for (x, at, written) in it {
                t = match self.join_values((t, &all), (x.wide(), &written), at) {
                    Err(e) if opens && e.rule == "Unresolved type" => {
                        return Err(self.error(at, calls::OPENS_ONE_TYPE));
                    }
                    joined => joined?,
                };
                all = both(all, written);
            }
            t
        };
        // An inline reducer returns its accumulator to the next iteration
        // within the same function.
        if result.contains_local_collection()
            && !self
                .inline_reducer
                .is_some_and(|reducer| std::ptr::eq(reducer, body))
        {
            return Err(self.error(body.span, "Map and Set must stay in the function"));
        }
        Ok((
            T::Function(
                args.into(),
                result.into(),
                write.map_or(Effect::PURE, |(effect, _)| effect),
            ),
            write,
        ))
    }
    /// The type that a function gives with `e`. A function that ends with a
    /// change gives no value (LANG-35), where JavaScript gives one. An inline
    /// callback and a function with a declared result keep the type of `e`.
    fn given(&self, e: &Expression, ty: Ty, expected: Option<&Ty>) -> Ty {
        if self.gives_no_change && expected.is_none() && self.facts.only_changes(&self.file, e) {
            T::Undefined
        } else {
            ty
        }
    }

    fn block(
        &mut self,
        stmts: &'a [Statement<'a>],
        expected: Option<&Ty>,
        results: &mut Results<'a>,
    ) -> Result<bool> {
        let mut ends = false;
        for st in stmts {
            ends |= self.statement(st, expected, results)?
        }
        Ok(ends)
    }
    /// Checks an expression whose value is not used. A comma separates several,
    /// as in the update of a `for` loop.
    fn effects(&mut self, e: &'a Expression<'a>) -> Result<()> {
        if let Expression::SequenceExpression(steps) = e.without_parentheses() {
            for step in &steps.expressions {
                self.effects(step)?;
            }
        } else {
            self.expr(e, None)?;
        }
        Ok(())
    }
    /// Checks the condition that decides whether a loop goes on. Only a `break`
    /// ends a loop whose condition is `true`.
    fn test_round(&mut self, test: &'a Expression<'a>) -> Result<()> {
        self.condition(test)?;
        if matches!(test.without_parentheses(), Expression::BooleanLiteral(b) if b.value) {
            return Ok(());
        }
        let facts = self.flow.facts.clone();
        self.narrow(test, false)?;
        arrive(&mut self.breaks, &self.flow.facts);
        self.flow.facts = facts;
        self.narrow(test, true)
    }
    fn declaration(&mut self, d: &'a Declaration<'a>) -> Result<()> {
        use Declaration::*;
        match d {
            VariableDeclaration(v) => {
                if v.declare {
                    // The compiler's own module names its operations so.
                    if let ([d], crate::frontend::DATES) = (&v.declarations[..], self.file.as_str())
                        && let Some(id) = d.id.get_binding_identifier()
                    {
                        let builtin = T::Builtin(id.name.to_string());
                        self.values.insert(self.key(id)?, builtin);
                        return Ok(());
                    }
                    return Err(self.bad(v.span, "ambient declaration"));
                }
                for d in &v.declarations {
                    if let Some(id) = d.id.get_binding_identifier()
                        && self.exchange.contains_key(&self.key(id)?)
                    {
                        continue;
                    }
                    let reads = self.session_reads;
                    self.variable(d)?;
                    self.session_reads = reads;
                }
            }
            FunctionDeclaration(f) => {
                if f.type_parameters.is_some() && !self.bodies.is_empty() {
                    return Err(self.bad(f.span, "declare a generic function at module scope"));
                }
                let reads = self.session_reads;
                self.function(f)?;
                self.session_reads = reads;
            }
            TSTypeAliasDeclaration(a) => {
                if a.declare {
                    return Err(self.bad(a.span, "ambient declaration"));
                }
                let args = self.open_parameters(a.type_parameters.as_deref())?;
                self.expand(self.key(&a.id)?.1, &args, a.span)?;
            }
            TSInterfaceDeclaration(i) => {
                if i.declare {
                    return Err(self.bad(i.span, "ambient declaration"));
                }
                let args = self.open_parameters(i.type_parameters.as_deref())?;
                self.expand(self.key(&i.id)?.1, &args, i.span)?;
            }
            ClassDeclaration(_)
            | TSEnumDeclaration(_)
            | TSModuleDeclaration(_)
            | TSGlobalDeclaration(_)
            | TSImportEqualsDeclaration(_) => {
                return Err(self.bad(d.span(), "write a record or function declaration"));
            }
        }
        Ok(())
    }
    /// Checks a `switch` and reports whether every path through it leaves the
    /// code around it. Cases without statements share those of the next case.
    fn switch(
        &mut self,
        sw: &'a SwitchStatement<'a>,
        expected: Option<&Ty>,
        results: &mut Results<'a>,
    ) -> Result<bool> {
        let ty = self.expr(&sw.discriminant, None)?;
        let mut left = alternatives(&ty);
        let finite = finite(&ty);
        // What holds in each case, and where no case matched so far.
        let mut known = vec![];
        // Whether the discriminant still has the value that the cases test.
        let mut unchanged = true;
        let mut seen = vec![];
        for case in &sw.cases {
            let Some(test) = &case.test else {
                known.push(None);
                continue;
            };
            let value = self.expr(test, None)?;
            if seen.contains(&value) {
                return Err(self.error(test.span(), "duplicate case"));
            }
            self.comparable(&ty, &value, "===", test.span())?;
            left.retain(|t| *t != value);
            unchanged &= !self.changes_any(test.span());
            let before = self.flow.facts.clone();
            if unchanged {
                self.refine(&sw.discriminant, &value, true)?;
            }
            known.push(Some(std::mem::replace(&mut self.flow.facts, before)));
            if single(&value) {
                if unchanged {
                    self.refine(&sw.discriminant, &value, false)?;
                }
                seen.push(value);
            }
        }
        let default = sw.cases.iter().any(|case| case.test.is_none());
        if finite && !default && !left.is_empty() {
            return Err(self.error(
                sw.span,
                "non-exhaustive switch, add the missing cases or `default`",
            ));
        }
        let otherwise = std::mem::take(&mut self.flow.facts);
        let around = self.breaks.take();
        let mut shared: Option<Known> = None;
        for (index, (case, known)) in sw.cases.iter().zip(known).enumerate() {
            let known = known.unwrap_or_else(|| otherwise.clone());
            self.flow.facts = match shared.take() {
                Some(other) => self.either(known, &other, case.span)?,
                None => known,
            };
            if !self.block(&case.consequent, expected, results)? {
                if !case.consequent.is_empty() && index + 1 < sw.cases.len() {
                    let message = "end each case with `break`, `continue`, `return` or `throw`";
                    return Err(self.error(case.span, message));
                }
                shared = Some(std::mem::take(&mut self.flow.facts));
            }
        }
        let mut after = std::mem::replace(&mut self.breaks, around);
        if let Some(facts) = &shared {
            arrive(&mut after, facts);
        }
        if !default && !finite {
            arrive(&mut after, &otherwise);
        }
        let ends = after.is_none();
        self.flow.facts = after.unwrap_or_default();
        Ok(ends)
    }

    /// What holds where one of two cases matched. A value that each of them
    /// narrows has one of the two types.
    fn either(&mut self, mut known: Known, other: &Known, span: Span) -> Result<Known> {
        if known.unreachable {
            return Ok(other.clone());
        }
        if other.unreachable {
            return Ok(known);
        }
        for (path, ty) in std::mem::take(&mut known.facts) {
            if let Some(also) = other.get(&path) {
                let ty = if *also == ty {
                    ty
                } else {
                    self.union(vec![also.clone(), ty], span)?
                };
                known.insert(path, ty);
            }
        }
        Ok(known)
    }

    pub(super) fn statement(
        &mut self,
        st: &'a Statement<'a>,
        expected: Option<&Ty>,
        results: &mut Results<'a>,
    ) -> Result<bool> {
        use Statement::*;
        self.step(|c| {
            if let Some(d) = st.as_declaration() {
                c.declaration(d)?;
                return Ok(false);
            }
            match st {
                EmptyStatement(_) | ImportDeclaration(_) | ExportAllDeclaration(_) => {}
                ExportNamedDeclaration(e) => {
                    if let Some(d) = &e.declaration {
                        c.declaration(d)?
                    }
                }
                ExportDefaultDeclaration(e) => {
                    if let Some(x) = e.declaration.as_expression() {
                        c.expr(x, None)?;
                    } else if let ExportDefaultDeclarationKind::FunctionDeclaration(f) =
                        &e.declaration
                    {
                        c.function(f)?;
                    } else {
                        return Err(c.bad(e.span, "write a value export"));
                    }
                }
                ExpressionStatement(e) => c.effects(&e.expression)?,
                BlockStatement(b) => return c.block(&b.body, expected, results),
                ReturnStatement(r) => {
                    let (t, at) = if let Some(e) = &r.argument {
                        let ty = c.expr(e, expected)?;
                        let ty = c.given(e, ty, expected);
                        (ty, e.get_inner_expression().span())
                    } else {
                        (T::Undefined, r.span)
                    };
                    if let Some(w) = expected {
                        c.require(&t, w, r.span)?
                    }
                    results.push((t, at, r.argument.as_ref().map(in_place).unwrap_or_default()));
                    return Ok(true);
                }
                ThrowStatement(t) => {
                    c.expr(&t.argument, None)?;
                    return Ok(true);
                }
                BreakStatement(_) => {
                    arrive(&mut c.breaks, &c.flow.facts);
                    return Ok(true);
                }
                ContinueStatement(_) => {
                    arrive(&mut c.continues, &c.flow.facts);
                    return Ok(true);
                }
                IfStatement(i) => {
                    let reads = c.session_reads;
                    c.condition(&i.test)?;
                    let guard = c.session_guard;
                    c.session_guard |= reads != c.session_reads;
                    let original = c.flow.facts.clone();
                    c.narrow(&i.test, true)?;
                    let a = c.statement(&i.consequent, expected, results)?;
                    let yes = std::mem::replace(&mut c.flow.facts, original);
                    c.narrow(&i.test, false)?;
                    let b = if let Some(alt) = &i.alternate {
                        c.statement(alt, expected, results)?
                    } else {
                        false
                    };
                    if !a {
                        if b {
                            c.flow.facts = yes
                        } else {
                            meet(&mut c.flow.facts, &yes)
                        }
                    }
                    c.session_guard = guard;
                    return Ok(a && b);
                }
                SwitchStatement(sw) => return c.switch(sw, expected, results),
                ForOfStatement(f) => {
                    let t = c
                        .expr(&f.right, None)?
                        .item()
                        .ok_or_else(|| c.error(f.span, "expected an iterable"))?;
                    let ForStatementLeft::VariableDeclaration(v) = &f.left else {
                        return Err(c.bad(f.span, "declare a loop variable"));
                    };
                    let known = results.len();
                    return c.repeat(
                        f.span,
                        |c| {
                            results.truncate(known);
                            arrive(&mut c.breaks, &c.flow.facts);
                            for d in &v.declarations {
                                c.bind(&d.id, t.clone())?
                            }
                            c.statement(&f.body, expected, results)
                        },
                        |_| Ok(()),
                    );
                }
                ForStatement(f) => {
                    if let Some(init) = &f.init {
                        if let ForStatementInit::VariableDeclaration(v) = init {
                            for d in &v.declarations {
                                c.variable(d)?;
                            }
                        } else if let Some(x) = init.as_expression() {
                            c.effects(x)?;
                        }
                    }
                    let known = results.len();
                    return c.repeat(
                        f.span,
                        |c| {
                            results.truncate(known);
                            if let Some(e) = &f.test {
                                c.test_round(e)?;
                            }
                            c.statement(&f.body, expected, results)
                        },
                        |c| {
                            if let Some(e) = &f.update {
                                c.effects(e)?;
                            }
                            Ok(())
                        },
                    );
                }
                WhileStatement(w) => {
                    let known = results.len();
                    return c.repeat(
                        w.span,
                        |c| {
                            results.truncate(known);
                            c.test_round(&w.test)?;
                            c.statement(&w.body, expected, results)
                        },
                        |_| Ok(()),
                    );
                }
                DoWhileStatement(w) => {
                    let known = results.len();
                    return c.repeat(
                        w.span,
                        |c| {
                            results.truncate(known);
                            c.statement(&w.body, expected, results)
                        },
                        |c| c.test_round(&w.test),
                    );
                }
                DebuggerStatement(_)
                | ForInStatement(_)
                | LabeledStatement(_)
                | TryStatement(_)
                | WithStatement(_)
                | TSExportAssignment(_)
                | TSNamespaceExportDeclaration(_)
                | VariableDeclaration(_)
                | FunctionDeclaration(_)
                | ClassDeclaration(_)
                | TSTypeAliasDeclaration(_)
                | TSInterfaceDeclaration(_)
                | TSEnumDeclaration(_)
                | TSModuleDeclaration(_)
                | TSGlobalDeclaration(_)
                | TSImportEqualsDeclaration(_) => {
                    return Err(c.bad(st.span(), "unsupported statement"));
                }
            }
            Ok(false)
        })
    }
}

/// Whether the type has one value.
fn single(ty: &Ty) -> bool {
    matches!(
        ty,
        T::Literal(_) | T::Numeric(_) | T::IntLiteral(_) | T::Boolean(_) | T::Undefined | T::Null
    )
}

/// What the `return` statements of a function give, each with the expressions
/// that write it there.
type Results<'a> = Vec<(Ty, Span, Written<'a, 'a>)>;

/// The type of a default. A text that is written in it does not limit the
/// parameter, or a field of it, to that text.
fn widened(ty: Ty, e: &Expression) -> Ty {
    match (&ty, e.get_inner_expression()) {
        _ if ty.string_enum() && written(e) => T::String,
        (T::Record(fields), Expression::ObjectExpression(o)) => {
            let mut fields = (**fields).clone();
            for property in &o.properties {
                if let ObjectPropertyKind::ObjectProperty(p) = property
                    && let Some(name) = p.key.static_name().filter(|_| !p.computed)
                    && let Some(field) = fields.get_mut(name.as_ref())
                {
                    field.ty = widened(field.ty.clone(), &p.value);
                }
            }
            T::Record(fields.into())
        }
        _ => ty,
    }
}

/// Whether each value that `e` can give is a text that stands in it.
fn written(e: &Expression) -> bool {
    match e.get_inner_expression() {
        Expression::StringLiteral(_) => true,
        Expression::ConditionalExpression(c) => written(&c.consequent) && written(&c.alternate),
        _ => false,
    }
}

/// Whether the cases of a `switch` can name every value of the type. A string
/// or a number can always have another value.
pub(crate) fn finite(ty: &Ty) -> bool {
    alternatives(ty).iter().all(single)
}

/// The types that a test for equality tells apart.
fn alternatives(ty: &Ty) -> Vec<Ty> {
    match ty {
        T::Union(cases) => cases.to_vec(),
        T::Bool => vec![T::Boolean(false), T::Boolean(true)],
        T::Optional(value) => [alternatives(value), vec![T::Undefined]].concat(),
        T::Nullable(value) => [alternatives(value), vec![T::Null]].concat(),
        T::Parameter(_, Some(bound)) => alternatives(bound),
        _ => vec![ty.clone()],
    }
}
