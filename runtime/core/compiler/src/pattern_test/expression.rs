//! Checks the closed, pure expressions used by steps against resolved exports.

use super::*;
use Shape as S;

#[derive(Clone, Default)]
struct Env {
    slots: Vec<(String, Shape)>,
    read: Option<String>,
    event: bool,
}

impl Env {
    // The right operand runs only when the left guard permits it. Keep the
    // narrowed type local to that operand, including chained guards.
    fn narrow(&mut self, left: &Expr, logical: &str) {
        let Expr::Binary(op, x, y) = left else { return };
        if op == logical {
            self.narrow(x, logical);
            self.narrow(y, logical);
        } else if matches!((logical, op.as_str()), ("&&", "!==") | ("||", "==="))
            && let (Expr::Slot(index), empty) | (empty, Expr::Slot(index)) = (&**x, &**y)
        {
            let mut slot = &mut self.slots[*index].1;
            // A value can be absent or `null`. Each guard removes its own case.
            if matches!(empty, Expr::Null)
                && let S::Optional(inner) = slot
            {
                slot = inner;
            }
            match (empty, &*slot) {
                (Expr::Undefined, S::Optional(inner)) => *slot = (**inner).clone(),
                (Expr::Null, S::Union(cases)) => {
                    let mut others: Vec<_> =
                        cases.iter().filter(|t| **t != S::Null).cloned().collect();
                    *slot = if others.len() == 1 {
                        others.remove(0)
                    } else {
                        S::Union(others)
                    };
                }
                _ => {}
            }
        }
    }
}

fn compatible(actual: &Shape, want: &Shape, partial: bool) -> bool {
    match (actual, want) {
        (S::Optional(a), S::Optional(b)) => compatible(a, b, partial),
        (_, S::Optional(t)) => *actual == S::Undefined || compatible(actual, t, partial),
        (S::Literal(_), S::String) => true,
        (S::Union(ts), _) => ts.iter().all(|t| compatible(t, want, partial)),
        (_, S::Union(ts)) => ts.iter().any(|t| compatible(actual, t, partial)),
        (S::Record(a), S::Record(b)) => {
            a.iter()
                .all(|(k, t)| b.get(k).is_some_and(|w| compatible(t, w, partial)))
                && (partial
                    || b.iter()
                        .all(|(k, t)| a.contains_key(k) || matches!(t, S::Optional(_))))
        }
        (S::Array(a), S::Array(b)) => compatible(a, b, partial),
        _ => actual == want,
    }
}

// A test plan has no type assertions. Only literal values can lose the
// `as const` wrapper before the existing field and element checks run.
fn literal(e: &Expression) -> bool {
    use Expression as E;
    match e {
        E::StringLiteral(_) | E::BooleanLiteral(_) | E::NumericLiteral(_) => true,
        E::UnaryExpression(u) => crate::types::negative_number_literal(u),
        E::ArrayExpression(a) => a.elements.iter().all(|v| v.as_expression().is_some_and(literal)),
        E::ObjectExpression(o) => o.properties.iter().all(|p| {
            matches!(p, ObjectPropertyKind::ObjectProperty(p) if !p.computed && literal(&p.value))
        }),
        _ => false,
    }
}

// Keep the unary operation in the test plan. Literal comparisons use
// numeric equality so the two signs of zero overlap.
fn literal_number(e: &Expr) -> Option<f64> {
    if let Expr::Number(n) = e {
        return Some(f64::from_bits(n.bits()));
    }
    if let Expr::Unary(op, operand) = e
        && op == "-"
        && let Expr::Number(n) = &**operand
    {
        return Some(-f64::from_bits(n.bits()));
    }
    None
}

