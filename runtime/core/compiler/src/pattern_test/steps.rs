//! Turns principal and application declarations into lexical indices.

use super::*;

impl Module<'_> {
    pub(super) fn test(&self, e: &Expression) -> Result<Test> {
        let c = self.call(e)?;
        if self.function(&c.callee) != Some("test") {
            return Err(self.error(e.span(), "expected test(name, fn)"));
        }
        let args = self.args(c, 2)?;
        let fail = || {
            self.error(
                args[1].span(),
                "expected a synchronous test function returning a list of steps",
            )
        };
        let body = match args[1] {
            Expression::ArrowFunctionExpression(a)
                if !a.r#async && a.type_parameters.is_none() && a.return_type.is_none() =>
            {
                Body::arrow(a)
            }
            Expression::FunctionExpression(f)
                if !f.r#async
                    && !f.generator
                    && f.type_parameters.is_none()
                    && f.this_param.is_none()
                    && f.return_type.is_none() =>
            {
                Body::function(f).ok_or_else(fail)?
            }
            _ => return Err(fail()),
        };
        let [p] = body.params.items.as_slice() else {
            return Err(fail());
        };
        if p.type_annotation.is_some() || p.optional {
            return Err(self.error(p.span, "write the test parameter without a type or `?`"));
        }
        let t = p
            .pattern
            .get_binding_identifier()
            .ok_or_else(fail)?
            .name
            .as_str();
        if p.initializer.is_some() || body.params.rest.is_some() {
            return Err(fail());
        }
        let mut ctx = Context {
            module: self,
            actors: Map::new(),
            instances: Map::new(),
            test: Test {
                name: self.string(args[0])?,
                principals: vec![],
                instances: vec![],
                steps: vec![],
            },
        };

        let Expression::ArrayExpression(steps) =
            body.returned().ok_or_else(fail)?.without_parentheses()
        else {
            return Err(fail());
        };
        for st in &body.body.statements[..body.body.statements.len() - 1] {
            let bad = || {
                self.error(
                    st.span(),
                    "declare principals and applied patterns with const",
                )
            };
            let Statement::VariableDeclaration(v) = st else {
                return Err(bad());
            };
            if v.kind != VariableDeclarationKind::Const {
                return Err(bad());
            }
            for d in &v.declarations {
                if let Some(annotation) = &d.type_annotation {
                    return Err(
                        self.error(annotation.span, "omit the test binding's type annotation")
                    );
                }
                let name =
                    d.id.get_binding_identifier()
                        .ok_or_else(bad)?
                        .name
                        .to_string();
                if self.imports.contains_key(&name)
                    || self.functions.contains_key(&name)
                    || name == t
                    || ctx.actors.contains_key(&name)
                    || ctx.instances.contains_key(&name)
                {
                    return Err(bad());
                }
                let c = self.call(d.init.as_ref().ok_or_else(bad)?)?;
                let arg = self.args(c, 1)?[0];
                if let Expression::StaticMemberExpression(m) = &c.callee {
                    let actor = if id(&m.object) == Some(t) {
                        ctx.principal(m, arg)?
                    } else if m.property.name == "session" {
                        let parent = ctx
                            .actors
                            .get(id(&m.object).ok_or_else(bad)?)
                            .ok_or_else(|| self.error(m.span, "expected a test actor"))?;
                        // The name describes the session in source. Its lexical
                        // index separates drafts while the principal keeps its grant.
                        self.string(arg)?;
                        ctx.test
                            .principals
                            .push(ctx.test.principals[*parent].clone());
                        ctx.test.principals.len() - 1
                    } else {
                        return Err(bad());
                    };
                    ctx.actors.insert(name, actor);
                } else {
                    let path = self
                        .imports
                        .get(id(&c.callee).ok_or_else(bad)?)
                        .ok_or_else(bad)?;
                    let value = ctx.creation(arg, &self.patterns[path].inputs)?;
                    ctx.instances.insert(name, ctx.test.instances.len());
                    ctx.test.instances.push((path.clone(), value));
                }
            }
        }
        for el in &steps.elements {
            let expr = el
                .as_expression()
                .ok_or_else(|| self.error(el.span(), "expected a test step"))?;
            let loc = self.error(expr.span(), "");
            let action = ctx.step(expr, t)?;
            ctx.test.steps.push(Step {
                line: loc.line,
                column: loc.column,
                source: self.source(expr.span()),
                action,
            });
        }
        if ctx.instances.is_empty() || !ctx.test.principals.iter().any(|(_, r)| *r == Role::Owner) {
            return Err(self.error(e.span(), "apply a pattern and declare an owner"));
        }
        Ok(ctx.test)
    }
}

