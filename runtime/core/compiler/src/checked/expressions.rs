//! An operand can be consumed for its value, for control or to select a
//! place. Keep that distinction until the caller supplies the actuals.

use super::*;

impl<'a> Builder<'_, 'a, '_> {
    pub(super) fn expr(
        &mut self,
        file: &str,
        e: &'a Expression<'a>,
        out: &mut Block,
    ) -> Result<()> {
        let e = e.get_inner_expression();
        let span = e.span();
        self.charge(80 + file.len())?;
        let fail = |why| unsupported(file, span, why);
        if matches!(e, Expression::Identifier(_)) || e.as_member_expression().is_some() {
            self.charge(span.size() as usize)?;
            if let Some((key, names)) = resolve::path(e, |id| self.graph.symbol(file, id)) {
                self.charge(names.len() * 80)?;
                let mut spans = vec![];
                let mut root = e;
                while let Some(m) = root.as_member_expression() {
                    spans.push(root.span());
                    root = m.object();
                }
                out.push(Step {
                    span: root.span(),
                    op: Op::Load(key),
                });
                for (name, span) in names.into_iter().zip(spans.into_iter().rev()) {
                    out.push(Step {
                        span,
                        op: Op::Get(Place::Field(name.into())),
                    });
                }
                return Ok(());
            }
        }
        let op = match e {
            Expression::NumericLiteral(n) => Op::Constant(Some(n.value)),
            Expression::BooleanLiteral(b) => Op::Bool(b.value),
            Expression::NewExpression(c)
                if c.arguments.is_empty()
                    && matches!(self.graph.checked(file, span), Ok(Ty::Map(..) | Ty::Set(_))) =>
            {
                Op::Aggregate(vec![])
            }
            Expression::StringLiteral(_) | Expression::BigIntLiteral(_) => Op::Constant(None),
            Expression::NullLiteral(_) => Op::Null,
            Expression::Identifier(id) if id.name == "undefined" => Op::Absent,
            Expression::StaticMemberExpression(m) => {
                self.expr(file, &m.object, out)?;
                Op::Get(Place::Field(m.property.name.as_str().into()))
            }
            Expression::ComputedMemberExpression(m) => {
                self.expr(file, &m.object, out)?;
                self.expr(file, &m.expression, out)?;
                Op::Index(
                    if matches!(self.graph.checked(file, m.object.span()), Ok(Ty::Array(..))) {
                        Place::Element
                    } else {
                        Place::Unknown
                    },
                )
            }
            Expression::ObjectExpression(record) => {
                let mut keys = vec![];
                for item in &record.properties {
                    let ObjectPropertyKind::ObjectProperty(p) = item else {
                        return Err(fail("object spread"));
                    };
                    self.charge(16 + p.key.span().size() as usize)?;
                    let name = p
                        .key
                        .static_name()
                        .filter(|_| !p.computed)
                        .ok_or_else(|| fail("object key"))?;
                    self.expr(file, &p.value, out)?;
                    keys.push(Place::Field(name.as_ref().into()));
                }
                Op::Aggregate(keys)
            }
            Expression::ArrayExpression(array) => {
                self.charge(16 * array.elements.len())?;
                for element in &array.elements {
                    let value = element
                        .as_expression()
                        .ok_or_else(|| fail("array spread or hole"))?;
                    self.expr(file, value, out)?;
                }
                Op::Aggregate(vec![Place::Element; array.elements.len()])
            }
            Expression::UnaryExpression(u) if matches!(u.operator.as_str(), "!" | "-" | "+") => {
                self.expr(file, &u.argument, out)?;
                if u.operator.as_str() == "-"
                    && matches!(self.graph.checked(file, span), Ok(Ty::Int))
                {
                    out.push(Step {
                        span,
                        op: Op::Scalar(1),
                    });
                    Op::CanFault
                } else {
                    Op::Scalar(1)
                }
            }
            Expression::TemplateLiteral(t) => {
                for item in &t.expressions {
                    self.expr(file, item, out)?;
                }
                Op::Scalar(t.expressions.len())
            }
            Expression::BinaryExpression(b) => {
                self.expr(file, &b.left, out)?;
                self.expr(file, &b.right, out)?;
                let op = b.operator.as_str();
                out.push(Step {
                    span,
                    op: Op::Combine(op),
                });
                if !matches!(op, "+" | "-" | "*" | "/" | "%" | "**" | "<<" | ">>")
                    || !matches!(self.graph.checked(file, span), Ok(Ty::Int))
                {
                    return Ok(());
                }
                Op::CanFault
            }
            Expression::ConditionalExpression(c) => {
                self.expr(file, &c.test, out)?;
                let (mut yes, mut no) = (vec![], vec![]);
                self.expr(file, &c.consequent, &mut yes)?;
                self.expr(file, &c.alternate, &mut no)?;
                out.push(Step {
                    span: c.test.span(),
                    op: Op::Branch {
                        yes,
                        no,
                        select: true,
                    },
                });
                return Ok(());
            }
            Expression::LogicalExpression(l) => {
                self.expr(file, &l.left, out)?;
                out.push(Step { span, op: Op::Copy });
                let nullish = l.operator.as_str() == "??";
                if nullish {
                    out.push(Step {
                        span,
                        op: Op::Present,
                    });
                }
                let mut right = vec![Step {
                    span,
                    op: Op::Discard,
                }];
                self.expr(file, &l.right, &mut right)?;
                let (yes, no) = if l.operator.as_str() == "&&" {
                    (right, vec![])
                } else {
                    (vec![], right)
                };
                out.push(Step {
                    span: if nullish { span } else { l.left.span() },
                    op: Op::Branch {
                        yes,
                        no,
                        select: true,
                    },
                });
                return Ok(());
            }
            Expression::CallExpression(c) => self.call(file, c, out)?,
            _ => return Err(fail("expression")),
        };
        out.push(Step { span, op });
        Ok(())
    }

