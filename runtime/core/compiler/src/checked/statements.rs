//! Keep structured exits inside their loop or helper. The consumer decides
//! how many alternatives to retain and when a back edge needs a residual.

use super::*;

impl<'a> Builder<'_, 'a, '_> {
    fn variable(
        &mut self,
        file: &str,
        v: &'a VariableDeclaration<'a>,
        out: &mut Block,
    ) -> Result<()> {
        for d in &v.declarations {
            let init = d
                .init
                .as_ref()
                .ok_or_else(|| unsupported(file, d.span, "initializer"))?;
            if matches!(
                init.get_inner_expression(),
                Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_)
            ) {
                continue;
            }
            self.expr(file, init, out)?;
            let span = d.span;
            if let BindingPattern::ObjectPattern(obj) = &d.id {
                if obj.rest.is_some() {
                    return Err(unsupported(file, span, "rest binding"));
                }
                for prop in &obj.properties {
                    let span = prop.span;
                    self.charge(128 + span.size() as usize)?;
                    let key = prop
                        .key
                        .static_name()
                        .filter(|_| !prop.computed)
                        .ok_or_else(|| unsupported(file, span, "binding key"))?;
                    out.push(Step { span, op: Op::Copy });
                    out.push(Step {
                        span,
                        op: Op::Get(Place::Field(key.as_ref().into())),
                    });
                    out.push(Step {
                        span,
                        op: Op::Bind(self.binding(file, &prop.value)?),
                    });
                }
                out.push(Step {
                    span,
                    op: Op::Discard,
                });
            } else {
                out.push(Step {
                    span,
                    op: Op::Bind(self.binding(file, &d.id)?),
                });
            }
        }
        Ok(())
    }

    /// Lowers what a function returns. A change gives no value (LANG-35).
    pub(super) fn returned(
        &mut self,
        file: &str,
        e: &'a Expression<'a>,
        out: &mut Block,
    ) -> Result<()> {
        if !self.graph.facts.only_changes(file, e) {
            return self.expr(file, e, out);
        }
        self.action(file, e, out)?;
        out.push(Step {
            span: e.span(),
            op: Op::Absent,
        });
        Ok(())
    }

    fn action(&mut self, file: &str, e: &'a Expression<'a>, out: &mut Block) -> Result<()> {
        let e = e.get_inner_expression();
        let span = e.span();
        self.charge(128 + span.size() as usize + file.len())?;
        if let Expression::SequenceExpression(steps) = e {
            for step in &steps.expressions {
                self.action(file, step, out)?;
            }
            return Ok(());
        }
        let fail = |why| unsupported(file, span, why);
        let (target, op, rhs) = match e {
            Expression::AssignmentExpression(a) => (
                a.left
                    .as_simple_assignment_target()
                    .ok_or_else(|| fail("assignment pattern"))?,
                a.operator.as_str(),
                Some(&a.right),
            ),
            Expression::UpdateExpression(u) => (&u.argument, u.operator.as_str(), None),
            _ => {
                self.expr(file, e, out)?;
                out.push(Step {
                    span,
                    op: Op::Discard,
                });
                return Ok(());
            }
        };
        let store = if let SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = target {
            let key = self
                .graph
                .symbol(file, id)
                .ok_or_else(|| fail("assignment target"))?;
            if op != "=" {
                out.push(Step {
                    span: id.span,
                    op: Op::Load(key.clone()),
                });
            }
            Op::Bind(key)
        } else {
            let m = target
                .as_member_expression()
                .ok_or_else(|| fail("assignment target"))?;
            self.expr(file, m.object(), out)?;
            if let Some((_, name)) = m.static_property_info() {
                let name: Rc<str> = name.into();
                if op != "=" {
                    out.push(Step { span, op: Op::Copy });
                    out.push(Step {
                        span: m.span(),
                        op: Op::Get(Place::Field(name.clone())),
                    });
                }
                let state = matches!(m.object().get_inner_expression(),Expression::Identifier(id)
                    if self.state.is_some() && self.graph.symbol(file,id)==self.state);
                Op::Write { field: name, state }
            } else if let MemberExpression::ComputedMemberExpression(m) = m
                && op == "="
            {
                self.expr(file, &m.expression, out)?;
                Op::Method {
                    name: "index".into(),
                    count: 2,
                    effect: true,
                }
            } else {
                return Err(fail("computed destination"));
            }
        };
        if let Some(rhs) = rhs {
            self.expr(file, rhs, out)?;
        } else {
            out.push(Step {
                span,
                op: Op::Constant(Some(1.)),
            });
        }
        if op != "=" {
            let op = match op {
                "++" | "+=" => "+",
                "--" | "-=" => "-",
                "*=" => "*",
                "/=" => "/",
                "%=" => "%",
                "**=" => "**",
                "<<=" => "<<",
                ">>=" => ">>",
                _ => return Err(fail("assignment operator")),
            };
            out.push(Step {
                span,
                op: Op::Combine(op),
            });
            if matches!(self.graph.checked(file, span), Ok(Ty::Int)) {
                out.push(Step {
                    span,
                    op: Op::CanFault,
                });
            }
        }
        let indexed = matches!(store, Op::Method { .. });
        out.push(Step { span, op: store });
        if indexed {
            out.push(Step {
                span,
                op: Op::Discard,
            })
        }
        Ok(())
    }

    pub(super) fn statement(
        &mut self,
        file: &str,
        st: &'a Statement<'a>,
        out: &mut Block,
    ) -> Result<()> {
        self.charge(96 + file.len())?;
        let span = st.span();
        let op = match st {
            Statement::BlockStatement(block) => {
                for st in &block.body {
                    self.statement(file, st, out)?
                }
                return Ok(());
            }
            Statement::VariableDeclaration(v) => return self.variable(file, v, out),
            Statement::ExpressionStatement(s) => return self.action(file, &s.expression, out),
            Statement::IfStatement(i) => {
                self.expr(file, &i.test, out)?;
                let (mut yes, mut no) = (vec![], vec![]);
                self.statement(file, &i.consequent, &mut yes)?;
                if let Some(alt) = &i.alternate {
                    self.statement(file, alt, &mut no)?;
                }
                out.push(Step {
                    span: i.test.span(),
                    op: Op::Branch {
                        yes,
                        no,
                        select: false,
                    },
                });
                return Ok(());
            }
            Statement::ReturnStatement(r) => {
                if let Some(e) = &r.argument {
                    self.returned(file, e, out)?;
                } else {
                    out.push(Step {
                        span,
                        op: Op::Absent,
                    })
                }
                Op::Return
            }
            Statement::ThrowStatement(t) => {
                if let Expression::NewExpression(e) = t.argument.get_inner_expression()
                    && let Expression::Identifier(id) = &e.callee
                    && id.name == "Error"
                    && self.graph.symbol(file, id).is_none()
                    && let [arg] = e.arguments.as_slice()
                    && let Some(x) = arg.as_expression()
                {
                    self.expr(file, x, out)?;
                    Op::Fault
                } else {
                    return Err(unsupported(file, span, "throw expression"));
                }
            }
            Statement::ForOfStatement(f) => {
                let ForStatementLeft::VariableDeclaration(v) = &f.left else {
                    return Err(unsupported(file, span, "loop variable"));
                };
                let [d] = v.declarations.as_slice() else {
                    return Err(unsupported(file, span, "loop variable"));
                };
                self.expr(file, &f.right, out)?;
                let mut body = vec![];
                self.statement(file, &f.body, &mut body)?;
                let key = self.binding(file, &d.id)?;
                out.push(Step {
                    span: f.right.span(),
                    op: Op::Each { key, body },
                });
                return Ok(());
            }
            Statement::ForStatement(f) => {
                if let Some(init) = &f.init {
                    if let ForStatementInit::VariableDeclaration(v) = init {
                        self.variable(file, v, out)?;
                    } else if let Some(x) = init.as_expression() {
                        self.action(file, x, out)?;
                    }
                }
                let (mut test, mut body, mut update) = (vec![], vec![], vec![]);
                if let Some(e) = &f.test {
                    self.expr(file, e, &mut test)?
                }
                self.statement(file, &f.body, &mut body)?;
                if let Some(e) = &f.update {
                    self.action(file, e, &mut update)?
                }
                out.push(Step {
                    span: f.test.as_ref().map_or(span, GetSpan::span),
                    op: Op::Loop {
                        test,
                        body,
                        update,
                        first: false,
                    },
                });
                return Ok(());
            }
            Statement::WhileStatement(_) | Statement::DoWhileStatement(_) => {
                let (first, condition, st) = match st {
                    Statement::WhileStatement(w) => (false, &w.test, &w.body),
                    Statement::DoWhileStatement(w) => (true, &w.test, &w.body),
                    _ => unreachable!(),
                };
                let (mut test, mut body) = (vec![], vec![]);
                self.expr(file, condition, &mut test)?;
                self.statement(file, st, &mut body)?;
                out.push(Step {
                    span: condition.span(),
                    op: Op::Loop {
                        test,
                        body,
                        update: vec![],
                        first,
                    },
                });
                return Ok(());
            }
            Statement::SwitchStatement(sw) => {
                self.expr(file, &sw.discriminant, out)?;
                let body = self.cases(file, sw)?;
                out.push(Step {
                    span: sw.discriminant.span(),
                    op: Op::Switch { body },
                });
                return Ok(());
            }
            Statement::ContinueStatement(c) if c.label.is_none() => Op::Continue,
            Statement::BreakStatement(b) if b.label.is_none() => Op::Break,
            Statement::EmptyStatement(_) | Statement::FunctionDeclaration(_) => return Ok(()),
            _ => return Err(unsupported(file, span, "statement")),
        };
        out.push(Step { span, op });
        Ok(())
    }
    /// Lowers the cases of a `switch` to tests in their order. Each case runs
    /// its statements and leaves. The statements of `default` come last, so a
    /// case that shares them only skips the tests after it.
    fn cases(&mut self, file: &str, sw: &'a SwitchStatement<'a>) -> Result<Block> {
        if sw.cases.len() > MAX_PATHS {
            return Err(unsupported(file, sw.span, "alternative limit"));
        }
        let (groups, default) = crate::frontend::cases(sw);
        // A test of a state field by its own name says that the field is true.
        // A case says so only in a `switch (true)`.
        let truth = matches!(
            sw.discriminant.get_inner_expression(),
            Expression::BooleanLiteral(value) if value.value
        );
        // Without a `default`, one of the cases matches each listed value.
        let covered = default.is_none()
            && matches!(self.graph.checked(file, sw.discriminant.span()), Ok(ty) if finite(ty));
        let mut rest = vec![];
        let mut last = vec![];
        for (index, group) in groups.iter().enumerate().rev() {
            let mut statements = vec![];
            for st in &group[group.len() - 1].consequent {
                self.statement(file, st, &mut statements)?;
            }
            if default == Some(index) {
                last = std::mem::take(&mut statements);
            } else {
                statements.push(Step {
                    span: group[group.len() - 1].span,
                    op: Op::Break,
                });
            }
            let mut tests = group.iter().filter_map(|case| {
                let test = case.test.as_ref()?;
                Some((test, if truth { test.span() } else { case.span }))
            });
            let Some((first, mut span)) = tests.next() else {
                continue;
            };
            let mut block = vec![];
            self.case(file, first, &mut block)?;
            for (test, place) in tests {
                block.push(Step { span, op: Op::Copy });
                let mut no = vec![Step {
                    span,
                    op: Op::Discard,
                }];
                self.case(file, test, &mut no)?;
                block.push(Step {
                    span,
                    op: Op::Branch {
                        yes: vec![],
                        no,
                        select: true,
                    },
                });
                span = place;
            }
            if covered && index + 1 == groups.len() {
                block.push(Step {
                    span,
                    op: Op::Discard,
                });
                block.extend(statements);
            } else {
                block.push(Step {
                    span,
                    op: Op::Branch {
                        yes: statements,
                        no: rest,
                        select: false,
                    },
                });
            }
            rest = block;
        }
        rest.extend(last);
        Ok(rest)
    }

    /// Compares the value on the stack with one case and keeps it there.
    fn case(&mut self, file: &str, test: &'a Expression<'a>, out: &mut Block) -> Result<()> {
        let span = test.span();
        out.push(Step { span, op: Op::Copy });
        self.expr(file, test, out)?;
        out.push(Step {
            span,
            op: Op::Combine("==="),
        });
        Ok(())
    }
}
