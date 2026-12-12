//! Lowers typed projections and constructors. A record keeps its field names
//! until all accesses have been translated to positional slots.
use super::*;

impl<'a> Lower<'a, '_> {
    pub(super) fn record_type(
        &mut self,
        names: Vec<String>,
        fields: Map<u32, FieldType>,
    ) -> TypeId {
        let def = TypeDef::Record { fields };
        for (id, ns) in &self.names {
            if ns == &names && self.plan.types[id.0 as usize] == def {
                return *id;
            }
        }
        let id = TypeId(self.plan.types.len() as u32);
        self.plan.types.push(def);
        self.names.insert(id, names);
        id
    }

    pub(super) fn relation(&self, ty: TypeId) -> Result<RelationId> {
        if let TypeDef::Reference {
            kind: RefKind::RowRef { row_type },
        } = self.plan.types[ty.0 as usize]
            && let Some((&id, _)) = self
                .plan
                .relations
                .iter()
                .find(|(_, r)| r.row_type == row_type)
        {
            return Ok(id);
        }
        Err(Error::error(
            "",
            "PLAN-14",
            "expected a stored row reference",
        ))
    }

    pub(super) fn resolve_row(&self, f: &mut Frame, v: Value) -> Result<(RelationId, Value)> {
        let relation = self.relation(v.ty)?;
        let row = f.push(
            v.ty,
            Operation::RowResolve {
                relation,
                row: v.id,
            },
            v.trace,
        );
        Ok((relation, row))
    }

    pub(super) fn optional(&mut self, ty: TypeId) -> TypeId {
        if matches!(self.plan.types[ty.0 as usize], TypeDef::Optional { .. }) {
            ty
        } else {
            self.ty(TypeDef::Optional { value: ty })
        }
    }

    pub(super) fn cast_value(&mut self, f: &mut Frame, v: Value, ty: TypeId) -> Result<Value> {
        if ty == v.ty {
            return Ok(v);
        }
        if let TypeDef::Optional { value } = self.plan.types[ty.0 as usize]
            && value == v.ty
        {
            return Ok(f.push(ty, Operation::OptionalSome { value: v.id }, v.trace));
        }
        if let TypeDef::Optional { value } = self.plan.types[v.ty.0 as usize]
            && value == ty
        {
            return self.present(f, v);
        }
        Err(f.fail(&format!(
            "incompatible values {:?} and {:?}",
            self.plan.types[v.ty.0 as usize], self.plan.types[ty.0 as usize]
        )))
    }

    pub(super) fn fault(&mut self, f: &mut Frame, msg: &str) {
        let reason = self.literal(f, TypeDef::String, Literal::String { value: msg.into() });
        f.block.exit = Exit::Fault { reason: reason.id };
    }

    /// The verifier needs a local proof even when an earlier guard returned.
    pub(super) fn present(&mut self, f: &mut Frame, v: Value) -> Result<Value> {
        let TypeDef::Optional { value } = self.plan.types[v.ty.0 as usize] else {
            return Ok(v);
        };
        let condition = f.push(
            self.ty(TypeDef::Bool),
            Operation::OptionalIsSome { value: v.id },
            v.trace.clone(),
        );
        let mut yes = self.branch_frame(f, 0)?;
        let got = yes.push(
            value,
            Operation::OptionalGet { value: v.id },
            v.trace.clone(),
        );
        let mut no = self.branch_frame(f, 1)?;
        self.fault(&mut no, "Missing required value");
        Ok(f.push(
            value,
            Operation::If {
                condition: condition.id,
                no: Box::new(no.arm(value, None)),
                yes: Box::new(yes.arm(value, Some(got.id))),
            },
            v.trace,
        ))
    }

    pub(super) fn member(
        &mut self,
        f: &mut Frame,
        v: Value,
        name: &str,
        span: Span,
    ) -> Result<Value> {
        let v = self.present(f, v)?;
        match &self.plan.types[v.ty.0 as usize] {
            TypeDef::Record { fields } => {
                let field = self
                    .names
                    .get(&v.ty)
                    .and_then(|ns| ns.iter().position(|n| n == name))
                    .ok_or_else(|| f.fail(&format!("unknown record field {name}")))?
                    as u32;
                let ty = self.read_type(&fields[&field].clone());
                Ok(f.push(
                    ty,
                    Operation::RecordGet {
                        record: v.id,
                        field,
                    },
                    v.trace,
                ))
            }
            TypeDef::Reference { .. } => {
                let (relation, row) = self.resolve_row(f, v)?;
                let field = FieldId(
                    *self.lock.fields[&relation.0]
                        .active
                        .get(name)
                        .ok_or_else(|| f.fail("unknown reference field"))?,
                );
                let def = self.plan.relations[&relation].fields[&field].clone();
                let mut trace = row.trace;
                trace.insert(self.influence(f, name, span, def.floor, def.write_ceiling.is_some()));
                if !f.pure {
                    f.branch.extend(trace.iter().cloned())
                }
                Ok(f.push(
                    self.read_type(&def.ty),
                    Operation::RowGet { row: row.id, field },
                    trace,
                ))
            }
            TypeDef::Union { cases } => {
                let mut arms = Map::new();
                let mut result = None;
                for (tag, ty) in cases.clone() {
                    let mut arm = self.branch_frame(f, tag)?;
                    if self.names[&ty].iter().any(|n| n == name) {
                        let record = arm.push(
                            ty,
                            Operation::UnionGet { union: v.id, tag },
                            v.trace.clone(),
                        );
                        let field = self.member(&mut arm, record, name, span)?;
                        if result.replace(field.ty).is_some_and(|t| t != field.ty) {
                            return Err(f.fail("incompatible variant fields"));
                        }
                        arm.block.exit = Exit::Yield {
                            value: Some(field.id),
                        };
                    } else {
                        self.fault(&mut arm, "Field absent from union variant")
                    }
                    arms.insert(tag, arm.into_arm());
                }
                let ty = result.ok_or_else(|| f.fail("unknown variant field"))?;
                for arm in arms.values_mut() {
                    arm.body.result = Some(ty)
                }
                Ok(f.push(
                    ty,
                    Operation::Switch {
                        value: v.id,
                        arms,
                        default: None,
                    },
                    v.trace,
                ))
            }
            TypeDef::Set { .. } if name == "size" => {
                let int = self.ty(TypeDef::Int);
                let count = f.push(int, Operation::SetSize { set: v.id }, v.trace);
                Ok(f.push(
                    self.ty(TypeDef::Number),
                    Operation::Convert {
                        from: NumericType::Int,
                        to: NumericType::Number,
                        value: count.id,
                        loss: ConversionLoss::Fault,
                    },
                    count.trace,
                ))
            }
            _ => Err(self.graph.error(
                &f.file,
                span,
                "PLAN-61",
                format!(
                    "cannot read {name} on {:?}",
                    self.plan.types[v.ty.0 as usize]
                ),
            )),
        }
    }

    pub(super) fn chain(
        &mut self,
        f: &mut Frame,
        m: &'a StaticMemberExpression<'a>,
    ) -> Result<Value> {
        let v = self.expr(f, &m.object)?;
        let TypeDef::Optional { value } = self.plan.types[v.ty.0 as usize] else {
            return self.member(f, v, m.property.name.as_str(), m.span);
        };
        let condition = f.push(
            self.ty(TypeDef::Bool),
            Operation::OptionalIsSome { value: v.id },
            v.trace.clone(),
        );
        let mut yes = self.branch_frame(f, 0)?;
        let row = yes.push(
            value,
            Operation::OptionalGet { value: v.id },
            v.trace.clone(),
        );
        let field = self.member(&mut yes, row, m.property.name.as_str(), m.span)?;
        let ty = self.optional(field.ty);
        let field = self.cast_value(&mut yes, field, ty)?;
        let mut no = self.branch_frame(f, 1)?;
        let none = no.push(ty, Operation::OptionalNone, Trace::new());
        if !f.pure {
            f.branch.extend(yes.branch.iter().cloned())
        }
        Ok(f.push(
            ty,
            Operation::If {
                condition: condition.id,
                no: Box::new(no.arm(ty, Some(none.id))),
                yes: Box::new(yes.arm(ty, Some(field.id))),
            },
            field.trace,
        ))
    }

    pub(super) fn bind_value(&mut self, f: &mut Frame, p: &BindingPattern, v: Value) -> Result<()> {
        if let BindingPattern::ObjectPattern(o) = p
            && o.rest.is_none()
        {
            for prop in &o.properties {
                let name = prop
                    .key
                    .static_name()
                    .filter(|_| !prop.computed)
                    .ok_or_else(|| f.fail("expected a named property"))?;
                let value = self.member(f, v.clone(), &name, prop.span)?;
                self.bind_value(f, &prop.value, value)?;
            }
            Ok(())
        } else {
            f.bind(p, Binding::Local(v))
        }
    }

    pub(super) fn expected(
        &mut self,
        f: &mut Frame,
        e: &'a Expression<'a>,
        ty: TypeId,
    ) -> Result<Value> {
        let e = e.get_inner_expression();
        if let TypeDef::Optional { value } = self.plan.types[ty.0 as usize] {
            if self.undefined(f, e) {
                return Ok(f.push(ty, Operation::OptionalNone, Trace::new()));
            }
            if matches!(
                e,
                Expression::ObjectExpression(_) | Expression::StringLiteral(_)
            ) {
                let v = self.expected(f, e, value)?;
                return self.cast_value(f, v, ty);
            }
        }
        if let Expression::StringLiteral(l) = e
            && let TypeDef::Enum { cases } = &self.plan.types[ty.0 as usize]
        {
            let text = crate::frontend::literal(l);
            let tag = cases
                .iter()
                .find(|(_, n)| n.index_key() == text.as_bytes())
                .map(|(t, _)| *t)
                .ok_or_else(|| f.fail("unknown enum literal"))?;
            let constant = self.constant(ty, Literal::Enum { tag });
            return Ok(f.push(ty, Operation::Constant { constant }, Trace::new()));
        }
        if let Expression::ObjectExpression(o) = e {
            if let TypeDef::Union { cases } = &self.plan.types[ty.0 as usize] {
                let tag = self.variants[&ty]
                    .iter()
                    .position(|variant| {
                        o.properties.iter().any(|p| {
                            let ObjectPropertyKind::ObjectProperty(p) = p else {
                                return false;
                            };
                            let Expression::StringLiteral(l) = &p.value else {
                                return false;
                            };
                            p.key
                                .static_name()
                                .and_then(|n| variant.fields()?.get(n.as_ref()))
                                .is_some_and(|field| {
                                    field.ty == Ty::Literal(crate::frontend::literal(l))
                                })
                        })
                    })
                    .ok_or_else(|| f.fail("missing discriminant"))?
                    as u32;
                let v = self.expected(f, e, cases[&tag])?;
                return Ok(f.push(ty, Operation::UnionNew { tag, value: v.id }, v.trace));
            }
            if let TypeDef::Record { fields } = &self.plan.types[ty.0 as usize] {
                let fields = fields.clone();
                let mut entries = vec![];
                let mut trace = Trace::new();
                for p in &o.properties {
                    let ObjectPropertyKind::ObjectProperty(p) = p else {
                        return Err(f.fail("use named record fields"));
                    };
                    let name = p
                        .key
                        .static_name()
                        .filter(|_| !p.computed)
                        .ok_or_else(|| f.fail("expected a named property"))?;
                    let field = self.names[&ty]
                        .iter()
                        .position(|n| n == &name)
                        .ok_or_else(|| f.fail("unknown record field"))?
                        as u32;
                    let want = self.read_type(&fields[&field]);
                    let v = self.expected(f, &p.value, want)?;
                    trace.extend(v.trace);
                    entries.push(RecordEntry { field, value: v.id });
                }
                return Ok(f.push(ty, Operation::RecordNew { fields: entries }, trace));
            }
        }
        if let Expression::ArrayExpression(a) = e
            && let TypeDef::Array { element } = self.plan.types[ty.0 as usize]
        {
            let mut elements = vec![];
            let mut trace = Trace::new();
            for el in &a.elements {
                let v = self.expected(
                    f,
                    el.as_expression()
                        .ok_or_else(|| f.fail("expected an array element"))?,
                    element,
                )?;
                elements.push(v.id);
                trace.extend(v.trace);
            }
            return Ok(f.push(ty, Operation::ArrayNew { elements }, trace));
        }
        let v = self.expr(f, e)?;
        self.cast_value(f, v, ty)
    }

    pub(super) fn undefined(&self, f: &Frame, e: &Expression) -> bool {
        matches!(e.get_inner_expression(),Expression::Identifier(id) if id.name=="undefined" && self.graph.symbol(&f.file,id).is_none())
    }
}