impl Context<'_> {
    pub(super) fn export(&self, e: &Expression) -> Result<(Export, &Shape)> {
        let bad = || self.module.error(e.span(), "expected an instance export");
        let Expression::StaticMemberExpression(m) = e else {
            return Err(bad());
        };
        let instance = *self
            .instances
            .get(id(&m.object).ok_or_else(bad)?)
            .ok_or_else(bad)?;
        let name = m.property.name.to_string();
        let shape = self.module.patterns[&self.test.instances[instance].0]
            .outputs
            .get(&name)
            .ok_or_else(|| {
                self.module
                    .error(m.property.span, format!("unknown export or verb `{name}`"))
            })?;
        Ok((Export { instance, name }, shape))
    }

    fn principal(&mut self, method: &StaticMemberExpression, arg: &Expression) -> Result<usize> {
        let role = match method.property.name.as_str() {
            "owner" => Role::Owner,
            "writer" => Role::Writer,
            "reader" => Role::Reader,
            "sender" => Role::Sender,
            "stranger" => Role::Stranger,
            _ => return Err(self.module.error(method.span, "unknown principal role")),
        };
        let who = self.module.string(arg)?;
        if self.test.principals.iter().any(|(n, _)| n == &who) {
            return Err(self.module.error(arg.span(), "duplicate principal name"));
        }
        self.test.principals.push((who, role));
        Ok(self.test.principals.len() - 1)
    }

    /// What a mocked sink answers.
    fn reply(&self, o: &ObjectExpression) -> Result<std::result::Result<Reply, String>> {
        let m = self.module;
        let bad = |span| {
            m.error(
                span,
                "expected `ok` with an optional `status` and `headers`, or `error`",
            )
        };
        let mut fields = Map::new();
        for p in &o.properties {
            let ObjectPropertyKind::ObjectProperty(p) = p else {
                return Err(bad(p.span()));
            };
            let name = p.key.static_name().ok_or_else(|| bad(p.span))?;
            if fields.insert(name.into_owned(), &p.value).is_some() {
                return Err(bad(p.span));
            }
        }
        if let (Some(error), 1) = (fields.get("error"), fields.len()) {
            return Ok(Err(m.string(error)?));
        }
        let body = m.string(fields.remove("ok").ok_or_else(|| bad(o.span))?)?;
        let status = match fields.remove("status") {
            None => 200,
            Some(Expression::NumericLiteral(n))
                if n.value.fract() == 0. && (200. ..600.).contains(&n.value) =>
            {
                n.value as u16
            }
            Some(e) => return Err(m.error(e.span(), "expected a status from 200 to 599")),
        };
        let mut headers = Map::new();
        if let Some(e) = fields.remove("headers") {
            let Expression::ObjectExpression(o) = e else {
                return Err(m.error(e.span(), "expected the headers by name"));
            };
            for p in &o.properties {
                let ObjectPropertyKind::ObjectProperty(p) = p else {
                    return Err(bad(p.span()));
                };
                let name = p.key.static_name().ok_or_else(|| bad(p.span))?;
                let value = m.string(&p.value)?;
                if value.contains(['\r', '\n']) {
                    return Err(m.error(p.value.span(), "a header is one line"));
                }
                if headers.insert(name.to_ascii_lowercase(), value).is_some() {
                    return Err(m.error(p.span, "case does not matter in the name of a header"));
                }
            }
        }
        if !fields.is_empty() {
            return Err(bad(o.span));
        }
        Ok(Ok(Reply {
            body,
            status,
            headers,
        }))
    }

    fn step(&mut self, e: &Expression, t: &str) -> Result<Action> {
        let m = self.module;
        let mut c = m.call(e)?;
        let bad = || m.error(e.span(), "invalid test step or outcome");
        if m.function(&c.callee) == Some("mock") {
            let args = m.args(c, 2)?;
            let Expression::ObjectExpression(o) = args[1] else {
                return Err(bad());
            };
            return Ok(Action::Mock(m.string(args[0])?, self.reply(o)?));
        }
        if m.function(&c.callee) == Some("wait") {
            let arg = m.args(c, 1)?[0];
            let fail = || {
                m.error(
                    arg.span(),
                    "expected a nonnegative duration in milliseconds or named units",
                )
            };
            let ms = |e: &Expression| {
                if let Expression::NumericLiteral(n) = e {
                    Ok(n.value)
                } else {
                    Err(fail())
                }
            };
            let mut total = 0.;
            if let Expression::ObjectExpression(o) = arg {
                let mut units = std::collections::BTreeSet::new();
                for p in &o.properties {
                    let ObjectPropertyKind::ObjectProperty(p) = p else {
                        return Err(fail());
                    };
                    let unit = p.key.static_name();
                    if !units.insert(unit.clone()) {
                        return Err(m.error(p.span, "duplicate duration unit"));
                    }
                    let scale = match unit.as_deref() {
                        Some("ms") => 1.,
                        Some("seconds") => 1000.,
                        Some("minutes") => 60000.,
                        Some("hours") => 3600000.,
                        Some("days") => 86400000.,
                        _ => return Err(fail()),
                    };
                    total += ms(&p.value)? * scale;
                }
            } else {
                total = ms(arg)?;
            }
            if total.fract() != 0. || !(0.0..=9007199254740991.).contains(&total) {
                return Err(fail());
            }
            return Ok(Action::Wait(total as i64));
        }
        let Expression::StaticMemberExpression(mut_ref) = &c.callee else {
            return Err(bad());
        };
        let mut method = &**mut_ref;
        let mut chain = None;
        if matches!(
            method.property.name.as_str(),
            "given" | "returns" | "refused"
        ) {
            chain = Some((method.property.name.as_str(), m.args(c, 1)?[0]));
            c = m.call(&method.object)?;
            let Expression::StaticMemberExpression(inner) = &c.callee else {
                return Err(bad());
            };
            method = inner;
        }
        let actor = if let Expression::CallExpression(decl) = &method.object {
            let Expression::StaticMemberExpression(role) = &decl.callee else {
                return Err(bad());
            };
            if id(&role.object) != Some(t) {
                return Err(bad());
            }
            self.principal(role, m.args(decl, 1)?[0])?
        } else {
            *self
                .actors
                .get(id(&method.object).ok_or_else(bad)?)
                .ok_or_else(bad)?
        };
        match method.property.name.as_str() {
            op @ ("sends" | "reviews" | "presses") => {
                let press = op == "presses" || (op == "reviews" && c.arguments.len() == 4);
                let reviewed = op == "reviews";
                let placed = op == "presses" && c.arguments.len() == 2;
                let count = if press && !placed { 1 } else { 2 };
                let args = m.args(c, count + if reviewed { 3 } else { 0 })?;
                let review = if reviewed {
                    let Expression::ArrayExpression(tags) = args[count + 2].without_parentheses()
                    else {
                        return Err(bad());
                    };
                    let contract = commonfabric_core_ir::plan::UiContract {
                        action: m.string(args[count])?,
                        trusted_pattern: m.string(args[count + 1])?,
                        required_event_integrity: tags
                            .elements
                            .iter()
                            .map(|item| m.string(item.as_expression().ok_or_else(bad)?))
                            .collect::<Result<Vec<_>>>()?,
                    };
                    if contract.action.is_empty()
                        || contract.trusted_pattern.is_empty()
                        || contract.required_event_integrity.is_empty()
                        || contract
                            .required_event_integrity
                            .iter()
                            .any(String::is_empty)
                    {
                        return Err(bad());
                    }
                    Some(contract)
                } else {
                    None
                };
                let outcome = match chain {
                    None => Outcome::Commit,
                    Some(("refused", x)) => {
                        let reason = m.string(x)?;
                        if !matches!(
                            reason.as_str(),
                            "invalid"
                                | "not-found"
                                | "expired"
                                | "dependency"
                                | "handler"
                                | "policy"
                                | "guard"
                                | "evidence"
                                | "budget"
                                | "unavailable"
                                | "role"
                                | "session"
                                | "unsupported"
                        ) {
                            return Err(m.error(x.span(), "unknown refusal class"));
                        }
                        Outcome::Refused(reason)
                    }
                    Some(("returns", x)) if !press => {
                        Outcome::Returns(self.expected(x, &Shape::Undefined)?)
                    }
                    _ => return Err(bad()),
                };
                if press {
                    let control = self.control(args[0])?;
                    let at = placed.then(|| self.place(args[1])).transpose()?;
                    if reviewed && control.role != "button" {
                        return Err(m.error(args[0].span(), "review a button by name"));
                    }
                    if !reviewed && chain.is_none() {
                        return Ok(Action::Activate(actor, control, Activation::Press(at)));
                    }
                    // A send to [UI] carries a selector. The runner obtains
                    // both the handler and its arguments from the projection.
                    let mut selector = Map::from([
                        ("role".into(), Expr::String(control.role)),
                        ("name".into(), Expr::String(control.name)),
                    ]);
                    for (name, value) in ["x", "y"].into_iter().zip(at.into_iter().flatten()) {
                        selector.insert(name.into(), Expr::Number(Number::new(value)));
                    }
                    return Ok(Action::Send(
                        actor,
                        Export {
                            instance: control.instance,
                            name: "[UI]".into(),
                        },
                        Expr::Record(selector),
                        outcome,
                        review,
                    ));
                }
                let (target, ty) = self.export(args[0])?;
                let Shape::Verb(event) = ty else {
                    return Err(m.error(args[0].span(), "expected a verb"));
                };
                let event = self.checked(args[1], event, false, true)?;
                let path = &self.test.instances[target.instance].0;
                if let Some(fields) = m.references.get(&(path.clone(), target.name.clone())) {
                    for field in fields {
                        let Expr::Record(values) = &event else {
                            return Err(bad());
                        };
                        let Some(value) = values.get(field) else {
                            continue;
                        };
                        let mut value = value;
                        while let Expr::Field(parent, _) = value {
                            value = parent;
                        }
                        if !matches!(value,Expr::Index(list,_) if matches!(&**list,Expr::Read(source,_) if source.instance==target.instance))
                        {
                            return Err(m.error(
                                args[1].span(),
                                format!("expected {field} to be a row read from this instance"),
                            ));
                        }
                    }
                }
                Ok(Action::Send(actor, target, event, outcome, review))
            }
            "sees" => {
                let args = m.args(c, 2)?;
                if chain.is_none()
                    && let Some(step) = self.observation(actor, args[0], args[1])?
                {
                    return Ok(step);
                }
                let (target, ty) = self.export(args[0])?;
                let (ty, params) = match (ty, chain) {
                    (Shape::Query(p, r), Some(("given", x))) => {
                        (&**r, Some(self.checked(x, p, false, false)?))
                    }
                    (Shape::Verb(_), _) => {
                        return Err(m.error(args[0].span(), "a verb is not readable"));
                    }
                    (Shape::Query(..), _) | (_, Some(_)) => {
                        return Err(m.error(e.span(), "supply .given(parameters) only for a query"));
                    }
                    (_, None) => (ty, None),
                };
                Ok(Action::See(
                    actor,
                    target,
                    params,
                    self.expected(args[1], ty)?,
                ))
            }
            op @ ("fills" | "lacks") if chain.is_none() => {
                let args = m.args(c, if op == "fills" { 2 } else { 1 })?;
                let control = self.control(args[0])?;
                let action = match op {
                    "fills" => Activation::Fill(self.checked(
                        args[1],
                        &Shape::Union(vec![Shape::String, Shape::Number, Shape::Bool]),
                        false,
                        true,
                    )?),
                    _ => Activation::Lacks,
                };
                Ok(Action::Activate(actor, control, action))
            }
            _ => Err(bad()),
        }
    }

    /// Compiles a selection as parameters on the reserved `[UI]` view.
    /// Ordinary instance exports keep their declared shapes and query checks.
    fn observation(
        &self,
        actor: usize,
        e: &Expression,
        expected: &Expression,
    ) -> Result<Option<Action>> {
        let mut base = e.without_parentheses();
        let mut path = vec![];
        loop {
            match base {
                Expression::StaticMemberExpression(m) => {
                    path.push(m.property.name.to_string());
                    base = m.object.without_parentheses();
                }
                Expression::ComputedMemberExpression(m) => {
                    path.push(self.module.string(&m.expression)?);
                    base = m.object.without_parentheses();
                }
                _ => break,
            }
        }
        if !matches!(base, Expression::CallExpression(_)) {
            return Ok(None);
        }
        let control = self.control(base)?;
        let all = path.last().is_some_and(|name| name == "all");
        if all {
            path.pop();
        }
        let (property, style) = match path.as_slice() {
            [key] => (key, None),
            [key, style] if style == "style" => (style, Some(key)),
            _ => {
                return Err(self
                    .module
                    .error(e.span(), "expected a rendered property or count"));
            }
        };
        let shape = match property.as_str() {
            "authorshipState" => Shape::Union(vec![
                Shape::Literal("verified".into()),
                Shape::Literal("unverified".into()),
                Shape::Literal("unknown".into()),
            ]),
            "requiredTextIntegrity" => Shape::Record(Map::from([
                ("kind".into(), Shape::Literal("authored-by".into())),
                (
                    "subject".into(),
                    Shape::Union(vec![Shape::String, Shape::Principal]),
                ),
            ])),
            "maxConfidentiality" => Shape::Array(Box::new(Shape::Opaque)),
            "count" if !all => Shape::Number,
            "count" => return Err(self.module.error(e.span(), "use .count on the selector")),
            "textContent" | "style" | "message" | "url" | "className" => Shape::String,
            _ => Shape::Union(vec![Shape::String, Shape::Bool, Shape::Number]),
        };
        let shape = if all {
            Shape::Array(Box::new(shape))
        } else {
            shape
        };
        let mut fields = Map::from([
            ("role".into(), Expr::String(control.role)),
            ("name".into(), Expr::String(control.name)),
            ("property".into(), Expr::String(property.clone())),
            ("all".into(), Expr::Bool(all)),
        ]);
        if let Some(key) = style {
            fields.insert("style".into(), Expr::String(key.clone()));
        }
        Ok(Some(Action::See(
            actor,
            Export {
                instance: control.instance,
                name: "[UI]".into(),
            },
            Some(Expr::Record(fields)),
            self.expected(expected, &shape)?,
        )))
    }

    /// The place in `{ at: [0.25, 0.8] }`.
    fn place(&self, e: &Expression) -> Result<[f64; 2]> {
        let bad = || {
            let message = "write the place as `{ at: [0.25, 0.8] }`, each from 0 to 1";
            self.module.error(e.span(), message)
        };
        let Expression::ObjectExpression(options) = e else {
            return Err(bad());
        };
        let [ObjectPropertyKind::ObjectProperty(at)] = options.properties.as_slice() else {
            return Err(bad());
        };
        let Expression::ArrayExpression(place) = &at.value else {
            return Err(bad());
        };
        if at.key.static_name().as_deref() != Some("at") || place.elements.len() != 2 {
            return Err(bad());
        }
        let mut found = [0.0; 2];
        for (found, element) in found.iter_mut().zip(&place.elements) {
            *found = match element.as_expression() {
                Some(Expression::NumericLiteral(n)) if (0.0..=1.0).contains(&n.value) => n.value,
                _ => return Err(bad()),
            };
        }
        Ok(found)
    }

    fn control(&self, e: &Expression) -> Result<Control> {
        let m = self.module;
        let c = m.call(e)?;
        let bad = || m.error(e.span(), "expected a control and an unambiguous instance");
        let kind = m.function(&c.callee).ok_or_else(bad)?;
        let n = if kind == CONTROL_FUNCTION { 2 } else { 1 };
        let args = m.args(c, c.arguments.len())?;
        let instance = if args.len() == n && self.instances.len() == 1 {
            0
        } else if args.len() == n + 1 {
            *self
                .instances
                .get(id(args[n]).ok_or_else(bad)?)
                .ok_or_else(bad)?
        } else {
            return Err(bad());
        };
        let role = match kind {
            "field" => "textbox".into(),
            "button" => "button".into(),
            CONTROL_FUNCTION => m.string(args[0])?,
            _ => return Err(bad()),
        };
        Ok(Control {
            instance,
            role,
            name: m.string(args[n - 1])?,
        })
    }
}
