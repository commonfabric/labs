//! Lowers `JSON.parse`, `decode` and `JSON.stringify` with the shape of the
//! declared type. Plan types omit the field names and literal values that JSON needs.

use super::*;

impl<'a> Lower<'a, '_> {
    pub(super) fn json(
        &mut self,
        f: &mut Frame,
        call: &'a CallExpression<'a>,
        argument: &'a Expression<'a>,
        parse: bool,
    ) -> Result<Value> {
        let string = self.ty(TypeDef::String);
        let span = if parse { call.span } else { argument.span() };
        let declared = self.graph.checked(&f.file, span)?.clone();
        let (shape, ty) = self.json_shape(f, &declared)?;
        let (op, operand, result) = if parse {
            (LibraryOpId::JSON_PARSE, string, ty)
        } else {
            (LibraryOpId::JSON_STRINGIFY, ty, string)
        };
        // The text has only the fields that the type names. No other code reads
        // this copy of a value that already exists.
        let unread = !parse
            && matches!(
                argument.get_inner_expression(),
                Expression::Identifier(_) | Expression::StaticMemberExpression(_)
            );
        let outer = std::mem::replace(&mut self.unread, unread);
        let value = self.expected(f, argument, operand);
        self.unread = outer;
        let value = value?;
        let result = f.push(
            result,
            Operation::Library {
                op,
                arguments: vec![value.id],
                regex: Some(shape),
            },
            value.trace,
        );
        Ok(self.fresh_array(f, result))
    }

    /// Lowers a call of `decode`, whose result the checker gives as a union of
    /// the records `{ status, value }` and `{ reason, status }`.
    pub(super) fn decode(
        &mut self,
        f: &mut Frame,
        call: &'a CallExpression<'a>,
        argument: &'a Expression<'a>,
    ) -> Result<Value> {
        let declared = self.graph.checked(&f.file, call.span)?.clone();
        let value = match &declared {
            Ty::Union(cases) => cases[0].fields().and_then(|fields| fields.get("value")),
            _ => None,
        };
        let value = value.ok_or_else(|| f.fail("expected the result of decode"))?;
        let (shape, _) = self.json_shape(f, &value.ty)?;
        let ty = self.scalar(&declared)?;
        let unknown = self.ty(TypeDef::Opaque);
        let item = self.expected(f, argument, unknown)?;
        Ok(f.push(
            ty,
            Operation::Library {
                op: LibraryOpId::JSON_DECODE,
                arguments: vec![item.id],
                regex: Some(shape),
            },
            item.trace,
        ))
    }

    fn json_shape(&mut self, f: &Frame, t: &Ty) -> Result<(ConstantId, TypeId)> {
        self.graph.budget.charge(&f.file, 64)?;
        let (ty, shape) = match t {
            // A row type declares a plain record here. Its columns keep their
            // names, and the value has no identity until a list creates it.
            Ty::Record(fields) | Ty::Row(_, fields) => {
                let mut names = vec![];
                let mut slots = Map::new();
                let mut shapes = vec![];
                for (name, field) in fields.iter() {
                    let (optional, declared) = match &field.ty {
                        Ty::Undefined => continue,
                        Ty::Optional(t) => (true, t.as_ref()),
                        t => (false, t),
                    };
                    let (shape, ty) = self.json_shape(f, declared)?;
                    slots.insert(
                        names.len() as u32,
                        FieldType {
                            optional,
                            ..field_type(ty)
                        },
                    );
                    shapes.push(JsonField {
                        name: name.as_str().into(),
                        shape,
                    });
                    names.push(name.clone());
                }
                (
                    self.record_type(names, slots),
                    JsonShape::Record { fields: shapes },
                )
            }
            Ty::Array(t, _) => {
                let (element, ty) = self.json_shape(f, t)?;
                let ty = self.ty(TypeDef::Array { element: ty });
                (ty, JsonShape::Array { element })
            }
            Ty::Null => (self.null_type(), JsonShape::Scalar),
            Ty::Nullable(t) => {
                let (value, ty) = self.json_shape(f, t)?;
                (self.nullable(ty), JsonShape::Nullable { value })
            }
            Ty::Optional(t) => {
                let (value, ty) = self.json_shape(f, t)?;
                (self.optional(ty), JsonShape::Optional { value })
            }
            Ty::Tuple(items) => {
                let (elements, types) = self.json_shapes(f, items)?;
                (self.layout(&types), JsonShape::Tuple { elements })
            }
            Ty::Union(items) if items.iter().all(|t| matches!(t, Ty::Record(_))) => {
                let ty = self.scalar(t)?;
                // The plan type can list the cases in another order.
                let mut items = items.to_vec();
                if let Some(order) = self.variants.get(&ty) {
                    items.sort_by_key(|item| order.iter().position(|case| *case == item.undated()));
                }
                let (cases, types) = self.json_shapes(f, &items)?;
                let TypeDef::Union { cases: expected } = &self.plan.types[ty.0 as usize] else {
                    return Err(f.fail("expected a tagged union"));
                };
                if !types.iter().eq(expected.values()) {
                    return Err(f.fail(
                        "JSON cannot hold a row inside a tagged union. Declare the row's fields as a type",
                    ));
                }
                let tag = items[0].fields().and_then(|fields| {
                    fields.iter().find_map(|(name, field)| {
                        let Ty::Literal(value) = &field.ty else {
                            return None;
                        };
                        Ty::tagged_case(&items, name, value).map(|_| name.as_str().into())
                    })
                });
                let tag = tag.ok_or_else(|| f.fail("expected a tagged union"))?;
                (ty, JsonShape::Tagged { tag, cases })
            }
            Ty::Union(_) if !t.printable() => {
                return Err(f.fail(
                    "JSON reads a union of scalars, or a union of records that a field with a string literal type tells apart. Declare each record with `type`, because an `interface` declares a row",
                ));
            }
            Ty::Union(items) if !items.iter().all(|t| matches!(t, Ty::Literal(_))) => {
                // Literals of one primitive share a case of the plan type.
                let mut cases: Vec<(TypeId, Option<Vec<Literal>>)> = vec![];
                for item in items.iter() {
                    let ty = self.scalar(item)?;
                    let index = match cases.iter().position(|(case, _)| *case == ty) {
                        Some(index) => index,
                        None => {
                            cases.push((ty, Some(vec![])));
                            cases.len() - 1
                        }
                    };
                    let values = &mut cases[index].1;
                    match (literal(item), &mut *values) {
                        (Some(value), Some(values)) => values.push(value),
                        _ => *values = None,
                    }
                }
                let mut shapes = cases.into_iter().map(|(ty, values)| {
                    let shape =
                        values.map_or(JsonShape::Scalar, |values| JsonShape::Literals { values });
                    (ty, shape)
                });
                if shapes.len() == 1 {
                    shapes.next().unwrap()
                } else {
                    let cases = shapes
                        .map(|(ty, shape)| self.intern_constant(Constant::Json { ty, shape }))
                        .collect();
                    (self.scalar(t)?, JsonShape::Union { cases })
                }
            }
            _ => {
                let shape = literal(t).map_or(JsonShape::Scalar, |value| JsonShape::Literals {
                    values: vec![value],
                });
                (self.scalar(t)?, shape)
            }
        };
        Ok((self.intern_constant(Constant::Json { ty, shape }), ty))
    }

    fn json_shapes(&mut self, f: &Frame, items: &[Ty]) -> Result<(Vec<ConstantId>, Vec<TypeId>)> {
        let mut shapes = vec![];
        let mut types = vec![];
        for item in items {
            let (shape, ty) = self.json_shape(f, item)?;
            shapes.push(shape);
            types.push(ty);
        }
        Ok((shapes, types))
    }
}

/// Returns the one value of a literal type.
fn literal(t: &Ty) -> Option<Literal> {
    Some(match t {
        Ty::Literal(value) => Literal::String {
            value: value.clone(),
        },
        Ty::Numeric(value) => Literal::Number {
            value: Number::new(value.parse().ok()?),
        },
        Ty::Boolean(value) => Literal::Bool { value: *value },
        _ => return None,
    })
}