impl Frame {
    pub(super) fn into_arm(self) -> Arm {
        Arm {
            arguments: (0..self.block.parameters.len() as u32)
                .map(ValueId)
                .collect(),
            body: self.block,
        }
    }

    pub(super) fn arm(mut self, ty: TypeId, value: Option<ValueId>) -> Arm {
        self.block.result = Some(ty);
        if value.is_some() {
            self.block.exit = Exit::Yield { value };
        }
        self.into_arm()
    }
}

impl<'a> Lower<'a, '_> {
    pub(super) fn logical(
        &mut self,
        f: &mut Frame,
        left: Value,
        op: &str,
        right: &'a Expression<'a>,
        span: Span,
    ) -> Result<Value> {
        // For ||, absence and a present falsy scalar both select the
        // fallback. Normalize absence before testing the scalar so the
        // fallback is evaluated once, on the selected branch only.
        if op == "||"
            && let TypeDef::Optional { value } = self.plan.types[left.ty.0 as usize]
        {
            let zero = match self.plan.types[value.0 as usize] {
                TypeDef::Number => Some(Literal::Number {
                    value: Number::new(0.),
                }),
                TypeDef::String => Some(Literal::String { value: "".into() }),
                TypeDef::Bool => Some(Literal::Bool { value: false }),
                _ => None,
            };
            if let Some(zero) = zero {
                let test = f.push(
                    self.ty(TypeDef::Bool),
                    Operation::OptionalIsSome { value: left.id },
                    left.trace.clone(),
                );
                let mut yes = self.branch_frame(f, 0)?;
                let mut no = self.branch_frame(f, 1)?;
                let got = yes.push(
                    value,
                    Operation::OptionalGet { value: left.id },
                    left.trace.clone(),
                );
                let constant = self.constant(value, zero);
                let empty = no.push(value, Operation::Constant { constant }, Trace::new());
                let normalized = f.push(
                    value,
                    Operation::If {
                        condition: test.id,
                        yes: Box::new(yes.arm(value, Some(got.id))),
                        no: Box::new(no.arm(value, Some(empty.id))),
                    },
                    left.trace,
                );
                return self.logical(f, normalized, op, right, span);
            }
        }
        if self.plan.types[left.ty.0 as usize] == TypeDef::Bool && op != "??" {
            let mut arms = [Some(right), None];
            if op == "||" {
                arms.swap(0, 1)
            }
            return self.choose(f, left, arms, span);
        }
        let mut yes = self.branch_frame(f, 0)?;
        let mut no = self.branch_frame(f, 1)?;
        let mut trace = left.trace.clone();
        no.branch.extend(trace.clone());
        let other = self.expr(&mut no, right)?;
        trace.extend(other.trace.clone());
        let (cond, first) = match self.plan.types[left.ty.0 as usize] {
            TypeDef::Optional { value } => {
                let cond = f.push(
                    self.ty(TypeDef::Bool),
                    Operation::OptionalIsSome { value: left.id },
                    left.trace.clone(),
                );
                let first = yes.push(value, Operation::OptionalGet { value: left.id }, left.trace);
                (cond, first)
            }
            TypeDef::String | TypeDef::Number if op == "||" => {
                let zero = if self.plan.types[left.ty.0 as usize] == TypeDef::Number {
                    self.literal(
                        f,
                        TypeDef::Number,
                        Literal::Number {
                            value: Number::new(0.),
                        },
                    )
                } else {
                    self.literal(f, TypeDef::String, Literal::String { value: "".into() })
                };
                (self.binary(f, left.clone(), "!==", zero)?, left)
            }
            _ => return Err(f.fail("invalid logical operands")),
        };
        // The condition may have introduced new parent slots.
        let ty = if matches!(
            self.plan.types[other.ty.0 as usize],
            TypeDef::Optional { .. }
        ) {
            other.ty
        } else {
            first.ty
        };
        let first = self.cast_value(&mut yes, first, ty)?;
        let other = self.cast_value(&mut no, other, ty)?;
        if !f.pure {
            f.branch.extend(no.branch.iter().cloned())
        }
        Ok(f.push(
            ty,
            Operation::If {
                condition: cond.id,
                yes: Box::new(yes.arm(ty, Some(first.id))),
                no: Box::new(no.arm(ty, Some(other.id))),
            },
            trace,
        ))
    }

    pub(super) fn compare_optional(
        &mut self,
        f: &mut Frame,
        a: Value,
        op: &str,
        b: Value,
    ) -> Result<Value> {
        if !matches!(op, "===" | "!==") {
            let a = self.present(f, a)?;
            let b = self.present(f, b)?;
            return self.binary(f, a, op, b);
        }
        let TypeDef::Optional { value } = self.plan.types[a.ty.0 as usize] else {
            return self.compare_optional(f, b, op, a);
        };
        let condition = f.push(
            self.ty(TypeDef::Bool),
            Operation::OptionalIsSome { value: a.id },
            a.trace.clone(),
        );
        let mut yes = self.branch_frame(f, 0)?;
        let mut no = self.branch_frame(f, 1)?;
        let inner = yes.push(
            value,
            Operation::OptionalGet { value: a.id },
            a.trace.clone(),
        );
        let other = if matches!(self.plan.types[b.ty.0 as usize], TypeDef::Optional { .. }) {
            let some = no.push(
                self.ty(TypeDef::Bool),
                Operation::OptionalIsSome { value: b.id },
                b.trace.clone(),
            );
            if op == "!==" {
                some
            } else {
                no.push(some.ty, Operation::Not { value: some.id }, some.trace)
            }
        } else {
            self.literal(&mut no, TypeDef::Bool, Literal::Bool { value: op == "!==" })
        };
        let cmp = self.binary(&mut yes, inner, op, b)?;
        let ty = cmp.ty;
        Ok(f.push(
            ty,
            Operation::If {
                condition: condition.id,
                no: Box::new(no.arm(ty, Some(other.id))),
                yes: Box::new(yes.arm(ty, Some(cmp.id))),
            },
            cmp.trace,
        ))
    }

    pub(super) fn dispatch(
        &mut self,
        f: &mut Frame,
        sw: &'a SwitchStatement<'a>,
        result: Option<TypeId>,
    ) -> Result<Option<Value>> {
        let Expression::StaticMemberExpression(m) = sw.discriminant.get_inner_expression() else {
            return Err(f.fail("switch on a union discriminant"));
        };
        let union = self.expr(f, &m.object)?;
        let variants = self
            .variants
            .get(&union.ty)
            .cloned()
            .ok_or_else(|| f.fail("expected a union"))?;
        let mut arms = Map::new();
        let mut trace = union.trace.clone();
        for (index, case) in sw.cases.iter().enumerate() {
            let Some(Expression::StringLiteral(s)) = &case.test else {
                return Err(f.fail("use literal cases"));
            };
            let tag = variants
                .iter()
                .position(|t| {
                    t.fields()
                        .and_then(|fs| fs.get(m.property.name.as_str()))
                        .is_some_and(|field| field.ty == Ty::Literal(crate::frontend::literal(s)))
                })
                .ok_or_else(|| f.fail("unknown union tag"))? as u32;
            let mut arm = self.branch_frame(f, tag)?;
            arm.branch.extend(union.trace.clone());
            arm.returns = result;
            let terminated = self.case_body(&mut arm, &case.consequent)?;
            if !terminated && index + 1 < sw.cases.len() {
                return Err(f.fail("end each case with break, return or throw"));
            }
            if let Some(ty) = result {
                let Exit::Return { value: Some(value) } = arm.block.exit else {
                    return Err(f.fail("expected a return in each case"));
                };
                arm.block.result = Some(ty);
                arm.block.exit = Exit::Yield { value: Some(value) };
            }
            f.merge_bindings(&arm);
            trace.extend(arm.branch.iter().cloned());
            if arms.insert(tag, arm.into_arm()).is_some() {
                return Err(f.fail("duplicate case"));
            }
        }
        let op = Operation::Switch {
            value: union.id,
            arms,
            default: None,
        };
        if let Some(ty) = result {
            Ok(Some(f.push(ty, op, trace)))
        } else {
            f.branch.extend(trace);
            f.effect(op);
            Ok(None)
        }
    }

    fn case_body(&mut self, f: &mut Frame, statements: &'a [Statement<'a>]) -> Result<bool> {
        let mut terminated = false;
        for st in statements {
            if terminated {
                return Err(f.fail("unreachable statement after case exit"));
            }
            terminated = match st {
                Statement::BlockStatement(b) => self.case_body(f, &b.body)?,
                Statement::BreakStatement(b) if b.label.is_none() => true,
                _ => {
                    self.statement(f, st)?;
                    matches!(f.block.exit, Exit::Return { .. } | Exit::Fault { .. })
                }
            };
        }
        Ok(terminated)
    }
}