impl Context<'_> {
    fn operand<'a>(&self, e: &'a Expression<'a>) -> Result<&'a Expression<'a>> {
        let e = e.without_parentheses();
        if let Expression::TSAsExpression(a) = e
            && crate::types::is_const(&a.type_annotation)
        {
            if !literal(&a.expression) {
                return Err(self.module.error(a.span, "as const requires a literal"));
            }
            return Ok(&a.expression);
        }
        Ok(e)
    }

    pub(super) fn expected(&self, e: &Expression, want: &Shape) -> Result<Expect> {
        if let Expression::CallExpression(c) = e
            && self.module.function(&c.callee) == Some("including")
        {
            if !matches!(want, S::Array(_)) {
                return Err(self.module.error(e.span(), "including requires a list"));
            }
            return Ok(Expect::Including(self.checked(
                self.module.args(c, 1)?[0],
                want,
                true,
                false,
            )?));
        }
        if let Expression::ArrowFunctionExpression(a) = e
            && let Some(name) = a
                .params
                .items
                .first()
                .and_then(|p| p.pattern.get_binding_identifier())
        {
            let (body, result) = self.body(a)?;
            if result.is_some_and(|ty| ty != S::Bool) {
                return Err(self
                    .module
                    .error(a.span, "a predicate must return a boolean"));
            }
            let mut env = Env {
                slots: vec![(name.name.to_string(), want.clone())],
                read: None,
                event: false,
            };
            let expr = self.check(body, &S::Bool, false, &mut env)?;
            return Ok(Expect::Predicate(self.module.source(e.span()), expr));
        }
        Ok(Expect::Value(self.checked(e, want, true, true)?))
    }

    fn body<'a>(
        &self,
        a: &'a ArrowFunctionExpression<'a>,
    ) -> Result<(&'a Expression<'a>, Option<Shape>)> {
        if !a.r#async
            && a.type_parameters.is_none()
            && a.params.items.len() == 1
            && a.params.items[0].initializer.is_none()
            && a.params.items[0].type_annotation.is_none()
            && !a.params.items[0].optional
            && a.params.rest.is_none()
            && a.body.statements.len() == 1
            && let Some(e) = Body::arrow(a).returned()
        {
            let result = match a.return_type.as_ref().map(|t| &t.type_annotation) {
                None => None,
                Some(TSType::TSStringKeyword(_)) => Some(S::String),
                Some(TSType::TSNumberKeyword(_)) => Some(S::Number),
                Some(TSType::TSBooleanKeyword(_)) => Some(S::Bool),
                Some(t) => {
                    return Err(self.module.error(
                        t.span(),
                        "omit the result type or write `string`, `number`, or `boolean`",
                    ));
                }
            };
            return Ok((e.without_parentheses(), result));
        }
        Err(self.module.error(
            a.span,
            "expected a pure function with one unannotated parameter and one result",
        ))
    }

    // Only creation expressions start with the runner's identity slots.
    pub(super) fn creation(&self, e: &Expression, want: &Shape) -> Result<Expr> {
        let mut env = Env::default();
        env.slots
            .resize(self.actors.len(), (String::new(), S::Principal));
        for (name, &index) in &self.actors {
            env.slots[index].0.clone_from(name);
        }
        self.check(e, want, false, &mut env)
    }

    pub(super) fn checked<'a>(
        &self,
        e: &'a Expression<'a>,
        want: &Shape,
        partial: bool,
        read: bool,
    ) -> Result<Expr> {
        let mut env = Env::default();
        if read && let Expression::ArrowFunctionExpression(a) = e {
            let (body, result) = self.body(a)?;
            let bad = || self.module.error(a.span, "expected ({ read }) => value");
            let BindingPattern::ObjectPattern(p) = &a.params.items[0].pattern else {
                return Err(bad());
            };
            let [prop] = p.properties.as_slice() else {
                return Err(bad());
            };
            if p.rest.is_some() || prop.key.static_name().as_deref() != Some("read") {
                return Err(bad());
            }
            env.read = Some(
                prop.value
                    .get_binding_identifier()
                    .ok_or_else(bad)?
                    .name
                    .to_string(),
            );
            if let Some(ty) = &result
                && !compatible(ty, want, partial)
            {
                return Err(self
                    .module
                    .error(a.span, format!("expected {want:?}, received {ty:?}")));
            }
            env.event = !partial;
            return self.check(body, result.as_ref().unwrap_or(want), partial, &mut env);
        }
        env.event = read && !partial;
        self.check(e, want, partial, &mut env)
    }

    fn resolve_row<'a>(&'a self, shape: &'a Shape, span: Span) -> Result<&'a Shape> {
        let S::RowRef { pattern, index } = shape else {
            return Ok(shape);
        };
        self.module
            .patterns
            .get(pattern)
            .and_then(|p| p.rows.get(index))
            .ok_or_else(|| self.module.error(span, "missing row shape"))
    }

    fn check(&self, e: &Expression, want: &Shape, partial: bool, env: &mut Env) -> Result<Expr> {
        let m = self.module;
        let e = self.operand(e)?;
        if let S::Optional(t) = want
            && id(e) != Some("undefined")
        {
            return self.check(e, t, partial, env);
        }
        let want = self.resolve_row(want, e.span())?;
        let instance = match want {
            S::Union(cases) => cases.contains(&S::Instance),
            _ => *want == S::Instance,
        };
        if instance
            && let Some(name) = id(e)
            && env.read.as_deref() != Some(name)
            && !env.slots.iter().any(|(slot, _)| slot == name)
            && let Some(&index) = self.instances.get(name)
        {
            return Ok(Expr::Instance(index));
        }
        // A partial expectation can name just the fields of one tagged case.
        if partial
            && matches!(e, Expression::ObjectExpression(_))
            && let S::Union(cases) = want
        {
            return cases
                .iter()
                .filter(|case| matches!(case, S::Record(_)))
                .find_map(|case| self.check(e, case, partial, &mut env.clone()).ok())
                .ok_or_else(|| m.error(e.span(), "expected fields from one union case"));
        }
        if let (Expression::ObjectExpression(o), S::Record(fields)) = (e, want) {
            let mut values = Map::new();
            for p in &o.properties {
                let bad = || m.error(p.span(), "expected a named field");
                let ObjectPropertyKind::ObjectProperty(p) = p else {
                    return Err(bad());
                };
                if p.computed {
                    return Err(bad());
                }
                let k = p.key.static_name().ok_or_else(bad)?.into_owned();
                let t = fields
                    .get(&k)
                    .ok_or_else(|| m.error(p.key.span(), format!("unknown field `{k}`")))?;
                let value = self.check(&p.value, t, partial, env)?;
                if values.insert(k, value).is_some() {
                    return Err(m.error(p.span(), "duplicate field"));
                }
            }
            if !partial
                && let Some((k, _)) = fields
                    .iter()
                    .find(|(k, t)| !values.contains_key(*k) && !matches!(t, S::Optional(_)))
            {
                return Err(m.error(e.span(), format!("missing field `{k}`")));
            }
            return Ok(Expr::Record(values));
        }
        if let (Expression::ArrayExpression(a), S::Array(t)) = (e, want) {
            return Ok(Expr::Array(
                a.elements
                    .iter()
                    .map(|v| {
                        self.check(
                            v.as_expression()
                                .ok_or_else(|| m.error(v.span(), "expected an element"))?,
                            t,
                            partial,
                            env,
                        )
                    })
                    .collect::<Result<_>>()?,
            ));
        }
        let (expr, ty) = self.expr(e, env)?;
        if !compatible(&ty, want, partial) {
            return Err(m.error(e.span(), format!("expected {want:?}, received {ty:?}")));
        }
        Ok(expr)
    }

    fn expr(&self, e: &Expression, env: &mut Env) -> Result<(Expr, Shape)> {
        use Expression as E;
        let m = self.module;
        let bad = || m.error(e.span(), "unsupported or ill-typed pure test expression");
        let result = match self.operand(e)? {
            E::StringLiteral(s) => (
                Expr::String(s.value.to_string()),
                S::Literal(s.value.to_string()),
            ),
            E::BooleanLiteral(b) => (Expr::Bool(b.value), S::Bool),
            E::NumericLiteral(n) => (Expr::Number(Number::new(n.value)), S::Number),
            E::Identifier(i) if i.name == "undefined" => (Expr::Undefined, S::Undefined),
            E::NullLiteral(_) => (Expr::Null, S::Null),
            E::Identifier(i) => {
                let (index, (_, t)) = env
                    .slots
                    .iter()
                    .enumerate()
                    .rev()
                    .find(|(_, (name, _))| name == i.name.as_str())
                    .ok_or_else(bad)?;
                (Expr::Slot(index), t.clone())
            }
            E::StaticMemberExpression(member) => {
                let (x, t) = self.expr(&member.object, env)?;
                let name = member.property.name.to_string();
                let ty = match self.resolve_row(&t, e.span())? {
                    S::Array(_) | S::String | S::Literal(_) if name == "length" => S::Number,
                    S::Blob if name == "type" => S::String,
                    S::Blob if name == "size" => S::Number,
                    S::Record(fs) => fs.get(&name).cloned().ok_or_else(|| {
                        m.error(member.property.span, format!("unknown field `{name}`"))
                    })?,
                    _ => return Err(bad()),
                };
                (Expr::Field(Box::new(x), name), ty)
            }
            E::ComputedMemberExpression(member) => {
                let (x, S::Array(t)) = self.expr(&member.object, env)? else {
                    return Err(bad());
                };
                let i = self.check(&member.expression, &S::Number, false, env)?;
                (Expr::Index(Box::new(x), Box::new(i)), *t)
            }
            E::CallExpression(c) if m.function(&c.callee) == Some("mockFile") => {
                let args = m.args(c, 2)?;
                let [E::StringLiteral(media), E::StringLiteral(content)] = args.as_slice() else {
                    return Err(
                        m.error(c.span, "mockFile requires a literal media type and content")
                    );
                };
                (
                    Expr::MockFile(media.value.to_string(), content.value.to_string()),
                    S::Blob,
                )
            }
            E::CallExpression(c) if env.read.is_some() && env.read.as_deref() == id(&c.callee) => {
                let args = m.args(c, c.arguments.len())?;
                let (target, t) = self.export(args.first().ok_or_else(bad)?)?;
                let (param, ty) = match (t, args.as_slice()) {
                    (S::Query(p, r), [_, x]) => {
                        (Some(Box::new(self.check(x, p, false, env)?)), &**r)
                    }
                    (S::Verb(_) | S::Query(..), _) => return Err(bad()),
                    (_, [_]) => (None, t),
                    _ => return Err(bad()),
                };
                (Expr::Read(target, param), ty.clone())
            }
            E::CallExpression(c) => {
                let E::StaticMemberExpression(f) = &c.callee else {
                    return Err(bad());
                };
                let (list, S::Array(item)) = self.expr(&f.object, env)? else {
                    return Err(bad());
                };
                let op = f.property.name.to_string();
                let E::ArrowFunctionExpression(a) = m.args(c, 1)?[0] else {
                    return Err(bad());
                };
                let (body, result) = self.body(a)?;
                let key = a.params.items[0]
                    .pattern
                    .get_binding_identifier()
                    .ok_or_else(bad)?;
                env.slots.push((key.name.to_string(), (*item).clone()));
                let (expr, ty) = self.expr(body, env)?;
                env.slots.pop();
                if let Some(declared) = &result
                    && !compatible(&ty, declared, false)
                {
                    return Err(m.error(
                        body.span(),
                        format!("expected {declared:?}, received {ty:?}"),
                    ));
                }
                let ty = result.unwrap_or(ty);
                let result = match op.as_str() {
                    "map" => S::Array(Box::new(ty)),
                    "some" | "every" if ty == S::Bool => S::Bool,
                    "filter" if ty == S::Bool => S::Array(item),
                    _ => return Err(bad()),
                };
                (Expr::Iterate(op, Box::new(list), Box::new(expr)), result)
            }
            E::BinaryExpression(b) => {
                let (x, t) = self.expr(&b.left, env)?;
                let (y, u) = self.expr(&b.right, env)?;
                let op = b.operator.as_str();
                let ty = match op {
                    "===" | "!=="
                        if matches!((literal_number(&x), literal_number(&y)), (Some(l), Some(r)) if l != r)
                            || matches!((&x, &y), (Expr::String(l), Expr::String(r)) if l != r)
                            || matches!((&x, &y), (Expr::Bool(l), Expr::Bool(r)) if l != r) =>
                    {
                        return Err(m.error(b.span, "compared literals have no overlap"));
                    }
                    "===" | "!==" if compatible(&t, &u, false) || compatible(&u, &t, false) => {
                        S::Bool
                    }
                    "<" | "<=" | ">" | ">=" if t == S::Number && u == S::Number => S::Bool,
                    "+" | "-" | "*" | "/" | "%" if t == S::Number && u == S::Number => S::Number,
                    "+" if compatible(&t, &S::String, false)
                        && compatible(&u, &S::String, false) =>
                    {
                        S::String
                    }
                    _ => return Err(bad()),
                };
                (Expr::Binary(op.into(), Box::new(x), Box::new(y)), ty)
            }
            E::LogicalExpression(b) if matches!(b.operator.as_str(), "&&" | "||") => {
                let op = b.operator.as_str();
                let left = self.check(&b.left, &S::Bool, false, env)?;
                let mut branch = env.clone();
                branch.narrow(&left, op);
                let right = self.check(&b.right, &S::Bool, false, &mut branch)?;
                (
                    Expr::Binary(op.into(), Box::new(left), Box::new(right)),
                    S::Bool,
                )
            }
            E::UnaryExpression(u) => {
                let op = u.operator.as_str();
                let t = match op {
                    "!" => S::Bool,
                    "-" => S::Number,
                    _ => return Err(bad()),
                };
                (
                    Expr::Unary(
                        op.into(),
                        Box::new(self.check(&u.argument, &t, false, env)?),
                    ),
                    t,
                )
            }
            E::ConditionalExpression(c) => {
                let guard = self.check(&c.test, &S::Bool, false, env)?;
                let (x, t) = self.expr(&c.consequent, env)?;
                let (y, u) = self.expr(&c.alternate, env)?;
                (
                    Expr::If(Box::new(guard), Box::new(x), Box::new(y)),
                    S::Union(vec![t, u]),
                )
            }
            _ => return Err(bad()),
        };
        Ok(result)
    }
}