    fn call(&mut self, file: &str, c: &'a CallExpression<'a>, out: &mut Block) -> Result<Op> {
        let fail = |why| unsupported(file, c.span, why);
        let count = c.arguments.len();
        self.charge(96 + file.len() + c.span.size() as usize + count * 16)?;
        let mut method = None;
        let mut helper = None;
        match self
            .graph
            .operation(file, c)
            .map_err(|_| fail("call target"))?
        {
            Ty::Function(signature, _, _) => {
                let Expression::Identifier(id) = c.callee.get_inner_expression() else {
                    return Err(fail("indirect helper"));
                };
                let key = self
                    .graph
                    .target(file, id)
                    .ok_or_else(|| fail("call target"))?;
                helper = Some((key, signature.clone()));
            }
            Ty::Builtin(name) if matches!(name.as_str(), "Number" | "Boolean" | "String") => {
                method = Some(Op::Scalar(count));
            }
            Ty::Method(receiver, name)
                if matches!(receiver.as_ref(),Ty::Builtin(n) if n=="Number")
                    && matches!(name.as_str(), "isFinite" | "isInteger" | "isNaN") =>
            {
                method = Some(Op::Scalar(count));
            }
            Ty::Method(receiver, name)
                if matches!(receiver.as_ref(), Ty::Array(..))
                    && matches!(name.as_str(), "find" | "some") =>
            {
                return self.scan(file, c, name == "find", out);
            }
            Ty::Method(receiver, name) => {
                let member = c
                    .callee
                    .as_member_expression()
                    .ok_or_else(|| fail("method receiver"))?;
                let effect = matches!(
                    name.as_str(),
                    "set" | "add" | "delete" | "push" | "remove" | "moveAfter"
                ) || changes_array(name);
                if !matches!(
                    receiver.as_ref(),
                    Ty::Array(..) | Ty::Writable(_) | Ty::Map(..) | Ty::Set(_) | Ty::String
                ) || (!effect
                    && !matches!(
                        name.as_str(),
                        "get"
                            | "has"
                            | "at"
                            | "includes"
                            | "indexOf"
                            | "trim"
                            | "toLowerCase"
                            | "toUpperCase"
                            | "startsWith"
                            | "endsWith"
                    ))
                {
                    return Err(fail("method"));
                }
                // A comparator reads only the elements that it is given.
                let count = if name == "sort" { 0 } else { count };
                method = Some(Op::Method {
                    name: name.as_str().into(),
                    count,
                    effect,
                });
                let target = effect
                    && matches!(
                        receiver.as_ref(),
                        Ty::Array(_, crate::types::Mode::Collection)
                    );
                self.expr(file, member.object(), out)?;
                if target {
                    out.push(Step {
                        span: member.object().span(),
                        op: Op::CollectionTarget,
                    });
                }
            }
            Ty::Verb(_) => {
                method = Some(Op::Method {
                    name: "verb".into(),
                    count,
                    effect: true,
                });
                self.expr(file, &c.callee, out)?;
            }
            _ => return Err(fail("call target")),
        }
        let mut arguments = vec![];
        let count = match &method {
            Some(Op::Method { count, .. }) => *count,
            _ => count,
        };
        for arg in &c.arguments[..count] {
            let arg = arg.as_expression().ok_or_else(|| fail("spread argument"))?;
            self.expr(file, arg, out)?;
            arguments.push(arg.span());
        }
        if let Some((key, signature)) = helper {
            let summary = self.helper(key, signature, file, c.span)?;
            if arguments.len() != summary.params.len() {
                return Err(fail("helper arity"));
            }
            Ok(Op::Invoke { summary, arguments })
        } else {
            method.ok_or_else(|| fail("call target"))
        }
    }

