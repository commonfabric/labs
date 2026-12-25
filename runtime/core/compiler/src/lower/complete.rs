//! Copies of records that stand for a type with further optional fields. Such a
//! field is absent in the copy, so each one is added only where the compiler
//! sees that the record does not have it (`types/complete.rs`).

use super::*;
use crate::types::complete::Step;

/// Says what to write if the field `name` of a record can be lost.
pub(super) fn unknown_field(name: &str) -> String {
    format!(
        "The type of this record does not name the field `{name}`. Declare the type of the value \
         with `{name}?`, or write the record in place with its fields."
    )
}

/// Says why a record with the field `name` does not fit a type without it.
pub(super) fn extra_field(name: &str) -> String {
    format!(
        "This record also has the field `{name}`, which the type expected here does not have. \
         Declare that type with `{name}?`, or write a record with only its fields."
    )
}

/// The case of a tagged union that a literal names.
pub(super) fn literal_case(cases: &[Ty], literal: &ObjectExpression) -> Option<usize> {
    literal.properties.iter().find_map(|p| {
        let ObjectPropertyKind::ObjectProperty(p) = p else {
            return None;
        };
        let Expression::StringLiteral(l) = &p.value else {
            return None;
        };
        Ty::tagged_case(cases, &p.key.static_name()?, &crate::frontend::literal(l))
    })
}

