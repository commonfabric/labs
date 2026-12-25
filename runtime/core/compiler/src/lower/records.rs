//! `Object.keys`, `Object.values`, `Object.entries` and `Object.assign`.

use super::*;

/// The state or the stored row that `Object.assign` writes to.
enum Target {
    State,
    Row(RelationId, Value),
}

/// One field of a patch, or one entry of a patch that is written as a literal.
struct Change {
    name: String,
    value: Value,
    /// The type of the value where it is present. An absent value changes
    /// nothing. A literal has none, because it assigns each of its entries.
    checked: Option<Ty>,
    span: Span,
}

impl<'a> Lower<'a, '_> {
    /// Lowers `Object.keys`, `Object.values` and `Object.entries` of a record.
    /// The order is that of `JSON.stringify`. The type of a record names its
    /// fields, and an absent field is left out. The list depends on the read of
    /// the record even if no field is optional, because the call evaluates its
    /// argument.
    pub(super) fn record_fields(
        &mut self,
        f: &mut Frame,
        argument: &'a Expression<'a>,
        method: &str,
        ty: TypeId,
    ) -> Result<Value> {
        let checked = self.graph.checked(&f.file, argument.span())?.clone();
        let record = self.expr(f, argument)?;
        // An interface is the type of a stored row and of a local record.
        let local = matches!(checked, Ty::Record(_) | Ty::Row(..))
            && !self.is_row(&record)
            && matches!(
                self.plan.types[record.ty.0 as usize],
                TypeDef::Record { .. }
            );
        let Some(fields) = checked.fields().filter(|_| local) else {
            return Err(self.plan_error(
                &f.file,
                argument.span(),
                format!(
                    "`Object.{method}` lists the fields of a record. Copy the fields of a row \
                     into one"
                ),
            ));
        };
        let TypeDef::Array { .. } = self.plan.types[ty.0 as usize] else {
            return Err(f.fail("expected a list of fields"));
        };
        self.graph.budget.charge(&f.file, 64 * fields.len())?;
        let index = |name: &str| {
            let index = name.parse::<u32>().ok().filter(|i| i.to_string() == name);
            index.unwrap_or(u32::MAX)
        };
        let mut names: Vec<_> = fields
            .iter()
            .filter(|(_, field)| !matches!(field.ty, Ty::Undefined))
            .collect();
        names.sort_by_key(|(name, _)| index(name));
        let empty = Operation::ArrayNew { elements: vec![] };
        let mut list = f.push(ty, empty, record.trace.clone());
        for (name, field) in names {
            // The type of the field after the test that it is there.
            let checked = field.ty.without_absence();
            let optional = matches!(field.ty, Ty::Optional(_));
            if !optional && method == "keys" {
                let trace = self.record_field(f, &list, (method, name), None, &checked)?;
                list.trace.extend(trace);
                continue;
            }
            let value = self.member(f, record.clone(), name, argument.span())?;
            let part = |value| (method != "keys").then_some(value);
            let TypeDef::Optional { value: present } = self.plan.types[value.ty.0 as usize] else {
                let trace = self.record_field(f, &list, (method, name), part(value), &checked)?;
                list.trace.extend(trace);
                continue;
            };
            let test = Operation::OptionalIsSome { value: value.id };
            let test = f.push(self.ty(TypeDef::Bool), test, value.trace.clone());
            let mut yes = self.branch_frame(f, 0)?;
            let get = Operation::OptionalGet { value: value.id };
            let value = yes
                .push(present, get, value.trace)
                .with_allocations(value.allocations);
            self.record_field(&mut yes, &list, (method, name), part(value), &checked)?;
            let no = self.branch_frame(f, 1)?;
            f.merge_bindings(&yes, self.graph.budget)?;
            f.effect(Operation::If {
                condition: test.id,
                yes: Box::new(yes.into_arm()),
                no: Box::new(no.into_arm()),
            });
            if !f.pure {
                f.branch.extend(test.trace.iter().cloned());
            }
            list.trace.extend(test.trace);
        }
        Ok(list)
    }

    /// Appends one field of a record to `list`, which holds names, values or
    /// pairs of both. The names come without a `value`.
    fn record_field(
        &mut self,
        f: &mut Frame,
        list: &Value,
        (method, name): (&str, &str),
        value: Option<Value>,
        checked: &Ty,
    ) -> Result<Trace> {
        let TypeDef::Array { element } = self.plan.types[list.ty.0 as usize] else {
            return Err(f.fail("expected a list of fields"));
        };
        let pair = match &self.plan.types[element.0 as usize] {
            TypeDef::Record { fields } if method == "entries" => Some(fields[&1].ty),
            _ => None,
        };
        let key = |this: &mut Self, f: &mut Frame| {
            let value = Literal::String { value: name.into() };
            let mut key = this.literal(f, TypeDef::String, value);
            key.trace.extend(list.trace.iter().cloned());
            key
        };
        let item = match (value, pair) {
            (None, _) => key(self, f),
            (Some(value), None) => self.convert_checked_value(f, value, element, Some(checked))?,
            (Some(value), Some(want)) => {
                let key = key(self, f);
                let value = self.convert_checked_value(f, value, want, Some(checked))?;
                self.value_record(f, element, &[key, value])
            }
        };
        Ok(self.append(f, list, item))
    }

    /// Lowers `Object.assign(target, patch)`. It evaluates the whole patch
    /// before it writes the first field.
    pub(super) fn assign_fields(&mut self, f: &mut Frame, c: &'a CallExpression<'a>) -> Result<()> {
        let [target, patch] = &c.arguments[..] else {
            return Err(f.fail("expected a record and a patch"));
        };
        let (target, patch) = (target.to_expression(), patch.to_expression());
        let target = if matches!(self.binding(f, target), Some(Binding::State)) {
            Target::State
        } else {
            self.use_row(f, target, c.span)?;
            let row = self.expr(f, target)?;
            if !self.is_row(&row) {
                return Err(self.plan_error(
                    &f.file,
                    target.span(),
                    "`Object.assign` changes the state or a stored row. For a record, write a new \
                     one, as in `{ ...record, ...patch }`",
                ));
            }
            let row = self.present(f, row)?;
            let (relation, row) = self.resolve_row(f, row)?;
            Target::Row(relation, row)
        };
        let mut changes = vec![];
        if let Expression::ObjectExpression(o) = patch.get_inner_expression() {
            for p in &o.properties {
                match p {
                    ObjectPropertyKind::SpreadProperty(spread) => {
                        self.patch(f, &spread.argument, &mut changes)?;
                    }
                    ObjectPropertyKind::ObjectProperty(p) => {
                        let name = p
                            .key
                            .static_name()
                            .ok_or_else(|| f.fail("expected a named property"))?
                            .to_string();
                        let ty = self.target_type(f, &target, (&name, p.span))?;
                        let value = self.expected(f, &p.value, ty)?;
                        changes.push(Change {
                            name,
                            value,
                            checked: None,
                            span: p.span,
                        });
                    }
                }
            }
        } else {
            self.patch(f, patch, &mut changes)?;
        }
        for mut change in changes {
            f.refresh(&mut change.value);
            let optional = match self.plan.types[change.value.ty.0 as usize] {
                TypeDef::Optional { value } if change.checked.is_some() => Some(value),
                _ => None,
            };
            let Some(present) = optional else {
                self.assign_field(f, &target, change)?;
                continue;
            };
            let test = Operation::OptionalIsSome {
                value: change.value.id,
            };
            let test = f.push(self.ty(TypeDef::Bool), test, change.value.trace.clone());
            let mut change = Some(change);
            self.arms(f, test, |this, inner, arm| {
                let Some(mut change) = change.take_if(|_| arm == 0) else {
                    return Ok(());
                };
                let value = change.value;
                let get = Operation::OptionalGet { value: value.id };
                change.value = inner
                    .push(present, get, value.trace)
                    .with_allocations(value.allocations);
                this.assign_field(inner, &target, change)
            })?;
        }
        Ok(())
    }

    /// Lowers `Object.assign({ ... }, patch)`, which gives a new record.
    pub(super) fn assigned(
        &mut self,
        f: &mut Frame,
        c: &'a CallExpression<'a>,
        ty: TypeId,
    ) -> Result<Value> {
        let mut fields = vec![];
        for argument in &c.arguments {
            let argument = argument.to_expression();
            let source = self.expr(f, argument)?;
            if self.is_row(&source) {
                self.use_row(f, argument, c.span)?;
            }
            let checked = self.graph.checked(&f.file, argument.span())?.clone();
            let given = checked
                .fields()
                .ok_or_else(|| f.fail("expected a record"))?;
            let hidden = self.hidden_fields(source.ty, given);
            self.spread(f, &mut fields, (&source, given, &hidden), ty, c.span)?;
            self.copies(f, source.ty, ty, |_| true)
                .map_err(|error| self.locate(&f.file, c.span, error))?;
        }
        self.record_of(f, ty, fields)
    }

    /// Reads the fields of a patch that is not written as a literal.
    fn patch(
        &mut self,
        f: &mut Frame,
        patch: &'a Expression<'a>,
        changes: &mut Vec<Change>,
    ) -> Result<()> {
        let span = patch.span();
        self.use_row(f, patch, span)?;
        let source = self.expr(f, patch)?;
        let checked = self.graph.checked(&f.file, span)?.clone();
        let given: &Fields = checked
            .fields()
            .ok_or_else(|| f.fail("expected a record as a patch"))?;
        self.graph.budget.charge(&f.file, 64 * given.len())?;
        for (name, field) in given {
            if matches!(field.ty, Ty::Undefined) {
                continue;
            }
            changes.push(Change {
                name: name.clone(),
                value: self.member(f, source.clone(), name, span)?,
                checked: Some(field.ty.without_absence()),
                span,
            });
        }
        Ok(())
    }

    /// The type of the field `name` of the target.
    fn target_type(
        &mut self,
        f: &Frame,
        target: &Target,
        (name, span): (&str, Span),
    ) -> Result<TypeId> {
        if let Target::Row(relation, _) = target {
            return Ok(self.row_field(f, Columns::Stored(*relation), name, span)?.1);
        }
        let slot = self.state.get(name);
        let (relation, field) = slot
            .and_then(|slot| Some((slot.relation, slot.field?)))
            .ok_or_else(|| f.fail("`Object.assign` cannot change a list of the state"))?;
        let ty = self.plan.relations[&relation].fields[&field].ty.clone();
        Ok(self.read_type(&ty))
    }

    fn assign_field(&mut self, f: &mut Frame, target: &Target, change: Change) -> Result<()> {
        let Change {
            name,
            value,
            checked,
            span,
        } = change;
        let ty = self.target_type(f, target, (&name, span))?;
        let value = self
            .convert_checked_value(f, value, ty, checked.as_ref())
            .map_err(|error| self.locate(&f.file, span, error))?;
        let Target::Row(relation, row) = target else {
            return self.write(f, &name, span, value);
        };
        let (field, ..) = self.row_field(f, Columns::Stored(*relation), &name, span)?;
        self.set_column(f, (*relation, row), FieldId(field), (&name, span), value)
    }
}
