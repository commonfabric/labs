//! Lowers `null` and types that include it (LANG-96). A nullable type is a
//! union of `null` and the other type. Absence is a separate optional layer
//! around it, so the two empty values stay apart.

use super::*;
use function::Projection;

/// The union case that holds `null`.
const NULL: u32 = 0;
/// The union case that holds the other type.
const VALUE: u32 = 1;

impl<'a> Lower<'a, '_> {
    pub(super) fn null_type(&mut self) -> TypeId {
        self.ty(TypeDef::Null)
    }

    pub(super) fn is_null(&self, ty: TypeId) -> bool {
        matches!(self.plan.types[ty.0 as usize], TypeDef::Null)
    }

    pub(super) fn nullable(&mut self, value: TypeId) -> TypeId {
        let null = self.null_type();
        self.ty(TypeDef::Union {
            cases: [(NULL, null), (VALUE, value)].into(),
        })
    }

    /// Returns the type beside `null`, if the type includes `null`.
    pub(super) fn nullable_payload(&self, ty: TypeId) -> Option<TypeId> {
        let TypeDef::Union { cases } = &self.plan.types[ty.0 as usize] else {
            return None;
        };
        cases
            .get(&NULL)
            .is_some_and(|&case| self.is_null(case))
            .then(|| cases[&VALUE])
    }

    /// Lowers a declared default, which can be `null` where the type permits it.
    pub(super) fn default_value(&self, ty: TypeId, value: &Ty) -> Result<Literal> {
        if self.is_null(ty) && matches!(value, Ty::Null) {
            return Ok(Literal::Null);
        }
        let Some(other) = self.nullable_payload(ty) else {
            return schema::default_literal(&self.plan.types[ty.0 as usize], value);
        };
        let (tag, payload) = match value {
            Ty::Null => (NULL, Literal::Null),
            _ => (VALUE, self.default_value(other, value)?),
        };
        Ok(Literal::Union {
            tag,
            payload: Box::new(payload),
        })
    }

    /// Reports whether `default_value` knows a value of the type.
    pub(super) fn can_default(&self, ty: TypeId) -> bool {
        let scalar = matches!(
            self.plan.types[ty.0 as usize],
            TypeDef::Bool
                | TypeDef::Number
                | TypeDef::String
                | TypeDef::Enum { .. }
                | TypeDef::Array { .. }
        );
        scalar || self.admits_null(ty)
    }

    /// Reports whether the type's only values are `null` and absence.
    pub(super) fn only_null(&self, ty: TypeId) -> bool {
        match self.plan.types[ty.0 as usize] {
            TypeDef::Optional { value } => self.is_null(value),
            _ => self.is_null(ty),
        }
    }

    /// Reports whether `null` is one of the type's values.
    pub(super) fn admits_null(&self, ty: TypeId) -> bool {
        let ty = match self.plan.types[ty.0 as usize] {
            TypeDef::Optional { value } => value,
            _ => ty,
        };
        self.is_null(ty) || self.nullable_payload(ty).is_some()
    }

    /// Reports whether an arrow function's result needs its declared type,
    /// because a `null` alone does not tell the other type.
    pub(super) fn returns_null(&self, ty: TypeId, result: &Expression<'_>) -> bool {
        fn literal(e: &Expression<'_>) -> bool {
            match e.get_inner_expression() {
                Expression::ObjectExpression(_) | Expression::ArrayExpression(_) => true,
                Expression::ConditionalExpression(c) => {
                    literal(&c.consequent) || literal(&c.alternate)
                }
                _ => false,
            }
        }
        if self.admits_null(ty) {
            return true;
        }
        if !literal(result) {
            return false;
        }
        let mut seen = Set::new();
        let mut pending = vec![ty];
        while let Some(ty) = pending.pop() {
            if !seen.insert(ty) {
                continue;
            }
            match &self.plan.types[ty.0 as usize] {
                _ if self.is_null(ty) => return true,
                TypeDef::Record { fields } => pending.extend(fields.values().map(|f| f.ty)),
                TypeDef::Union { cases } => pending.extend(cases.values()),
                TypeDef::Array { element: ty } | TypeDef::Optional { value: ty } => {
                    pending.push(*ty)
                }
                _ => {}
            }
        }
        false
    }

    /// Runs one arm for `null` and one for the other type. Each arm yields a
    /// value of type `ty`, or ends the function.
    pub(super) fn match_null(
        &mut self,
        f: &mut Frame,
        v: Value,
        ty: TypeId,
        null: impl FnOnce(&mut Self, &mut Frame) -> Result<Option<Value>>,
        value: impl FnOnce(&mut Self, &mut Frame, Value) -> Result<Value>,
    ) -> Result<Value> {
        let payload = self
            .nullable_payload(v.ty)
            .ok_or_else(|| f.fail("expected a value that can be null"))?;
        let mut empty = self.branch_frame(f, NULL)?;
        let first = null(self, &mut empty)?;
        let mut present = self.branch_frame(f, VALUE)?;
        let inner = present
            .push(
                payload,
                Operation::UnionGet {
                    union: v.id,
                    tag: VALUE,
                },
                v.trace.clone(),
            )
            .with_allocations(f.project(&v.allocations, Projection::Variant(VALUE)));
        let second = value(self, &mut present, inner)?;
        let mut trace = v.trace.clone();
        trace.extend(second.trace.iter().cloned());
        let mut allocations = second.allocations.clone();
        if let Some(first) = &first {
            trace.extend(first.trace.iter().cloned());
            allocations.merge(&first.allocations);
        } else {
            empty.block.exit = Exit::InvalidValue;
        }
        if !f.pure {
            f.branch.extend(empty.branch.iter().cloned());
            f.branch.extend(present.branch.iter().cloned());
        }
        let empty = if let Some(first) = first {
            empty.arm(ty, Some(first.id))
        } else {
            let mut arm = empty.into_arm();
            arm.body.result = Some(ty);
            arm
        };
        let arms = [(NULL, empty), (VALUE, present.arm(ty, Some(second.id)))].into();
        Ok(f.push(
            ty,
            Operation::Switch {
                value: v.id,
                arms,
                default: None,
            },
            trace,
        )
        .with_allocations(allocations))
    }

    /// Reads a value that an earlier guard found not to be `null`. The verifier
    /// needs the proof at the read.
    pub(super) fn not_null(&mut self, f: &mut Frame, v: Value) -> Result<Value> {
        let Some(payload) = self.nullable_payload(v.ty) else {
            return Ok(v);
        };
        self.match_null(f, v, payload, |_, _| Ok(None), |_, _, value| Ok(value))
    }

    /// Reads what a guard left of a value that can be absent or `null`. The
    /// checker records the narrower type at each expression. A row stays as it
    /// is: its uses accept one that can be absent, and a new value would hide
    /// from the check of removed rows that two names hold the same row.
    pub(super) fn narrow(
        &mut self,
        f: &mut Frame,
        e: &'a Expression<'a>,
        v: Value,
    ) -> Result<Value> {
        let optional = matches!(self.plan.types[v.ty.0 as usize], TypeDef::Optional { .. })
            && !self.is_row(&v);
        if !optional && !self.admits_null(v.ty) {
            return Ok(v);
        }
        let span = e.get_inner_expression().span();
        let Ok(checked) = self.graph.checked(&f.file, span).cloned() else {
            return Ok(v);
        };
        let v = if optional && checked.excludes_absence() {
            self.present_or(f, v, None)?
        } else {
            v
        };
        if !self.admits_null(v.ty) {
            return Ok(v);
        }
        match checked {
            Ty::Null if !self.is_null(v.ty) => {
                let null = self.null_type();
                return Ok(f.push(null, Operation::Null, v.trace));
            }
            ty if !ty.admits_null() => {}
            _ => return Ok(v),
        }
        self.map_optional(f, v, |this, f, value| this.not_null(f, value))
    }

    /// Replaces a `null` with absence.
    pub(super) fn absent_if_null(&mut self, f: &mut Frame, v: Value) -> Result<Value> {
        if let TypeDef::Optional { value } = self.plan.types[v.ty.0 as usize] {
            let payload = self.nullable_payload(value).unwrap_or(value);
            let ty = self.optional(payload);
            let condition = f.push(
                self.ty(TypeDef::Bool),
                Operation::OptionalIsSome { value: v.id },
                v.trace.clone(),
            );
            let mut yes = self.branch_frame(f, 0)?;
            let inner = yes
                .push(value, Operation::OptionalGet { value: v.id }, v.trace)
                .with_allocations(v.allocations);
            let inner = self.absent_if_null(&mut yes, inner)?;
            let mut no = self.branch_frame(f, 1)?;
            let none = no.push(ty, Operation::OptionalNone, Trace::new());
            return Ok(f
                .push(
                    ty,
                    Operation::If {
                        condition: condition.id,
                        yes: Box::new(yes.arm(ty, Some(inner.id))),
                        no: Box::new(no.arm(ty, Some(none.id))),
                    },
                    inner.trace,
                )
                .with_allocations(inner.allocations));
        }
        if self.is_null(v.ty) {
            let ty = self.optional(v.ty);
            return Ok(f.push(ty, Operation::OptionalNone, v.trace));
        }
        let payload = self
            .nullable_payload(v.ty)
            .ok_or_else(|| f.fail("expected a value that can be null"))?;
        let ty = self.optional(payload);
        self.match_null(
            f,
            v,
            ty,
            |_, arm| Ok(Some(arm.push(ty, Operation::OptionalNone, Trace::new()))),
            |this, arm, value| this.convert_value(arm, value, ty),
        )
    }

    /// Converts between types of which at least one includes `null`. Returns
    /// `None` where neither does.
    pub(super) fn convert_null(
        &mut self,
        f: &mut Frame,
        v: &Value,
        ty: TypeId,
        checked: Option<&Ty>,
    ) -> Result<Option<Value>> {
        if !self.admits_null(ty) && !self.admits_null(v.ty) {
            return Ok(None);
        }
        let v = v.clone();
        let checked = checked.map(|ty| match ty {
            Ty::Optional(inner) => inner.as_ref(),
            other => other,
        });
        if let TypeDef::Optional { value } = self.plan.types[ty.0 as usize] {
            if matches!(self.plan.types[v.ty.0 as usize], TypeDef::Optional { .. }) {
                let checked = checked.cloned();
                let value = self.map_optional(f, v, |this, arm, inner| {
                    this.convert_checked_value(arm, inner, value, checked.as_ref())
                })?;
                return Ok(Some(value));
            }
            let inner = self.convert_checked_value(f, v, value, checked)?;
            let allocations = inner.allocations;
            return Ok(Some(
                f.push(ty, Operation::OptionalSome { value: inner.id }, inner.trace)
                    .with_allocations(allocations),
            ));
        }
        let v = self.present_or(f, v, None)?;
        if v.ty == ty {
            return Ok(Some(v));
        }
        if self.is_null(ty) {
            // The checker found `null` here, so the value has no other content.
            return Ok(Some(f.push(ty, Operation::Null, v.trace)));
        }
        let checked = checked
            .map(|ty| match ty {
                Ty::Nullable(inner) => inner.as_ref(),
                other => other,
            })
            .cloned();
        let Some(payload) = self.nullable_payload(ty) else {
            if self.is_null(v.ty) {
                return Err(f.fail("expected a value that is not `null`"));
            }
            let value = self.not_null(f, v)?;
            return self
                .convert_checked_value(f, value, ty, checked.as_ref())
                .map(Some);
        };
        if self.is_null(v.ty) {
            return Ok(Some(f.union(ty, NULL, v)));
        }
        if self.nullable_payload(v.ty).is_some() {
            let null = self.null_type();
            return self
                .match_null(
                    f,
                    v,
                    ty,
                    |_, arm| {
                        let value = arm.push(null, Operation::Null, Trace::new());
                        Ok(Some(arm.union(ty, NULL, value)))
                    },
                    |this, arm, value| {
                        let value =
                            this.convert_checked_value(arm, value, payload, checked.as_ref())?;
                        Ok(arm.union(ty, VALUE, value))
                    },
                )
                .map(Some);
        }
        let value = self.convert_checked_value(f, v, payload, checked.as_ref())?;
        Ok(Some(f.union(ty, VALUE, value)))
    }

    /// Converts the left operand of `&&` where the operator returns it, so the
    /// value is falsy. A reference is never falsy.
    pub(super) fn falsy(&mut self, f: &mut Frame, v: Value, ty: TypeId) -> Result<Value> {
        let value = self.map_optional(f, v, |this, f, v| {
            let Some(payload) = this.nullable_payload(v.ty) else {
                return Ok(v);
            };
            if !this.always_true(payload) {
                return Ok(v);
            }
            let null = this.null_type();
            this.match_null(
                f,
                v,
                null,
                |_, arm| Ok(Some(arm.push(null, Operation::Null, Trace::new()))),
                |_, arm, _| Ok(arm.push(null, Operation::Null, Trace::new())),
            )
        })?;
        self.convert_value(f, value, ty)
    }

    /// Compares two present values of which at least one can be `null`.
    pub(super) fn equal_null(
        &mut self,
        f: &mut Frame,
        a: Value,
        op: &str,
        b: Value,
    ) -> Result<Value> {
        let boolean = self.ty(TypeDef::Bool);
        let constant = |this: &mut Self, f: &mut Frame, equal: bool| {
            this.literal(
                f,
                TypeDef::Bool,
                Literal::Bool {
                    value: equal == (op == "==="),
                },
            )
        };
        if self.nullable_payload(a.ty).is_none() {
            if self.nullable_payload(b.ty).is_some() {
                return self.equal_null(f, b, op, a);
            }
            let equal = self.is_null(a.ty) && self.is_null(b.ty);
            return Ok(constant(self, f, equal));
        }
        let other = b.clone();
        self.match_null(
            f,
            a,
            boolean,
            |this, arm| {
                if this.nullable_payload(other.ty).is_some() {
                    let null = this.null_type();
                    let null = arm.push(null, Operation::Null, Trace::new());
                    return this.equal_null(arm, other, op, null).map(Some);
                }
                let equal = this.is_null(other.ty);
                Ok(Some(constant(this, arm, equal)))
            },
            |this, arm, value| this.binary(arm, value, op, b),
        )
    }
}