impl<'a> Lower<'a, '_> {
    /// The argument `e` of a parameter of type `declared`. `to` names the
    /// function, with its module and the place of the parameter.
    pub(super) fn argument(
        &mut self,
        f: &mut Frame,
        e: &'a Expression<'a>,
        declared: &Ty,
        to: (&str, Body<'a>, usize),
    ) -> Result<Value> {
        // A literal is a record of its own type. A function that reads the
        // fields of other cases, or selects by the tag, needs the union.
        if let Expression::ObjectExpression(literal) = e.get_inner_expression()
            && let union @ Ty::Union(_) = declared.present()
            && self.reads_cases(f, e, to)?
        {
            let ty = self.scalar(&union)?;
            if let Some(cases) = self.variants.get(&ty)
                && let Some(case) = literal_case(cases, literal)
                && self.graph.absent(&f.file, e, &cases[case].clone())?.1
            {
                return self.expected(f, e, ty);
            }
        }
        match self.completed(f, e, declared)? {
            Some(value) => Ok(value),
            None => self.expr(f, e),
        }
    }

    /// Whether a function reads a field of its parameter that the record `e`
    /// lacks, or selects a case of a tagged union by the tag of the parameter.
    fn reads_cases(
        &mut self,
        f: &Frame,
        e: &Expression<'a>,
        (file, body, index): (&str, Body<'a>, usize),
    ) -> Result<bool> {
        let param = body.params.items.get(index);
        let Some(param) = param.and_then(|p| p.pattern.get_binding_identifier()?.symbol_id.get())
        else {
            return Ok(false);
        };
        let span = e.get_inner_expression().span();
        let given = self.graph.checked(&f.file, span)?.clone();
        let Some(given) = given.fields() else {
            return Ok(false);
        };
        let source = &self.graph.sources[file];
        let span = body.span();
        for (start, access) in source.accesses.range(span.start..span.end) {
            self.graph.budget.charge(file, 1)?;
            let Expression::Identifier(id) = access.object.get_inner_expression() else {
                continue;
            };
            if source.refs.get(&id.span.start) != Some(&param) {
                continue;
            }
            if !given.contains_key(access.property.name.as_str()) {
                return Ok(true);
            }
            if let Some(sw) = source.switches.get(start)
                && self.selects_variant(file, sw)?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The value of `e` with the optional fields that only `declared` names and
    /// that the compiler sees to be absent. Gives nothing if there are none. The
    /// value keeps its own type otherwise.
    pub(super) fn completed(
        &mut self,
        f: &mut Frame,
        e: &'a Expression<'a>,
        declared: &Ty,
    ) -> Result<Option<Value>> {
        let e = e.get_inner_expression();
        let (absent, all) = self.graph.absent(&f.file, e, declared)?;
        if absent.is_empty() {
            return Ok(None);
        }
        let tuple = matches!(declared.present(), Ty::Tuple(_));
        let Ok(declared) = self.scalar(declared) else {
            return Ok(None);
        };
        if tuple {
            return match all {
                true => self.expected(f, e, declared).map(Some),
                false => Ok(None),
            };
        }
        if let Expression::Identifier(_) = e {
            let value = self.expr(f, e)?;
            let ty = self.with_absent(value.ty, declared, &absent, &mut vec![]);
            return self
                .complete(f, value, Some(e), ty, &mut vec![])
                .map_err(|error| self.locate(&f.file, e.span(), error))
                .map(Some);
        }
        let mut given = self.made(&self.graph.checked(&f.file, e.span())?.clone())?;
        if let Expression::ObjectExpression(literal) = e {
            given = self.row_fields(f, literal, given);
        }
        let ty = self.with_absent(given, declared, &absent, &mut vec![]);
        self.expected(f, e, ty).map(Some)
    }

    /// The type `given` with the fields `absent` of `declared`. `path` leads to
    /// `given` from the type that the fields start at.
    fn with_absent(
        &mut self,
        given: TypeId,
        declared: TypeId,
        absent: &[Vec<Step>],
        path: &mut Vec<Step>,
    ) -> TypeId {
        if let TypeDef::Optional { value } = self.plan.types[given.0 as usize] {
            let value = self.with_absent(value, declared, absent, path);
            return self.optional(value);
        }
        if let Some(value) = self.nullable_payload(given) {
            let value = self.with_absent(value, declared, absent, path);
            return self.nullable(value);
        }
        let declared = self.payload(declared);
        if given == declared {
            return given;
        }
        match (
            &self.plan.types[given.0 as usize],
            &self.plan.types[declared.0 as usize],
        ) {
            (&TypeDef::Array { element }, &TypeDef::Array { element: wanted }) => {
                path.push(Step::Item);
                let element = self.with_absent(element, wanted, absent, path);
                path.pop();
                self.ty(TypeDef::Array { element })
            }
            (TypeDef::Record { fields }, TypeDef::Record { fields: wanted })
                if self.plain_record(given) && self.plain_record(declared) =>
            {
                let named = |names: &[String], fields: &Map<u32, FieldType>| -> Map<_, _> {
                    let types = fields.values().cloned();
                    names.iter().cloned().zip(types).collect()
                };
                let mut fields = named(&self.names[&given], fields);
                for (name, wanted) in named(&self.names[&declared], wanted) {
                    path.push(Step::Field(name.clone()));
                    match fields.get_mut(&name) {
                        Some(field) => {
                            field.ty = self.with_absent(field.ty, wanted.ty, absent, path)
                        }
                        None if absent.contains(path) => {
                            fields.insert(name, wanted);
                        }
                        None => {}
                    }
                    path.pop();
                }
                let (names, fields): (Vec<_>, Vec<_>) = fields.into_iter().unzip();
                self.record_type(names, (0..).zip(fields).collect())
            }
            _ => given,
        }
    }

    /// The type of the value beside absence and `null`.
    fn payload(&self, ty: TypeId) -> TypeId {
        let ty = match self.plan.types[ty.0 as usize] {
            TypeDef::Optional { value } => value,
            _ => ty,
        };
        self.nullable_payload(ty).unwrap_or(ty)
    }

    /// Whether a value of the type is a record whose fields the author named.
    fn plain_record(&self, ty: TypeId) -> bool {
        let ty = self.payload(ty);
        self.names.contains_key(&ty)
            && matches!(self.plan.types[ty.0 as usize], TypeDef::Record { .. })
            && !self.is_instance(ty)
            && !self.matches.contains_key(&ty)
    }

    /// Whether `from` and `to` are types of records with different fields.
    pub(super) fn other_record(&self, from: TypeId, to: TypeId) -> bool {
        self.payload(from) != self.payload(to) && self.plain_record(from) && self.plain_record(to)
    }

    /// Copies the record `v` into the record type `ty`, which can name further
    /// optional fields. `from` gives the record, and `path` leads from its value
    /// to `v`. Without `from`, `v` must name each field of `ty`.
    pub(super) fn complete(
        &mut self,
        f: &mut Frame,
        v: Value,
        from: Option<&'a Expression<'a>>,
        ty: TypeId,
        path: &mut Vec<Step>,
    ) -> Result<Value> {
        if !self.other_record(v.ty, ty) {
            return self.convert_value(f, v, ty);
        }
        let optional = match self.plan.types[ty.0 as usize] {
            TypeDef::Optional { value } => Some(value),
            _ => None,
        };
        if let TypeDef::Optional { .. } = self.plan.types[v.ty.0 as usize] {
            let Some(value) = optional else {
                let v = self.present(f, v)?;
                return self.complete(f, v, from, ty, path);
            };
            return self.map_optional(f, v, |this, arm, v| {
                this.complete(arm, v, from, value, path)
            });
        }
        if let Some(value) = optional.or_else(|| {
            let null = self.nullable_payload(v.ty).is_some();
            self.nullable_payload(ty).filter(|_| !null)
        }) {
            let v = self.complete(f, v, from, value, path)?;
            return self.convert_value(f, v, ty);
        }
        if self.nullable_payload(v.ty).is_some() {
            let Some(value) = self.nullable_payload(ty) else {
                let v = self.not_null(f, v)?;
                return self.complete(f, v, from, ty, path);
            };
            let null = self.null_type();
            return self.match_null(
                f,
                v,
                ty,
                |this, arm| {
                    let v = arm.push(null, Operation::Null, Trace::new());
                    this.convert_value(arm, v, ty).map(Some)
                },
                |this, arm, v| {
                    let v = this.complete(arm, v, from, value, path)?;
                    this.convert_value(arm, v, ty)
                },
            );
        }
        let (held, wanted) = (self.names[&v.ty].clone(), self.names[&ty].clone());
        self.graph
            .budget
            .charge(&f.file, wanted.len() * (64 + held.len()))?;
        if let Some(name) = held.iter().find(|name| !wanted.contains(name)) {
            return Err(f.fail(&extra_field(name)));
        }
        let TypeDef::Record { fields } = self.plan.types[ty.0 as usize].clone() else {
            return Err(f.fail("expected a record"));
        };
        let mut values = vec![];
        for (index, name) in (0..).zip(&wanted) {
            let want = self.read_type(&fields[&index]);
            path.push(Step::Field(name.clone()));
            if held.contains(name) {
                let value = self.member(f, v.clone(), name, Span::default())?;
                values.push((index, self.complete(f, value, from, want, path)?));
            } else if !matches!(self.plan.types[want.0 as usize], TypeDef::Optional { .. })
                || !self.sees(f, from, path)?
            {
                return Err(f.fail(&unknown_field(name)));
            }
            path.pop();
        }
        if from.is_some() && !self.sees(f, from, path)? {
            return Err(f.fail(&format!(
                "Incompatible values. Expected `{}`, but received `{}`.",
                self.type_name(ty),
                self.type_name(v.ty)
            )));
        }
        // What decided that `v` exists also decides that its copy does, which
        // can have no field of `v`.
        let mut record = self.record_of(f, ty, values)?;
        record.trace.extend(v.trace);
        Ok(record)
    }

    /// The value of a parameter of type `ty` with the default `default`, which
    /// stands for an absent `value`.
    pub(super) fn with_default(
        &mut self,
        f: &mut Frame,
        mut value: Value,
        default: &'a Expression<'a>,
        ty: TypeId,
        span: Span,
    ) -> Result<Value> {
        if let TypeDef::Optional { .. } = self.plan.types[value.ty.0 as usize]
            && self.other_record(value.ty, ty)
        {
            let ty = self.optional(ty);
            value = self
                .complete(f, value, None, ty, &mut vec![])
                .map_err(|error| self.locate(&f.file, span, error))?;
        }
        self.value_or(f, value, (ty, None), span, |this, inner| {
            this.expected(inner, default, ty)
        })
    }

    /// Says what to write if one of two different records lacks a field of the
    /// other.
    pub(super) fn lacks_field(&self, a: TypeId, b: TypeId) -> String {
        if !self.other_record(a, b) {
            return String::new();
        }
        let (a, b) = (&self.names[&self.payload(a)], &self.names[&self.payload(b)]);
        let only = |a: &Vec<String>, b: &Vec<String>| a.iter().find(|n| !b.contains(n)).cloned();
        only(a, b)
            .or_else(|| only(b, a))
            .map(|name| format!(" {}", unknown_field(&name)))
            .unwrap_or_default()
    }

    fn sees(&mut self, f: &Frame, from: Option<&Expression<'a>>, path: &[Step]) -> Result<bool> {
        match from {
            Some(e) => self.graph.sees(&f.file, e, path),
            None => Ok(false),
        }
    }
}