    /// A straight-line, read-only predicate observes the same source
    /// places on each visit. Use one symbolic element for a nonempty scan
    /// and a separate continuation for a scan that never runs the test.
    fn scan(
        &mut self,
        file: &str,
        c: &'a CallExpression<'a>,
        find: bool,
        out: &mut Block,
    ) -> Result<Op> {
        let span = c.span;
        let fail = || unsupported(file, span, "collection predicate");
        let receiver = c.callee.as_member_expression().ok_or_else(fail)?.object();
        let [Argument::ArrowFunctionExpression(f)] = c.arguments.as_slice() else {
            return Err(fail());
        };
        let [param] = f.params.items.as_slice() else {
            return Err(fail());
        };
        if param.initializer.is_some() || f.params.rest.is_some() || f.body.statements.len() != 1 {
            return Err(fail());
        }
        let predicate = Body::arrow(f).returned().ok_or_else(fail)?;
        self.charge(512 + file.len())?;
        let key = self.binding(file, &param.pattern)?;
        self.expr(file, receiver, out)?;
        out.push(Step {
            span,
            op: Op::Membership,
        });
        let mut yes = vec![
            Step {
                span,
                op: Op::Get(Place::Element),
            },
            Step { span, op: Op::Copy },
            Step {
                span,
                op: Op::Bind(key),
            },
        ];
        let start = yes.len();
        self.expr(file, predicate, &mut yes)?;
        if !yes[start..].iter().all(|s| {
            matches!(
                s.op,
                Op::Load(_)
                    | Op::Constant(_)
                    | Op::Bool(_)
                    | Op::Null
                    | Op::Absent
                    | Op::Get(_)
                    | Op::Combine(_)
                    | Op::Scalar(_)
            )
        }) {
            return Err(fail());
        }
        yes.push(Step {
            span: predicate.span(),
            op: Op::SelectItem { find },
        });
        let no = vec![
            Step {
                span,
                op: Op::Discard,
            },
            Step {
                span,
                op: if find { Op::Absent } else { Op::Bool(false) },
            },
        ];
        Ok(Op::Branch {
            yes,
            no,
            select: true,
        })
    }
}
