//! Lowers typed projections and constructors. A record keeps its field names
//! until all accesses have been translated to positional slots.
use super::*;
use commonfabric_core_oplib::profile::BootstrapLibraryOp as Op;
use function::{Allocations, Projection, UNREACHABLE};
use std::rc::Rc;

/// Says why a record with the field `name` does not fit a type without it.
fn extra_field(name: &str) -> String {
    format!(
        "This record also has the field `{name}`, which the type expected here does not have. \
         Declare that type with `{name}?`, or write a record with only its fields."
    )
}

/// Says why a type that names only the fields `held` cannot be read as one that
/// has the field `name`.
fn lost_field(name: &str, held: &[String]) -> String {
    let mut fields: Vec<_> = held.iter().take(4).map(|f| format!("`{f}`")).collect();
    if held.len() > 4 {
        fields.push("…".into());
    }
    let fields = match fields.is_empty() {
        true => "no fields".into(),
        false => format!("only {}", fields.join(", ")),
    };
    format!(
        "A record with the field `{name}` is copied into a type with {fields}. JavaScript keeps \
         `{name}`, and the copy here leaves it out. Declare that type with `{name}?`."
    )
}

impl<'a> Lower<'a, '_> {
    /// Records readiness only on the edge proved by the input's own guard.
    pub(super) fn narrow_wish(
        &self,
        f: &mut Frame,
        test: &'a Expression<'a>,
        yes: bool,
    ) -> Result<()> {
        match test.get_inner_expression() {
            Expression::UnaryExpression(u) if u.operator.as_str() == "!" => {
                self.narrow_wish(f, &u.argument, !yes)?
            }
            Expression::LogicalExpression(l)
                if (yes && l.operator.as_str() == "&&")
                    || (!yes && l.operator.as_str() == "||") =>
            {
                self.narrow_wish(f, &l.left, yes)?;
                self.narrow_wish(f, &l.right, yes)?;
            }
            Expression::CallExpression(c) => {
                let guard = if yes { "isReady" } else { "isUnavailable" };
                if let Ty::Author(name) = self.graph.operation(&f.file, c)?
                    && name == guard
                    && let Some(arg) = c.arguments.first().and_then(Argument::as_expression)
                    && let Some(Binding::Field(field)) = self.binding(f, arg)
                    && let Some(slot) = self.state.get(&field)
                {
                    f.ready.insert(slot.input);
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub(super) fn wish_guard(
        &mut self,
        f: &mut Frame,
        value: ValueId,
        name: &str,
    ) -> Result<Value> {
        let boolean = self.ty(TypeDef::Bool);
        let reason_is = |f: &mut Frame, reason| {
            f.push(boolean, Operation::ReasonIs { value, reason }, Trace::new())
        };
        if name == "isSyncing" {
            return Ok(reason_is(f, UnavailableReason::Syncing));
        }
        let mut missing = reason_is(f, UnavailableReason::Refused);
        if name == "isRefused" {
            return Ok(missing);
        }
        // Exactly one reason can match, so inequality combines disjoint tests.
        for reason in [
            UnavailableReason::Pending,
            UnavailableReason::Syncing,
            UnavailableReason::Error,
            UnavailableReason::Obsolete,
        ] {
            let other = reason_is(f, reason);
            missing = self.binary(f, missing, "!==", other)?;
        }
        Ok(if name == "isReady" {
            f.push(boolean, Operation::Not { value: missing.id }, missing.trace)
        } else {
            missing
        })
    }

    pub(super) fn record_type(
        &mut self,
        names: Vec<String>,
        fields: Map<u32, FieldType>,
    ) -> TypeId {
        let def = TypeDef::Record { fields };
        for (id, ns) in &self.names {
            if !self.member_records.contains(id)
                && ns == &names
                && self.plan.types[id.0 as usize] == def
            {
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
            "expected a stored row, and this is a copy of one. A field holds the row itself if \
             its type is an `interface` that only one list uses",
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

    /// Bounds expansion of shared types in diagnostics. A stored row reference
    /// ends at its declared name, including when a field refers to its own row.
    pub(super) fn type_name(&self, ty: TypeId) -> String {
        self.describe_type(ty, &mut 128)
    }

    fn describe_type(&self, ty: TypeId, remaining: &mut usize) -> String {
        if *remaining == 0 {
            return "…".into();
        }
        *remaining -= 1;
        let Some(def) = self.plan.types.get(ty.0 as usize) else {
            return "unknown".into();
        };
        let mut nested = |id| self.describe_type(id, remaining);
        match def {
            TypeDef::Unit => "undefined".into(),
            TypeDef::Bool => "boolean".into(),
            TypeDef::Number => "number".into(),
            TypeDef::Int => "bigint".into(),
            TypeDef::String => "string".into(),
            TypeDef::Decimal { .. } => "Decimal".into(),
            TypeDef::Bytes => "Uint8Array".into(),
            TypeDef::Principal => "Principal".into(),
            TypeDef::Time => "Time".into(),
            TypeDef::Date => "Date".into(),
            TypeDef::Null => "null".into(),
            TypeDef::Opaque => "unknown".into(),
            TypeDef::Blob => "BlobRef".into(),
            TypeDef::Vector { .. } => "Vector".into(),
            TypeDef::UnavailableReason => "UnavailableReason".into(),
            TypeDef::Signature { .. } => "Function".into(),
            TypeDef::Available { value } => format!("Available<{}>", nested(*value)),
            TypeDef::Set { element } => format!("Set<{}>", nested(*element)),
            TypeDef::Map { key, value } => format!("Map<{}, {}>", nested(*key), nested(*value)),
            TypeDef::Optional { value } => format!("{} | undefined", nested(*value)),
            TypeDef::Array { element } => {
                let item = nested(*element);
                match self.plan.types.get(element.0 as usize) {
                    Some(
                        TypeDef::Union { .. } | TypeDef::Enum { .. } | TypeDef::Optional { .. },
                    ) => {
                        format!("({item})[]")
                    }
                    _ => format!("{item}[]"),
                }
            }
            TypeDef::Enum { cases } => cases
                .values()
                .map(crate::types::literal_shape)
                .collect::<Vec<_>>()
                .join(" | "),
            TypeDef::Union { cases } => cases
                .values()
                .map(|id| nested(*id))
                .collect::<Vec<_>>()
                .join(" | "),
            TypeDef::Record { fields } => {
                let names = self.names.get(&ty);
                let parts = fields
                    .iter()
                    .map(|(&index, field)| {
                        let value = nested(field.ty);
                        match names.and_then(|ns| ns.get(index as usize)) {
                            Some(name) => {
                                let optional = if field.optional { "?" } else { "" };
                                format!("{name}{optional}: {value}")
                            }
                            None => value,
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                if names.is_some() {
                    format!("{{ {parts} }}")
                } else {
                    format!("[{parts}]")
                }
            }
            TypeDef::Row { .. } => {
                use crate::ast_lib::AstKind;
                self.row_types
                    .iter()
                    .find_map(|((file, id), (row, _))| {
                        if *row != ty {
                            return None;
                        }
                        match self.graph.sources[file.as_str()].decls.get(id)? {
                            AstKind::TSInterfaceDeclaration(d) => Some(d.id.name.to_string()),
                            AstKind::TSTypeAliasDeclaration(d) => Some(d.id.name.to_string()),
                            _ => None,
                        }
                    })
                    .unwrap_or_else(|| "Row".into())
            }
            TypeDef::Reference { kind } => match kind {
                RefKind::RowRef { row_type } => nested(*row_type),
                RefKind::Collection { row_type } => format!("Collection<{}>", nested(*row_type)),
                RefKind::FieldRef { .. } => "FieldRef".into(),
                RefKind::Writable { .. } => "Writable".into(),
                RefKind::Output { .. } => "Output".into(),
                RefKind::Query { .. } => "Query".into(),
                RefKind::Members { .. } => "Members".into(),
                RefKind::PerRowRef { .. } => "PerRowRef".into(),
                RefKind::PatternRef { .. } => "PatternRef".into(),
                RefKind::Verb { .. } => "Verb".into(),
                RefKind::Instance { .. } => "InstanceRef".into(),
            },
        }
    }

    pub(super) fn cast_value(
        &mut self,
        f: &mut Frame,
        v: Value,
        ty: TypeId,
        span: Span,
    ) -> Result<Value> {
        self.convert_value(f, v, ty)
            .map_err(|error| self.locate(&f.file, span, error))
    }

    pub(super) fn convert_value(&mut self, f: &mut Frame, v: Value, ty: TypeId) -> Result<Value> {
        self.convert_checked_value(f, v, ty, None)
    }

    /// A singleton string type shares its plan representation with any string.
    /// The checked field type supplies the cases allowed at an enum column.
    pub(super) fn convert_checked_value(
        &mut self,
        f: &mut Frame,
        v: Value,
        ty: TypeId,
        checked: Option<&Ty>,
    ) -> Result<Value> {
        if matches!(
            self.plan.types[ty.0 as usize],
            TypeDef::Reference {
                kind: RefKind::Instance { .. }
            }
        ) && self.is_instance(v.ty)
            && v.ty != ty
            && matches!(self.plan.types[v.ty.0 as usize], TypeDef::Record { .. })
        {
            let (member, _) = self.instance(f, v)?;
            return self.convert_value(f, member, ty);
        }
        if ty == v.ty {
            return Ok(v);
        }
        if let Some(checked) = checked
            && let Some(narrowed) = self.narrowed_union(f, &v, ty, checked)?
        {
            return Ok(narrowed);
        }
        if let Some(value) = self.convert_null(f, &v, ty, checked)? {
            return Ok(value);
        }
        if let TypeDef::Union { cases } = &self.plan.types[ty.0 as usize]
            && !self.variants.contains_key(&ty)
        {
            if let Some((&tag, _)) = cases.iter().find(|(_, payload)| **payload == v.ty) {
                return Ok(f.union(ty, tag, v));
            }
            // A guard can show that an optional field has one of the cases.
            if let TypeDef::Optional { value } = self.plan.types[v.ty.0 as usize]
                && (cases.values().any(|&payload| payload == value)
                    || match self.plan.types[value.0 as usize] {
                        TypeDef::Enum { .. } => true,
                        TypeDef::Union { .. } => !self.variants.contains_key(&value),
                        _ => false,
                    })
            {
                let present = self.present(f, v)?;
                return self.convert_value(f, present, ty);
            }
            if matches!(
                self.plan.types[v.ty.0 as usize],
                TypeDef::Union { .. } | TypeDef::Enum { .. }
            ) {
                return self.convert_scalar_cases(f, v, ty);
            }
        }
        let payload = match self.plan.types[ty.0 as usize] {
            TypeDef::Optional { value } => value,
            _ => ty,
        };
        let source = match self.plan.types[v.ty.0 as usize] {
            TypeDef::Optional { value } => value,
            _ => v.ty,
        };
        // A guard can restrict a source enum to fewer cases than its plan type.
        if source != payload
            && matches!(
                self.plan.types[source.0 as usize],
                TypeDef::String | TypeDef::Enum { .. }
            )
            && matches!(self.plan.types[payload.0 as usize], TypeDef::Enum { .. })
            && let Some(checked) = checked
        {
            let checked = match checked {
                Ty::Optional(inner) => inner.as_ref(),
                other => other,
            };
            let converted = self.map_optional(f, v, |this, arm, value| {
                this.enum_initializer(arm, value, payload, checked)
            })?;
            return self.convert_value(f, converted, ty);
        }
        if source != payload
            && matches!(self.plan.types[source.0 as usize], TypeDef::Enum { .. })
            && matches!(
                self.plan.types[payload.0 as usize],
                TypeDef::String | TypeDef::Enum { .. }
            )
        {
            if payload == ty {
                let present = self.present(f, v)?;
                return self.convert_scalar_cases(f, present, ty);
            }
            let converted = self.map_optional(f, v, |this, arm, value| {
                this.convert_scalar_cases(arm, value, payload)
            })?;
            return self.convert_value(f, converted, ty);
        }
        // One scalar case, or a union of fewer cases, becomes the union first and
        // then the optional value.
        if payload != ty
            && source != payload
            && matches!(self.plan.types[payload.0 as usize], TypeDef::Union { .. })
            && !self.variants.contains_key(&payload)
        {
            let converted = self.map_optional(f, v, |this, arm, value| {
                this.convert_value(arm, value, payload)
            })?;
            return self.convert_value(f, converted, ty);
        }
        if let TypeDef::Optional { value } = self.plan.types[ty.0 as usize]
            && value == v.ty
        {
            return Ok(f
                .push(ty, Operation::OptionalSome { value: v.id }, v.trace)
                .with_allocations(v.allocations));
        }
        if let TypeDef::Optional { value } = self.plan.types[v.ty.0 as usize]
            && value == ty
        {
            return self.present(f, v);
        }
        if source != payload && matches!(self.plan.types[source.0 as usize], TypeDef::Record { .. })
        {
            if payload != ty {
                let checked = checked.map(Ty::without_absence);
                let converted = self.map_optional(f, v, |this, arm, value| {
                    this.convert_checked_value(arm, value, payload, checked.as_ref())
                })?;
                return self.convert_value(f, converted, ty);
            }
            if source != v.ty {
                let present = self.present(f, v)?;
                return self.convert_checked_value(f, present, ty, checked);
            }
            if let Some(value) = self.convert_record(f, &v, ty, checked)? {
                return Ok(value);
            }
        }
        Err(f.fail(&format!(
            "Incompatible values. Expected `{}`, but received `{}`.",
            self.type_name(ty),
            self.type_name(v.ty)
        )))
    }

    /// Copies the record `v` into the record or the tagged union `ty`. Such a
    /// value can lack optional fields of `ty`, and its fields can have narrower
    /// types. Gives nothing if it lacks a field that `ty` needs, and refuses a
    /// field that `ty` lacks. JavaScript keeps such a field, and later code can
    /// read it.
    fn convert_record(
        &mut self,
        f: &mut Frame,
        v: &Value,
        ty: TypeId,
        checked: Option<&Ty>,
    ) -> Result<Option<Value>> {
        if self.variants.contains_key(&ty) {
            let Some((tag, case)) = self.tagged_case(ty, checked) else {
                return Ok(None);
            };
            let value = self.convert_checked_value(f, v.clone(), case, checked)?;
            return Ok(Some(f.union(ty, tag, value)));
        }
        let TypeDef::Record { fields } = self.plan.types[ty.0 as usize].clone() else {
            return Ok(None);
        };
        if self.built_in(ty) || self.built_in(v.ty) {
            return Ok(None);
        }
        let (wanted, held) = match (self.names.get(&ty), self.names.get(&v.ty)) {
            (Some(wanted), Some(held)) => (wanted.clone(), held.clone()),
            (None, None) => return self.convert_tuple(f, v, ty, checked),
            _ => return Ok(None),
        };
        self.graph
            .budget
            .charge(&f.file, wanted.len() * (64 + held.len()))?;
        let given = checked.and_then(Ty::fields).cloned();
        for name in held.iter().filter(|name| !wanted.contains(name)) {
            // The author's type for `v` does not say that it has the field.
            if given.as_ref().is_none_or(|given| given.contains_key(name)) {
                return Err(f.fail(&extra_field(name)));
            }
            self.lose(f, ty, name)?;
        }
        let mut values = vec![];
        for (index, name) in (0..).zip(&wanted) {
            let want = self.read_type(&fields[&index]);
            if !held.contains(name) {
                if !matches!(self.plan.types[want.0 as usize], TypeDef::Optional { .. }) {
                    return Ok(None);
                }
                continue;
            }
            let value = self.member(f, v.clone(), name, Span::default())?;
            let checked = given.as_ref().and_then(|given| given.get(name));
            let checked = checked.map(|field| field.ty.clone());
            values.push((
                index,
                self.convert_checked_value(f, value, want, checked.as_ref())?,
            ));
        }
        self.copies(f, v.ty, ty, |_| true)?;
        // What decided that `v` exists also decides that its copy does, which
        // can have no field of `v`.
        let mut record = self.record_of(f, ty, values)?;
        record.trace.extend(v.trace.iter().cloned());
        Ok(Some(record))
    }

    /// Notes that a value of the record type `from` was copied into the type
    /// `to`, which can name more fields. Refuses such a field if a value of
    /// `from` can have lost it. `stays` says which fields the copy decides.
    pub(super) fn copies(
        &mut self,
        f: &Frame,
        from: TypeId,
        to: TypeId,
        stays: impl Fn(&String) -> bool,
    ) -> Result<()> {
        let from = self.payload(from);
        if from == to || self.built_in(from) {
            return Ok(());
        }
        let (Some(held), Some(wanted)) = (self.names.get(&from), self.names.get(&to)) else {
            return Ok(());
        };
        self.graph
            .budget
            .charge(&f.file, wanted.len() * (64 + held.len()))?;
        let absent = wanted.iter().filter(|name| !held.contains(name));
        let absent: Vec<_> = absent.filter(|name| stays(name)).cloned().collect();
        for name in absent {
            let field = (from, name);
            if self.dropped.contains(&field) {
                return Err(f.fail(&lost_field(&field.1, held)));
            }
            self.filled.insert(field);
        }
        if !self.unread && self.copied_into.entry(from).or_default().insert(to) {
            let lost = self.dropped.range((from, String::new())..);
            let lost = lost.take_while(|(ty, _)| *ty == from);
            let lost: Vec<_> = lost.map(|(_, name)| name.clone()).collect();
            for name in lost {
                self.lose(f, to, &name)?;
            }
        }
        Ok(())
    }

    /// Notes that a value of the record type `ty`, which does not name the field
    /// `name`, has lost it, and so has each copy of the value.
    fn lose(&mut self, f: &Frame, ty: TypeId, name: &str) -> Result<()> {
        let mut types = if self.unread { vec![] } else { vec![ty] };
        while let Some(ty) = types.pop() {
            self.graph.budget.charge(&f.file, 64)?;
            let field = (ty, name.to_owned());
            if self.names[&ty].contains(&field.1) || self.dropped.contains(&field) {
                continue;
            }
            if self.filled.contains(&field) {
                return Err(f.fail(&extra_field(name)));
            }
            self.dropped.insert(field);
            types.extend(self.copied_into.get(&ty).into_iter().flatten());
        }
        Ok(())
    }

    /// The case of the tagged union `ty` that a record of type `checked` is.
    fn tagged_case(&self, ty: TypeId, checked: Option<&Ty>) -> Option<(u32, TypeId)> {
        let TypeDef::Union { cases } = &self.plan.types[ty.0 as usize] else {
            return None;
        };
        let variants = self.variants.get(&ty)?;
        let mut fields = checked?.fields()?.iter();
        let tag = fields.find_map(|(name, field)| match &field.ty {
            Ty::Literal(tag) => Ty::tagged_case(variants, name, tag),
            _ => None,
        })? as u32;
        Some((tag, cases[&tag]))
    }

    /// Whether the runtime gives the record type its fields.
    fn built_in(&self, ty: TypeId) -> bool {
        self.matches.contains_key(&ty) || self.is_instance(ty)
    }

    fn convert_tuple(
        &mut self,
        f: &mut Frame,
        v: &Value,
        ty: TypeId,
        checked: Option<&Ty>,
    ) -> Result<Option<Value>> {
        let (TypeDef::Record { fields: wanted }, TypeDef::Record { fields: held }) = (
            self.plan.types[ty.0 as usize].clone(),
            &self.plan.types[v.ty.0 as usize],
        ) else {
            return Ok(None);
        };
        if wanted.len() != held.len() {
            return Ok(None);
        }
        self.graph.budget.charge(&f.file, 64 * wanted.len())?;
        let mut values = vec![];
        for (&index, field) in &wanted {
            let value = self.tuple_field(f, v, index)?;
            let checked = match checked {
                Some(Ty::Tuple(items)) => items.get(index as usize).cloned(),
                _ => None,
            };
            let want = self.read_type(field);
            values.push((
                index,
                self.convert_checked_value(f, value, want, checked.as_ref())?,
            ));
        }
        self.record_of(f, ty, values).map(Some)
    }

    /// The argument `v` as the declared type of its parameter. A record can lack
    /// optional fields that the parameter has.
    pub(super) fn record_argument(
        &mut self,
        f: &mut Frame,
        v: Value,
        declared: &Ty,
        checked: Option<&Ty>,
    ) -> Result<Value> {
        let source = match self.plan.types[v.ty.0 as usize] {
            TypeDef::Optional { value } => value,
            _ => v.ty,
        };
        if !matches!(self.plan.types[source.0 as usize], TypeDef::Record { .. })
            || !matches!(
                declared.present(),
                Ty::Record(_) | Ty::Union(_) | Ty::Tuple(_)
            )
        {
            return Ok(v);
        }
        let Ok(ty) = self.scalar(declared) else {
            return Ok(v);
        };
        if self.has_fields(source, ty) {
            return Ok(v);
        }
        let ty = self.read_as(&f.file, v.ty, ty, checked)?;
        self.convert_checked_value(f, v, ty, checked)
    }

    /// The type at which a parameter of type `declared` reads an argument of
    /// type `given`. A record gets the optional fields that it lacks, and keeps
    /// the fields that only it has. A part that has no conversion keeps its own
    /// type, since each call compiles the helper for the types of its arguments.
    fn read_as(
        &mut self,
        file: &str,
        given: TypeId,
        declared: TypeId,
        checked: Option<&Ty>,
    ) -> Result<TypeId> {
        if given == declared {
            return Ok(given);
        }
        let present = |ty: TypeId| match self.plan.types[ty.0 as usize] {
            TypeDef::Optional { value } => value,
            _ => ty,
        };
        let (held, wanted) = (present(given), present(declared));
        if (held, wanted) != (given, declared) {
            let checked = checked.map(Ty::without_absence);
            let read = self.read_as(file, held, wanted, checked.as_ref())?;
            return Ok(if read == held && held != wanted {
                given
            } else if wanted == declared {
                read
            } else {
                self.optional(read)
            });
        }
        if let Some(payload) = self.nullable_payload(declared) {
            if self.is_null(given) {
                return Ok(declared);
            }
            let checked = checked.map(Ty::present);
            let read = self.read_as(file, given, payload, checked.as_ref())?;
            return Ok(if read == payload {
                declared
            } else if read != given {
                self.nullable(read)
            } else {
                given
            });
        }
        if self.variants.contains_key(&declared) {
            let Some((_, case)) = self.tagged_case(declared, checked) else {
                return Ok(given);
            };
            let converts = self.read_as(file, given, case, checked)? == case;
            return Ok(if converts { declared } else { given });
        }
        let literal = checked.is_some_and(|ty| matches!(ty, Ty::Literal(_)) || ty.string_enum());
        let types = &self.plan.types;
        let (fields, wanted) = match (&types[given.0 as usize], &types[declared.0 as usize]) {
            (TypeDef::Record { fields }, TypeDef::Record { fields: wanted }) => {
                (fields.clone(), wanted.clone())
            }
            (TypeDef::Enum { .. }, TypeDef::String) => return Ok(declared),
            (TypeDef::String | TypeDef::Enum { .. }, TypeDef::Enum { .. }) if literal => {
                return Ok(declared);
            }
            (_, TypeDef::Union { cases }) if cases.values().any(|&case| case == given) => {
                return Ok(declared);
            }
            _ => return Ok(given),
        };
        if self.built_in(given) || self.built_in(declared) || self.has_fields(given, declared) {
            return Ok(given);
        }
        self.graph
            .budget
            .charge(file, wanted.len() * (64 + fields.len()))?;
        let names = match (self.names.get(&given), self.names.get(&declared)) {
            (Some(held), Some(wanted)) => Some((held.clone(), wanted.clone())),
            (None, None) if fields.len() == wanted.len() => None,
            _ => return Ok(given),
        };
        let mut read = wanted.clone();
        let mut same = true;
        for (index, field) in &wanted {
            let want = self.read_type(field);
            let place = match &names {
                Some((held, wanted)) => {
                    let name = &wanted[*index as usize];
                    held.iter().position(|held| held == name)
                }
                None => Some(*index as usize),
            };
            let Some(place) = place else {
                if !matches!(self.plan.types[want.0 as usize], TypeDef::Optional { .. }) {
                    return Ok(given);
                }
                continue;
            };
            let checked = match (checked, &names) {
                (Some(Ty::Tuple(items)), None) => items.get(place),
                (Some(ty), Some((held, _))) => {
                    let fields = ty.fields();
                    fields.and_then(|fields| fields.get(&held[place]).map(|field| &field.ty))
                }
                _ => None,
            };
            let held = self.read_type(&fields[&(place as u32)]);
            let part = self.read_as(file, held, want, checked)?;
            if part != want {
                same = false;
                read.insert(*index, field_type(part));
            }
        }
        Ok(match names {
            None => {
                if same {
                    declared
                } else {
                    given
                }
            }
            Some((held, mut names)) => {
                for (index, name) in (0..).zip(held) {
                    if !names.contains(&name) {
                        same = false;
                        read.insert(names.len() as u32, fields[&index].clone());
                        names.push(name);
                    }
                }
                if same {
                    declared
                } else {
                    self.record_type(names, read)
                }
            }
        })
    }

    /// The type `ty` for the value of `e`, with the fields that the value also has
    /// although its checked type can leave them out. JavaScript keeps them, and
    /// later code can read them through a type that names them.
    pub(super) fn kept(
        &mut self,
        f: &Frame,
        e: &'a Expression<'a>,
        mut ty: TypeId,
    ) -> Result<TypeId> {
        let e = e.get_inner_expression();
        match e {
            Expression::ConditionalExpression(c) => {
                ty = self.kept(f, &c.consequent, ty)?;
                self.kept(f, &c.alternate, ty)
            }
            Expression::LogicalExpression(l) if l.operator.as_str() != "&&" => {
                ty = self.kept(f, &l.left, ty)?;
                self.kept(f, &l.right, ty)
            }
            Expression::ArrayExpression(a) => {
                let TypeDef::Array { element } = self.plan.types[ty.0 as usize] else {
                    return Ok(ty);
                };
                let mut kept = element;
                for item in &a.elements {
                    match item {
                        ArrayExpressionElement::SpreadElement(spread) => {
                            if let Some(list) = self.held_type(f, &spread.argument)
                                && let TypeDef::Array { element } = self.plan.types[list.0 as usize]
                            {
                                kept = self.with_fields(&f.file, kept, element, &[])?;
                            }
                        }
                        item => {
                            if let Some(item) = item.as_expression() {
                                kept = self.kept(f, item, kept)?;
                            }
                        }
                    }
                }
                Ok(if kept == element {
                    ty
                } else {
                    self.ty(TypeDef::Array { element: kept })
                })
            }
            Expression::ObjectExpression(o) => {
                for property in &o.properties {
                    if let ObjectPropertyKind::SpreadProperty(spread) = property {
                        ty = self.kept_value(f, &spread.argument, ty)?;
                    }
                }
                self.kept_value(f, e, ty)
            }
            e => self.kept_value(f, e, ty),
        }
    }

    /// The type `ty` with the fields that the value of `e` has.
    fn kept_value(&mut self, f: &Frame, e: &'a Expression<'a>, ty: TypeId) -> Result<TypeId> {
        let Some(names) = self.names.get(&self.payload(ty)) else {
            return Ok(ty);
        };
        if let Some(given) = self.held_type(f, e) {
            return self.with_fields(&f.file, ty, given, &[]);
        }
        let place = e.get_inner_expression().span();
        let Ok(checked @ (Ty::Record(_) | Ty::Optional(_) | Ty::Nullable(_))) =
            self.graph.checked(&f.file, place)
        else {
            return Ok(ty);
        };
        let Ty::Record(fields) = checked.present() else {
            return Ok(ty);
        };
        if fields.keys().all(|name| names.contains(name)) {
            return Ok(ty);
        }
        let given = self.scalar(&Ty::Record(fields))?;
        self.with_fields(&f.file, ty, given, &[])
    }

    /// The type of the value that a local name or a field of a local record holds.
    fn held_type(&self, f: &Frame, e: &'a Expression<'a>) -> Option<TypeId> {
        match e.get_inner_expression() {
            e @ Expression::Identifier(_) => match self.binding(f, e)? {
                Binding::Local(value) | Binding::Mutable(_, value, _) => Some(value.ty),
                _ => None,
            },
            e => self.local_type(f, e),
        }
    }

    /// The type of the value beside absence and `null`.
    pub(super) fn payload(&self, ty: TypeId) -> TypeId {
        let ty = match self.plan.types[ty.0 as usize] {
            TypeDef::Optional { value } => value,
            _ => ty,
        };
        self.nullable_payload(ty).unwrap_or(ty)
    }

    /// The record type `ty` with the fields that only `given` has, except those
    /// in `without`. Another value of the type can lack them, so they are
    /// optional.
    pub(super) fn with_fields(
        &mut self,
        file: &str,
        ty: TypeId,
        given: TypeId,
        without: &[String],
    ) -> Result<TypeId> {
        let given = self.payload(given);
        let payload = self.payload(ty);
        if payload == given || self.built_in(payload) || self.built_in(given) {
            return Ok(ty);
        }
        let (TypeDef::Record { fields }, TypeDef::Record { fields: held }) = (
            &self.plan.types[payload.0 as usize],
            &self.plan.types[given.0 as usize],
        ) else {
            return Ok(ty);
        };
        let (Some(names), Some(held_names)) = (self.names.get(&payload), self.names.get(&given))
        else {
            return Ok(ty);
        };
        self.graph
            .budget
            .charge(file, held_names.len() * (64 + names.len() + without.len()))?;
        let added: Vec<_> = (0..)
            .zip(held_names)
            .filter(|(_, name)| !names.contains(name) && !without.contains(name))
            .map(|(index, name)| (name.clone(), held[&index].clone()))
            .collect();
        if added.is_empty() {
            return Ok(ty);
        }
        let (mut names, mut fields) = (names.clone(), fields.clone());
        for (name, field) in added {
            let ty = match self.plan.types[field.ty.0 as usize] {
                TypeDef::Optional { value } => value,
                _ => field.ty,
            };
            let field = FieldType {
                optional: true,
                ..field_type(ty)
            };
            fields.insert(names.len() as u32, field);
            names.push(name);
        }
        let mut kept = self.record_type(names, fields);
        let optional = matches!(self.plan.types[ty.0 as usize], TypeDef::Optional { .. });
        let present = match self.plan.types[ty.0 as usize] {
            TypeDef::Optional { value } => value,
            _ => ty,
        };
        if present != payload {
            kept = self.nullable(kept);
        }
        Ok(if optional { self.optional(kept) } else { kept })
    }

    /// The fields that a record of type `ty` has although `checked` does not name
    /// them.
    pub(super) fn hidden_fields(&self, ty: TypeId, checked: &Fields) -> Vec<String> {
        let ty = self.payload(ty);
        if self.built_in(ty) || self.member_records.contains(&ty) {
            return vec![];
        }
        let names = self.names.get(&ty).into_iter().flatten();
        names
            .filter(|name| !checked.contains_key(*name))
            .cloned()
            .collect()
    }

    /// Whether a record of type `source` has each field of the record `ty`,
    /// with the same type.
    fn has_fields(&self, source: TypeId, ty: TypeId) -> bool {
        let (TypeDef::Record { fields: held }, TypeDef::Record { fields: wanted }) = (
            &self.plan.types[source.0 as usize],
            &self.plan.types[ty.0 as usize],
        ) else {
            return false;
        };
        let (Some(names), Some(wanted_names)) = (self.names.get(&source), self.names.get(&ty))
        else {
            return false;
        };
        (0..).zip(wanted_names).all(|(index, name)| {
            let position = names.iter().position(|held| held == name);
            position.is_some_and(|at| held.get(&(at as u32)) == wanted.get(&index))
        })
    }

    /// Notes the reads that belong to some of the parts of a new record or list,
    /// but not to all. A part that is read again has the trace of the whole, but
    /// at run time it has only its own label.
    pub(super) fn separate<'t>(
        &mut self,
        file: &str,
        parts: impl IntoIterator<Item = &'t Trace>,
    ) -> Result<()> {
        let mut count = 0;
        let mut uses = Map::<_, usize>::new();
        for part in parts {
            self.graph.budget.charge(file, part.len())?;
            count += 1;
            for read in part {
                *uses.entry(read).or_default() += 1;
            }
        }
        for (read, uses) in uses {
            if uses < count && (read.policy.is_some() || read.input.is_some()) {
                self.partial_reads.insert(read.place());
            }
        }
        Ok(())
    }

    /// The reads whose labels a value has in the current list item, if any.
    pub(super) fn carried(&mut self, file: &str, value: &Trace) -> Result<Trace> {
        self.graph.budget.charge(file, value.len())?;
        let mut trace = value.clone();
        if let Some(item) = &self.item
            && !value.is_disjoint(&item.reads)
        {
            self.graph.budget.charge(file, item.membership.len())?;
            trace.extend(item.membership.iter().cloned());
        }
        Ok(trace)
    }

    /// Whether `ty` is a row or an instance, which can be absent. The label of
    /// one is known only at run time.
    fn referenced(&self, ty: TypeId) -> bool {
        match self.plan.types[ty.0 as usize] {
            TypeDef::Reference { .. } => true,
            TypeDef::Optional { value } => self.referenced(value),
            _ => false,
        }
    }

    /// Whether a value of type `ty` can lead to a row or an instance.
    pub(super) fn holds_reference(&self, ty: TypeId) -> bool {
        let (mut seen, mut next) = (Set::new(), vec![ty]);
        while let Some(ty) = next.pop() {
            if !seen.insert(ty) {
                continue;
            }
            match &self.plan.types[ty.0 as usize] {
                TypeDef::Reference { .. } => return true,
                TypeDef::Optional { value: ty }
                | TypeDef::Available { value: ty }
                | TypeDef::Array { element: ty } => next.push(*ty),
                TypeDef::Record { fields } => next.extend(fields.values().map(|field| field.ty)),
                TypeDef::Union { cases } => next.extend(cases.values()),
                _ => {}
            }
        }
        false
    }

    /// Records the reads that reach a child's input.
    pub(super) fn pass(&mut self, f: &Frame, input: InputId, value: &Value) -> Result<()> {
        if !self.referenced(value.ty) {
            let carried = self.carried(&f.file, &value.trace)?;
            self.passed.entry(input).or_default().extend(carried);
        }
        self.arguments
            .entry(input)
            .or_default()
            .extend(value.trace.iter().chain(&f.branch).cloned());
        Ok(())
    }

    /// Whether this property of a component never shows a private value of type
    /// `ty`.
    pub(super) fn takes_public_data(
        &self,
        tag: &str,
        name: &str,
        sink: &SinkClass,
        ty: TypeId,
    ) -> bool {
        use commonfabric_core_verify::{emptied_property, viewer_property};
        if !matches!(sink, SinkClass::ComponentProperty { .. })
            || viewer_property(tag, name)
            || self.referenced(ty)
        {
            return false;
        }
        let ty = match self.plan.types[ty.0 as usize] {
            TypeDef::Optional { value } => value,
            _ => ty,
        };
        match self.plan.types[ty.0 as usize] {
            TypeDef::Array { .. } => !emptied_property(name.as_bytes()),
            // A text control shows its own private field (CLIENT-62). The
            // server sends any other component an empty text.
            TypeDef::String => name != "value" || !matches!(tag, "cf-input" | "cf-textarea"),
            _ => true,
        }
    }

    /// Converts a tagged union to the cases that a guard left. `checked` is the
    /// narrower type at the expression. Gives nothing when no guard ran, because
    /// a value of any case can arrive then. The declared type `target` can be
    /// optional or admit `null`.
    pub(super) fn narrowed_union(
        &mut self,
        f: &mut Frame,
        v: &Value,
        target: TypeId,
        checked: &Ty,
    ) -> Result<Option<Value>> {
        if !self.variants.contains_key(&v.ty) {
            return Ok(None);
        }
        if let Some(payload) = self.nullable_payload(target) {
            let narrowed = self.narrowed_union(f, v, payload, checked)?;
            return narrowed
                .map(|value| self.convert_value(f, value, target))
                .transpose();
        }
        let checked = &checked.undated();
        let ty = match self.plan.types[target.0 as usize] {
            TypeDef::Optional { value } => value,
            _ => target,
        };
        let (Some(variants), TypeDef::Union { cases }) =
            (self.variants.get(&v.ty), &self.plan.types[v.ty.0 as usize])
        else {
            return Ok(None);
        };
        let (kept, union) = match checked {
            Ty::Union(items) => (items.as_ref().as_slice(), true),
            one => (std::slice::from_ref(one), false),
        };
        let fits = if union {
            self.variants.get(&ty).is_some_and(|left| left == kept)
        } else {
            (0..)
                .zip(variants)
                .any(|(tag, case)| case == checked && cases[&tag] == ty)
        };
        if !fits || kept.len() == variants.len() {
            return Ok(None);
        }
        let cases = (0..)
            .zip(variants)
            .map(|(tag, case)| {
                let position = kept.iter().position(|left| left == case);
                (tag, cases[&tag], position)
            })
            .collect::<Vec<(u32, _, _)>>();
        let mut arms = Map::new();
        let mut allocations = Allocations::empty();
        for (tag, case, position) in cases {
            let mut arm = self.branch_frame(f, tag)?;
            let arm = if let Some(position) = position {
                let read = Operation::UnionGet { union: v.id, tag };
                let mut value = arm
                    .push(case, read, v.trace.clone())
                    .with_allocations(f.project(&v.allocations, Projection::Variant(tag)));
                if union {
                    value = arm.union(ty, position as u32, value);
                }
                allocations.merge(&value.allocations);
                arm.arm(ty, Some(value.id))
            } else {
                // The verifier needs the proof at the read.
                arm.block.exit = Exit::InvalidValue;
                let mut arm = arm.into_arm();
                arm.body.result = Some(ty);
                arm
            };
            arms.insert(tag, arm);
        }
        let read = Operation::Switch {
            value: v.id,
            arms,
            default: None,
        };
        let value = f
            .push(ty, read, v.trace.clone())
            .with_allocations(allocations);
        self.convert_value(f, value, target).map(Some)
    }

    /// The verifier needs a local proof even when an earlier guard returned.
    /// The value is neither absent nor `null`.
    pub(super) fn present(&mut self, f: &mut Frame, v: Value) -> Result<Value> {
        let v = self.present_or(f, v, None)?;
        self.not_null(f, v)
    }

    pub(super) fn present_or(
        &mut self,
        f: &mut Frame,
        v: Value,
        default: Option<ConstantId>,
    ) -> Result<Value> {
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
        let fallback = if let Some(constant) = default {
            Some(
                no.push(value, Operation::Constant { constant }, Trace::new())
                    .id,
            )
        } else {
            no.block.exit = Exit::InvalidValue;
            None
        };
        let mut allocations = v.allocations;
        allocations.all_local &= fallback.is_none();
        Ok(f.push(
            value,
            Operation::If {
                condition: condition.id,
                no: Box::new(no.arm(value, fallback)),
                yes: Box::new(yes.arm(value, Some(got.id))),
            },
            v.trace,
        )
        .with_allocations(allocations))
    }

    pub(super) fn member(
        &mut self,
        f: &mut Frame,
        v: Value,
        name: &str,
        span: Span,
    ) -> Result<Value> {
        let v = self.present(f, v)?;
        if let Some(value) = self.date_property(f, &v, span)? {
            return Ok(value);
        }
        self.held_member(f, v, name, span)
    }

    /// Reads a member that the value itself holds.
    pub(super) fn held_member(
        &mut self,
        f: &mut Frame,
        v: Value,
        name: &str,
        span: Span,
    ) -> Result<Value> {
        if name == "length"
            && let Some(groups) = self.matches.get(&v.ty)
        {
            let value = Number::new(groups.len() as f64 + 1.);
            let mut length = self.literal(f, TypeDef::Number, Literal::Number { value });
            // The literal is there only if the text matched.
            length.trace = v.trace;
            return Ok(length);
        }
        match &self.plan.types[v.ty.0 as usize] {
            TypeDef::Blob => {
                let (ty, operation) = match name {
                    "size" => (TypeDef::Number, Operation::BlobSize { value: v.id }),
                    "type" => (TypeDef::String, Operation::BlobType { value: v.id }),
                    _ => {
                        return Err(self.plan_error(
                            &f.file,
                            span,
                            "a BlobRef exposes only type and size",
                        ));
                    }
                };
                Ok(f.push(self.ty(ty), operation, v.trace))
            }
            TypeDef::Record { fields } => {
                let field = self
                    .names
                    .get(&v.ty)
                    .and_then(|ns| ns.iter().position(|n| n == name))
                    .ok_or_else(|| {
                        self.plan_error(
                            &f.file,
                            span,
                            format!(
                                "This record was made without the field `{name}`. Declare its \
                                 type where it is made, as in `const item: Item = {{ … }}`."
                            ),
                        )
                    })? as u32;
                let mut trace = v.trace;
                if self.member_records.contains(&v.ty)
                    && let TypeDef::Reference {
                        kind: RefKind::Instance { interface },
                    } = self.plan.types[fields[&0].ty.0 as usize]
                {
                    let floor = self.member_floors.get(&(interface, name.into())).copied();
                    trace.insert(self.influence(f, name, span, floor, true));
                }
                let ty = self.read_type(&fields[&field].clone());
                let certain = self
                    .named_groups
                    .get(&v.ty)
                    .map(|groups| groups[field as usize]);
                let read = f
                    .push(
                        ty,
                        Operation::RecordGet {
                            record: v.id,
                            field,
                        },
                        trace,
                    )
                    .with_allocations(f.project(&v.allocations, Projection::Field(field)));
                if certain == Some(true) {
                    self.certain_text(f, read)
                } else {
                    Ok(read)
                }
            }
            TypeDef::Reference {
                kind: RefKind::Instance { interface },
            } => {
                // A handler reads the member when its code gets here, so that
                // one it does not need cannot refuse the event.
                let projection = self
                    .projections
                    .iter()
                    .find(|((source, field), _)| {
                        f.pure
                            && field == name
                            && f.slots.get(source).is_some_and(|slot| slot.id == v.id)
                    })
                    .map(|((source, _), &input)| (source, input));
                let Some((source, input)) = projection else {
                    let interface = *interface;
                    let (&field, def) = self.plan.interface.requires[&interface]
                        .outputs
                        .iter()
                        .find(|(_, e)| e.name.current.index_key() == name.as_bytes())
                        .ok_or_else(|| self.plan_error(&f.file, span, "unknown member export"))?;
                    let ty = self.read_type(&def.ty.clone());
                    let op = LibraryOpId::member(LibraryOpId::MEMBER_VALUE, v.ty, field)
                        .ok_or_else(|| {
                            self.plan_error(&f.file, span, "member exceeds plan limits")
                        })?;
                    let mut trace = v.trace;
                    trace.insert(self.influence(
                        f,
                        name,
                        span,
                        self.member_floors.get(&(interface, name.into())).copied(),
                        true,
                    ));
                    return Ok(f.push(
                        ty,
                        Operation::Library {
                            op,
                            arguments: vec![v.id],
                            regex: None,
                        },
                        trace,
                    ));
                };
                let mut value = f.slots[&format!("{source}.{name}")].clone();
                value.trace = v.trace;
                let floor = self.member_floors.get(&(*interface, name.into())).copied();
                let mut read = self.influence(f, name, span, floor, floor.is_none());
                std::rc::Rc::make_mut(&mut read).input = Some(input.0);
                value.trace.insert(read);
                Ok(value)
            }
            TypeDef::Row { .. } | TypeDef::Reference { .. } => {
                let item = self
                    .item
                    .as_ref()
                    .is_some_and(|item| item.function == f.id && item.row == v.id);
                let (relation, row) =
                    if matches!(self.plan.types[v.ty.0 as usize], TypeDef::Row { .. }) {
                        let (&relation, _) = self
                            .plan
                            .relations
                            .iter()
                            .find(|(_, r)| r.row_type == v.ty)
                            .ok_or_else(|| {
                                self.plan_error(&f.file, span, "unknown materialized row")
                            })?;
                        (relation, v)
                    } else {
                        self.resolve_row(f, v)
                            .map_err(|error| self.locate(&f.file, span, error))?
                    };
                let field = FieldId(
                    *self.lock.fields[&relation.0]
                        .active
                        .get(name)
                        .ok_or_else(|| self.plan_error(&f.file, span, "unknown reference field"))?,
                );
                let def = self.plan.relations[&relation].fields[&field].clone();
                let mut trace = row.trace;
                let read = self.influence(f, name, span, def.floor, def.write_ceiling.is_some());
                if self.holds_reference(def.ty.ty) {
                    self.reference_reads.insert(read.place());
                }
                if let Some(item) = self.item.as_mut().filter(|_| item) {
                    item.reads.insert(read.clone());
                }
                trace.insert(read);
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
                let mut allocations = Allocations::empty();
                for (tag, ty) in cases.clone() {
                    let mut arm = self.branch_frame(f, tag)?;
                    if self.names[&ty].iter().any(|n| n == name) {
                        let mut record = arm.push(
                            ty,
                            Operation::UnionGet { union: v.id, tag },
                            v.trace.clone(),
                        );
                        record.allocations = f.project(&v.allocations, Projection::Variant(tag));
                        let field = self.member(&mut arm, record, name, span)?;
                        allocations.merge(&field.allocations);
                        if let Some(other) = result.replace(field.ty)
                            && other != field.ty
                        {
                            return Err(self.plan_error(&f.file, span, format!(
                                "Field `{name}` has incompatible types `{}` and `{}`. Narrow the union before reading it.",
                                self.type_name(other), self.type_name(field.ty)
                            )));
                        }
                        arm.block.exit = Exit::Yield {
                            value: Some(field.id),
                        };
                    } else {
                        arm.block.exit = Exit::InvalidValue;
                    }
                    arms.insert(tag, arm.into_arm());
                }
                let ty = result
                    .ok_or_else(|| self.plan_error(&f.file, span, "unknown variant field"))?;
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
                )
                .with_allocations(allocations))
            }
            TypeDef::Set { .. } | TypeDef::Map { .. } if name == "size" => {
                let int = self.ty(TypeDef::Int);
                let size = match self.plan.types[v.ty.0 as usize] {
                    TypeDef::Map { .. } => Operation::MapSize { map: v.id },
                    _ => Operation::SetSize { set: v.id },
                };
                let count = f.push(int, size, v.trace);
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
            _ => Err(self.plan_error(
                &f.file,
                span,
                format!("Cannot read `{name}` on `{}`.", self.type_name(v.ty)),
            )),
        }
    }

    /// The name in a call `headers.get(name)`, which reads that field.
    pub(super) fn header_name(&self, f: &Frame, call: &CallExpression) -> Option<String> {
        let Ok(Ty::Method(owner, _)) = self.graph.operation(&f.file, call) else {
            return None;
        };
        let name = call.arguments.first()?.as_expression()?;
        match self.graph.checked(&f.file, name.span()) {
            Ok(Ty::Literal(name)) if matches!(**owner, Ty::Headers(_)) && !call.optional => {
                Some(String::from_utf16_lossy(&name.to_utf16()))
            }
            _ => None,
        }
    }

    /// Reads the fields of an optional chain. `last` replaces the last name.
    pub(super) fn chain(
        &mut self,
        f: &mut Frame,
        m: &'a MemberExpression<'a>,
        last: Option<&str>,
    ) -> Result<Value> {
        let links = crate::frontend::chain_links(m);
        let mut value = self.expr(f, links[0].object())?;
        if self.is_row(&value) {
            self.use_row(f, links[0].object(), links[0].span())?;
        }
        for link in links {
            let index = match link {
                MemberExpression::ComputedMemberExpression(link) => Some(&link.expression),
                _ => None,
            };
            let number = index
                .and_then(|index| self.group_number(f, index))
                .map(|number| number.to_string());
            let name = last
                .filter(|_| std::ptr::eq(link, m))
                .or(number.as_deref())
                .or(link.static_property_info().map(|(_, name)| name));
            // `?.` on a null gives undefined, as in JavaScript.
            if link.optional() && self.admits_null(value.ty) {
                value = self.absent_if_null(f, value)?;
            }
            value = self.map_optional(f, value, |lower, frame, row| {
                if lower.matches.contains_key(&row.ty)
                    && let Some(Ok(index)) = name.map(str::parse)
                {
                    return lower.match_text(frame, &row, index);
                }
                if let Some(index) = index
                    && matches!(lower.plan.types[row.ty.0 as usize], TypeDef::Array { .. })
                {
                    let index = lower.method_operand(frame, index)?;
                    return lower.element_at(frame, row, index);
                }
                let name =
                    name.ok_or_else(|| frame.fail("use a named property in an optional chain"))?;
                // The fields of a tuple have numbers and no names.
                if let TypeDef::Record { fields } = &lower.plan.types[row.ty.0 as usize]
                    && !lower.names.contains_key(&row.ty)
                {
                    if name == "length" {
                        let value = Number::new(fields.len() as f64);
                        let value = Literal::Number { value };
                        let mut length = lower.literal(frame, TypeDef::Number, value);
                        length.trace = row.trace;
                        return Ok(length);
                    }
                    if let Ok(index) = name.parse() {
                        return lower.tuple_field(frame, &row, index);
                    }
                }
                if name == "length" {
                    match lower.plan.types[row.ty.0 as usize] {
                        TypeDef::Array { .. } | TypeDef::Bytes => {
                            return Ok(lower.array_length(frame, row));
                        }
                        TypeDef::String | TypeDef::Enum { .. } => {
                            let text = lower.widen_enum(frame, row)?;
                            let length = Op::StringLength;
                            return Ok(lower.library(frame, length, TypeDef::Number, vec![text]));
                        }
                        _ => {}
                    }
                }
                lower.member(frame, row, name, link.span())
            })?;
        }
        Ok(value)
    }

    /// Applies the projection only on the edge where the payload exists.
    pub(super) fn map_optional(
        &mut self,
        f: &mut Frame,
        v: Value,
        project: impl FnOnce(&mut Self, &mut Frame, Value) -> Result<Value>,
    ) -> Result<Value> {
        let TypeDef::Optional { value } = self.plan.types[v.ty.0 as usize] else {
            return project(self, f, v);
        };
        let condition = f.push(
            self.ty(TypeDef::Bool),
            Operation::OptionalIsSome { value: v.id },
            v.trace.clone(),
        );
        let mut yes = self.branch_frame(f, 0)?;
        let inner = yes.push(
            value,
            Operation::OptionalGet { value: v.id },
            v.trace.clone(),
        );
        let projected = project(self, &mut yes, inner.with_allocations(v.allocations))?;
        let ty = self.optional(projected.ty);
        let projected = self.convert_value(&mut yes, projected, ty)?;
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
                yes: Box::new(yes.arm(ty, Some(projected.id))),
            },
            projected.trace,
        )
        .with_allocations(projected.allocations))
    }

    pub(super) fn tuple_field(&self, f: &mut Frame, value: &Value, index: u32) -> Result<Value> {
        let TypeDef::Record { fields } = &self.plan.types[value.ty.0 as usize] else {
            return Err(f.fail("expected a tuple"));
        };
        let field = fields
            .get(&index)
            .ok_or_else(|| f.fail("invalid tuple index"))?;
        Ok(f.column(value, index, field.ty))
    }

    pub(super) fn bind_value(
        &mut self,
        f: &mut Frame,
        p: &'a BindingPattern<'a>,
        v: Value,
    ) -> Result<()> {
        match p {
            BindingPattern::BindingIdentifier(_) => f.bind(p, Binding::Local(v.into())),
            BindingPattern::AssignmentPattern(a) => {
                let ty = self.graph.checked(&f.file, a.span)?.clone();
                let ty = self.scalar(&ty)?;
                let ty = self.with_fields(&f.file, ty, v.ty, &[])?;
                let v = self.value_or(f, v, (ty, None), a.span, |this, f| {
                    this.expected(f, &a.right, ty)
                })?;
                self.bind_value(f, &a.left, v)
            }
            BindingPattern::ArrayPattern(a) => {
                let v = self.iterated(f, v)?;
                let list = matches!(self.plan.types[v.ty.0 as usize], TypeDef::Array { .. });
                for (i, pat) in a.elements.iter().enumerate() {
                    let Some(pat) = pat else { continue };
                    let value = if self.matches.contains_key(&v.ty) {
                        self.match_text(f, &v, i)
                    } else if list {
                        let index = Literal::Int { value: i as i64 };
                        let index = self.literal(f, TypeDef::Int, index);
                        self.element_at(f, v.clone(), index)
                    } else {
                        self.tuple_field(f, &v, i as u32)
                    }
                    .map_err(|error| self.locate(&f.file, pat.span(), error))?;
                    let before = f.writes_so_far();
                    self.bind_value(f, pat, value)?;
                    let more = i + 1 < a.elements.len() || a.rest.is_some();
                    if list && more && f.array_changed(&v, before) {
                        let error = f.fail(
                            "This default changes the array that the pattern takes apart. Change \
                             the array in a statement before or after this one",
                        );
                        return Err(self.locate(&f.file, pat.span(), error));
                    }
                }
                if let Some(rest) = &a.rest {
                    let rest_of = self.copied(f, v, a.elements.len());
                    self.bind_value(f, &rest.argument, rest_of)?;
                }
                Ok(())
            }
            BindingPattern::ObjectPattern(o) => {
                for prop in &o.properties {
                    let name = prop.key.static_name().ok_or_else(|| {
                        self.graph
                            .error(&f.file, prop.span, "PLAN-61", "expected a named property")
                    })?;
                    let value = self.member(f, v.clone(), &name, prop.span)?;
                    self.bind_value(f, &prop.value, value)?;
                }
                let Some(rest) = &o.rest else { return Ok(()) };
                let checked = self.graph.checked(&f.file, rest.argument.span())?.clone();
                let given = checked
                    .fields()
                    .ok_or_else(|| f.fail("expected the other fields of a record"))?;
                let taken = o
                    .properties
                    .iter()
                    .filter_map(|prop| prop.key.static_name());
                let taken: Vec<String> = taken.map(|name| name.into_owned()).collect();
                let mut hidden = self.hidden_fields(v.ty, given);
                hidden.retain(|name| !taken.contains(name));
                let ty = self.scalar(&checked)?;
                let ty = self.with_fields(&f.file, ty, v.ty, &taken)?;
                let mut fields = vec![];
                self.spread(f, &mut fields, (&v, given, &hidden), ty, rest.span)?;
                self.copies(f, v.ty, ty, |name| !taken.contains(name))
                    .map_err(|error| self.locate(&f.file, rest.span, error))?;
                let rest_of = self.record_of(f, ty, fields)?;
                self.bind_value(f, &rest.argument, rest_of)
            }
        }
    }

    /// The value `v`, or that of `other` where `v` is absent. Both have the
    /// type `ty`, and `checked` is the type that the checker gave to `v`.
    pub(super) fn value_or(
        &mut self,
        f: &mut Frame,
        v: Value,
        (ty, checked): (TypeId, Option<&Ty>),
        span: Span,
        other: impl FnOnce(&mut Self, &mut Frame) -> Result<Value>,
    ) -> Result<Value> {
        let TypeDef::Optional { value } = self.plan.types[v.ty.0 as usize] else {
            return Ok(v);
        };
        let test = Operation::OptionalIsSome { value: v.id };
        let test = f.push(self.ty(TypeDef::Bool), test, v.trace.clone());
        let mut yes = self.branch_frame(f, 0)?;
        let get = Operation::OptionalGet { value: v.id };
        let present = yes
            .push(value, get, v.trace.clone())
            .with_allocations(v.allocations);
        let present = self
            .convert_checked_value(&mut yes, present, ty, checked)
            .map_err(|error| self.locate(&f.file, span, error))?;
        let mut no = self.branch_frame(f, 1)?;
        no.branch.extend(v.trace.iter().cloned());
        let other = other(self, &mut no)?;
        if !f.pure {
            f.branch.extend(no.branch.iter().cloned());
        }
        f.merge_bindings(&no, self.graph.budget)?;
        let mut trace = v.trace;
        trace.extend(other.trace);
        let mut allocations = present.allocations;
        allocations.merge(&other.allocations);
        let result = Operation::If {
            condition: test.id,
            yes: Box::new(yes.arm(ty, Some(present.id))),
            no: Box::new(no.arm(ty, Some(other.id))),
        };
        Ok(f.push(ty, result, trace).with_allocations(allocations))
    }

    /// The fields that `o` sets whatever stands before, each with the last place
    /// that does. An earlier spread need not read them, and its field can have
    /// another type.
    fn replaced_fields(
        &mut self,
        f: &Frame,
        o: &'a ObjectExpression<'a>,
    ) -> Result<Map<String, usize>> {
        let mut replaced = Map::new();
        for (place, property) in o.properties.iter().enumerate() {
            match property {
                ObjectPropertyKind::ObjectProperty(p) => {
                    replaced.extend(p.key.static_name().map(|name| (name.into_owned(), place)));
                }
                ObjectPropertyKind::SpreadProperty(spread) => {
                    let span = spread.argument.get_inner_expression().span();
                    let Some(given) = self.graph.checked(&f.file, span)?.fields() else {
                        continue;
                    };
                    let given = given.clone();
                    self.graph.budget.charge(&f.file, 64 * given.len())?;
                    let set = given
                        .into_iter()
                        .filter(|(_, field)| !matches!(field.ty, Ty::Optional(_) | Ty::Undefined));
                    replaced.extend(set.map(|(name, _)| (name, place)));
                }
            }
        }
        Ok(replaced)
    }

    /// Sets in `fields` what the spread of `source` gives to a record of type
    /// `ty`: the fields that the checker names, and the `hidden` ones. A field
    /// that `source` leaves out keeps its earlier value.
    pub(super) fn spread(
        &mut self,
        f: &mut Frame,
        fields: &mut Vec<(u32, Value)>,
        (source, given, hidden): (&Value, &Fields, &[String]),
        ty: TypeId,
        span: Span,
    ) -> Result<()> {
        let TypeDef::Record { fields: declared } = self.plan.types[ty.0 as usize].clone() else {
            return Err(f.fail("expected a record"));
        };
        let names = self.names[&ty].clone();
        self.graph
            .budget
            .charge(&f.file, names.len() * (64 + hidden.len()))?;
        for name in given.keys().chain(hidden) {
            if names.contains(name) {
                continue;
            }
            self.lose(f, ty, name)
                .map_err(|error| self.locate(&f.file, span, error))?;
        }
        for (index, name) in names.iter().enumerate() {
            let checked = given.get(name).map(|field| &field.ty);
            if checked.is_none() && !hidden.contains(name) {
                continue;
            }
            let field = index as u32;
            let want = self.read_type(&declared[&field]);
            let value = self.member(f, source.clone(), name, span)?;
            let earlier = fields.iter().position(|(set, _)| *set == field);
            let Some(earlier) = earlier else {
                let value = self
                    .convert_checked_value(f, value, want, checked)
                    .map_err(|error| self.locate(&f.file, span, error))?;
                fields.push((field, value));
                continue;
            };
            let present = checked.map(Ty::without_absence);
            let kept = fields[earlier].1.clone();
            fields[earlier].1 = match self.plan.types[value.ty.0 as usize] {
                TypeDef::Optional { .. } => {
                    self.value_or(f, value, (want, present.as_ref()), span, |_, _| Ok(kept))?
                }
                _ => self.convert_checked_value(f, value, want, checked)?,
            };
        }
        Ok(())
    }

    /// A record of type `ty` with the given fields.
    pub(super) fn record_of(
        &mut self,
        f: &mut Frame,
        ty: TypeId,
        fields: Vec<(u32, Value)>,
    ) -> Result<Value> {
        self.separate(&f.file, fields.iter().map(|(_, value)| &value.trace))?;
        let mut trace = Trace::new();
        let mut entries = vec![];
        for (field, value) in &fields {
            trace.extend(value.trace.iter().cloned());
            entries.push(RecordEntry {
                field: *field,
                value: value.id,
            });
        }
        for (_, value) in &fields {
            f.include_writes(&mut trace, &value.allocations);
        }
        let record = f.push(ty, Operation::RecordNew { fields: entries }, trace);
        for (field, value) in &fields {
            f.store(
                &record.allocations,
                Projection::Field(*field),
                &value.allocations,
            );
        }
        Ok(record)
    }

    /// The type of an object literal that no declaration gives a type. The
    /// source names a row by the type of its fields, so a property that holds
    /// a row keeps the reference, as a variable that holds it does.
    pub(super) fn row_fields(
        &mut self,
        f: &Frame,
        literal: &'a ObjectExpression<'a>,
        ty: TypeId,
    ) -> TypeId {
        let TypeDef::Record { fields } = &self.plan.types[ty.0 as usize] else {
            return ty;
        };
        let mut fields = fields.clone();
        let mut changed = false;
        for property in &literal.properties {
            if let ObjectPropertyKind::ObjectProperty(p) = property
                && let Some(name) = p.key.static_name().filter(|_| !p.computed)
                && let Some(index) = self.names[&ty].iter().position(|n| *n == name)
                && let Some(field) = fields.get_mut(&(index as u32))
                && let Some(value) = self.local_type(f, &p.value)
                && self.row_reference(value).is_some()
            {
                // A field states apart from its type that its value can be missing.
                let value = match self.plan.types[value.0 as usize] {
                    TypeDef::Optional { value } => value,
                    _ => value,
                };
                let record = self.nullable_payload(field.ty).unwrap_or(field.ty);
                if value != field.ty
                    && matches!(self.plan.types[record.0 as usize], TypeDef::Record { .. })
                {
                    field.ty = value;
                    changed = true;
                }
            }
        }
        if changed {
            self.record_type(self.names[&ty].clone(), fields)
        } else {
            ty
        }
    }

    /// The type of a local variable, or of a field of a record that one holds.
    fn local_type(&self, f: &Frame, e: &'a Expression<'a>) -> Option<TypeId> {
        match e.get_inner_expression() {
            Expression::StaticMemberExpression(member) => {
                let record = self.local_type(f, &member.object)?;
                let TypeDef::Record { fields } = &self.plan.types[record.0 as usize] else {
                    return None;
                };
                let name = member.property.name.as_str();
                let index = self.names.get(&record)?.iter().position(|n| n == name)?;
                fields.get(&(index as u32)).map(|field| field.ty)
            }
            e @ Expression::Identifier(_) => match self.binding(f, e)? {
                Binding::Local(value) => Some(value.ty),
                _ => None,
            },
            _ => None,
        }
    }

    pub(super) fn expected(
        &mut self,
        f: &mut Frame,
        e: &'a Expression<'a>,
        ty: TypeId,
    ) -> Result<Value> {
        self.expected_value(f, e, ty)
            .map_err(|error| self.locate(&f.file, e.span(), error))
    }

    fn expected_value(
        &mut self,
        f: &mut Frame,
        e: &'a Expression<'a>,
        ty: TypeId,
    ) -> Result<Value> {
        if self.first_rows.contains_key(&ty) {
            return self.first_row(f, e, ty);
        }
        let e = e.get_inner_expression();
        let payload = if let TypeDef::Optional { value } = self.plan.types[ty.0 as usize] {
            if self.undefined(f, e) {
                return Ok(f.push(ty, Operation::OptionalNone, Trace::new()));
            }
            if matches!(
                e,
                Expression::ObjectExpression(_) | Expression::StringLiteral(_)
            ) {
                let v = self.expected(f, e, value)?;
                return self.cast_value(f, v, ty, e.span());
            }
            value
        } else {
            ty
        };
        if let Expression::CallExpression(call) = e
            && let Ty::Method(owner, method) = self.graph.operation(&f.file, call)?
            && method == "bind"
            && matches!(owner.as_ref(), Ty::Pattern(..))
        {
            let bound = self.instantiate(f, call, Some(payload))?;
            return self.cast_value(f, bound, ty, e.span());
        }
        if let Expression::ConditionalExpression(c) = e {
            let condition = self.expr(f, &c.test)?;
            let branches = [&c.consequent, &c.alternate];
            return self.choose(f, &c.test, condition, branches, c.span, Some(ty));
        }
        if let Some(value) = self.nullable_payload(ty)
            && matches!(
                e,
                Expression::ObjectExpression(_)
                    | Expression::ArrayExpression(_)
                    | Expression::StringLiteral(_)
            )
        {
            let v = self.expected(f, e, value)?;
            return self.cast_value(f, v, ty, e.span());
        }
        if let Expression::StringLiteral(l) = e
            && matches!(self.plan.types[ty.0 as usize], TypeDef::Enum { .. })
        {
            let tag = self.enum_tag(f, ty, &crate::frontend::literal(l))?;
            let constant = self.constant(ty, Literal::Enum { tag });
            return Ok(f.push(ty, Operation::Constant { constant }, Trace::new()));
        }
        if let Expression::ObjectExpression(o) = e {
            if let TypeDef::Union { cases } = &self.plan.types[ty.0 as usize] {
                let tag = o
                    .properties
                    .iter()
                    .find_map(|p| {
                        let ObjectPropertyKind::ObjectProperty(p) = p else {
                            return None;
                        };
                        let Expression::StringLiteral(l) = p.value.get_inner_expression() else {
                            return None;
                        };
                        Ty::tagged_case(
                            &self.variants[&ty],
                            &p.key.static_name()?,
                            &crate::frontend::literal(l),
                        )
                    })
                    .ok_or_else(|| f.fail("missing discriminant"))?
                    as u32;
                let v = self.expected(f, e, cases[&tag])?;
                return Ok(f.union(ty, tag, v));
            }
            if let TypeDef::Record { fields } = &self.plan.types[ty.0 as usize] {
                let fields = fields.clone();
                let mut values = vec![];
                let replaced = self.replaced_fields(f, o)?;
                for (place, p) in o.properties.iter().enumerate() {
                    let p = match p {
                        ObjectPropertyKind::ObjectProperty(p) => p,
                        ObjectPropertyKind::SpreadProperty(spread) => {
                            let from = &spread.argument;
                            let source = self.expr(f, from)?;
                            if self.is_row(&source) {
                                self.use_row(f, from, spread.span)?;
                            }
                            let checked = self
                                .graph
                                .checked(&f.file, from.get_inner_expression().span())?
                                .clone();
                            let mut given = checked
                                .fields()
                                .ok_or_else(|| f.fail("expected a record to spread"))?
                                .clone();
                            let stays = |name: &String| {
                                replaced.get(name).is_none_or(|&last| last <= place)
                            };
                            let mut hidden = self.hidden_fields(source.ty, &given);
                            hidden.retain(stays);
                            given.retain(|name, _| stays(name));
                            let fields = (&source, &given, hidden.as_slice());
                            self.spread(f, &mut values, fields, ty, spread.span)?;
                            self.copies(f, source.ty, ty, stays)
                                .map_err(|error| self.locate(&f.file, spread.span, error))?;
                            continue;
                        }
                    };
                    let name = p
                        .key
                        .static_name()
                        .ok_or_else(|| f.fail("expected a named property"))?;
                    let Some(index) = self.names[&ty].iter().position(|n| n == &name) else {
                        if self.undefined(f, &p.value) {
                            continue;
                        }
                        return Err(f.fail(&extra_field(&name)));
                    };
                    let field = index as u32;
                    let want = self.read_type(&fields[&field]);
                    let v = self.expected(f, &p.value, want)?;
                    match values.iter_mut().find(|(set, _)| *set == field) {
                        Some((_, earlier)) => *earlier = v,
                        None => values.push((field, v)),
                    }
                }
                return self.record_of(f, ty, values);
            }
        }
        if let Expression::ArrayExpression(a) = e
            && let TypeDef::Record { fields } = &self.plan.types[ty.0 as usize]
            && matches!(self.graph.checked(&f.file, e.span())?, Ty::Tuple(_))
        {
            let fields = fields.clone();
            let mut values = vec![];
            for (el, field) in a.elements.iter().zip(fields.values()) {
                values.push(
                    self.expected(
                        f,
                        el.as_expression()
                            .ok_or_else(|| f.fail("use a tuple element"))?,
                        field.ty,
                    )?,
                );
            }
            for value in &mut values {
                f.refresh(value);
            }
            self.separate(&f.file, values.iter().map(|value| &value.trace))?;
            return Ok(self.value_record(f, ty, &values));
        }
        if let Expression::ArrayExpression(a) = e
            && let TypeDef::Array { element } = self.plan.types[ty.0 as usize]
        {
            let mut elements = vec![];
            let mut trace = Trace::new();
            let mut traces = vec![];
            let mut arrays = vec![];
            let mut children = Allocations::empty();
            for (i, el) in a.elements.iter().enumerate() {
                if let ArrayExpressionElement::SpreadElement(spread) = el {
                    if !elements.is_empty() {
                        arrays.push(
                            f.push(
                                ty,
                                Operation::ArrayNew {
                                    elements: std::mem::take(&mut elements),
                                },
                                trace.clone(),
                            )
                            .id,
                        );
                    }
                    let snapshot = matches!(
                        self.graph.checked(&f.file, spread.argument.span())?,
                        Ty::Set(_) | Ty::Map(..)
                    );
                    let v = if snapshot {
                        let source = self.expr(f, &spread.argument)?;
                        let rows = self.collection_snapshot(f, source);
                        if rows.ty == ty {
                            rows
                        } else {
                            self.map_values(f, rows, element, |this, inner, item| {
                                this.convert_value(inner, item, element)
                            })?
                        }
                    } else if matches!(
                        spread.argument.get_inner_expression(),
                        Expression::ArrayExpression(_)
                    ) {
                        self.expected(f, &spread.argument, ty)?
                    } else {
                        let v = self.expr(f, &spread.argument)?;
                        let v = self.iterated(f, v)?;
                        let item = self
                            .graph
                            .checked(&f.file, spread.argument.get_inner_expression().span())?
                            .item();
                        if v.ty == ty {
                            v
                        } else if self.first_rows.contains_key(&element) {
                            let span = spread.argument.span();
                            self.map_values(f, v, element, |this, inner, value| {
                                this.copied_row(inner, value, element, item.as_ref(), span)
                            })?
                        } else {
                            self.map_values(f, v, element, |this, inner, value| {
                                this.convert_checked_value(inner, value, element, item.as_ref())
                            })?
                        }
                    };
                    children.merge(&f.project(&v.allocations, Projection::Element));
                    // Later elements can mutate the source before concatenation.
                    let v = if !snapshot && i + 1 < a.elements.len() {
                        let start = self.literal(f, TypeDef::Int, Literal::Int { value: 0 }).id;
                        let slice = Operation::ArraySlice {
                            array: v.id,
                            start,
                            end: None,
                        };
                        f.push(ty, slice, v.trace)
                    } else {
                        v
                    };
                    trace.extend(v.trace.iter().cloned());
                    traces.push(v.trace);
                    arrays.push(v.id);
                    continue;
                }
                let v = self.expected(
                    f,
                    el.as_expression()
                        .ok_or_else(|| f.fail("expected an array element"))?,
                    element,
                )?;
                elements.push(v.id);
                children.merge(&v.allocations);
                trace.extend(v.trace.iter().cloned());
                traces.push(v.trace);
            }
            // The length of the list reads none of its elements.
            self.separate(&f.file, traces.iter().chain([&Trace::new()]))?;
            f.include_writes(&mut trace, &children);
            let result = if !arrays.is_empty() {
                arrays.push(
                    f.push(ty, Operation::ArrayNew { elements }, trace.clone())
                        .id,
                );
                f.push(ty, Operation::ArrayConcat { arrays }, trace)
            } else {
                f.push(ty, Operation::ArrayNew { elements }, trace)
            };
            f.store(&result.allocations, Projection::Element, &children);
            return Ok(result);
        }
        let v = self.expr(f, e)?;
        if v.ty != ty
            && matches!(
                self.plan.types[payload.0 as usize],
                TypeDef::Enum { .. } | TypeDef::Record { .. }
            )
        {
            let checked = self.graph.checked(&f.file, e.span())?.clone();
            return self.convert_checked_value(f, v, ty, Some(&checked));
        }
        if v.ty != payload && self.variants.contains_key(&v.ty) {
            let checked = self.graph.checked(&f.file, e.span())?.clone();
            if let Some(narrowed) = self.narrowed_union(f, &v, ty, &checked)? {
                return Ok(narrowed);
            }
        }
        self.cast_value(f, v, ty, e.span())
    }

    pub(super) fn enum_tag(&self, f: &Frame, ty: TypeId, name: &Text) -> Result<u32> {
        let TypeDef::Enum { cases } = &self.plan.types[ty.0 as usize] else {
            return Err(f.fail("expected an enum"));
        };
        cases
            .iter()
            .find_map(|(&tag, text)| (text == name).then_some(tag))
            .ok_or_else(|| f.fail("unknown enum literal"))
    }

    fn enum_initializer(
        &mut self,
        f: &mut Frame,
        v: Value,
        ty: TypeId,
        checked: &Ty,
    ) -> Result<Value> {
        if let Some(Operation::Constant { constant }) = f.definition(v.id)
            && let Constant::Value {
                value: Literal::String { value },
                ..
            } = &self.plan.constants[constant.0 as usize]
        {
            let tag = self.enum_tag(f, ty, value)?;
            let constant = self.constant(ty, Literal::Enum { tag });
            return Ok(f.push(ty, Operation::Constant { constant }, v.trace));
        }
        // A narrower enum can assign different tags. Index by the actual
        // string so the selected tag carries the source label.
        let literals = match checked {
            Ty::Union(items) => items.as_slice(),
            t => std::slice::from_ref(t),
        };
        let string = self.stringify(f, v)?;
        let mut entries = Vec::with_capacity(literals.len());
        for literal in literals {
            let Ty::Literal(name) = literal else {
                return Err(f.fail("expected a string literal or enum"));
            };
            let tag = self.enum_tag(f, ty, name)?;
            let key = self.literal(
                f,
                TypeDef::String,
                Literal::String {
                    value: name.clone(),
                },
            );
            let constant = self.constant(ty, Literal::Enum { tag });
            let value = f.push(ty, Operation::Constant { constant }, Trace::new());
            entries.push(MapEntry {
                key: key.id,
                value: value.id,
            });
        }
        let map_ty = self.ty(TypeDef::Map {
            key: string.ty,
            value: ty,
        });
        let map = f.push(map_ty, Operation::MapNew { entries }, Trace::new());
        let found = f.push(
            self.optional(ty),
            Operation::MapGet {
                map: map.id,
                key: string.id,
            },
            string.trace,
        );
        self.present(f, found)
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
    /// Whether every value of the type is true in a condition.
    pub(super) fn always_true(&self, ty: TypeId) -> bool {
        match &self.plan.types[ty.0 as usize] {
            TypeDef::Reference { .. }
            | TypeDef::Record { .. }
            | TypeDef::Array { .. }
            | TypeDef::Set { .. }
            | TypeDef::Map { .. }
            | TypeDef::Bytes
            | TypeDef::Vector { .. } => true,
            TypeDef::Union { cases } => cases.values().all(|&case| self.always_true(case)),
            _ => false,
        }
    }

    /// Whether only the truth of the `&&` or `||` at `span` matters.
    pub(super) fn is_condition(&self, f: &Frame, span: Span) -> bool {
        let place = (f.file.clone(), span.start, span.end);
        self.graph.facts.conditions.contains(&place)
    }

    /// Evaluates a condition to a boolean.
    pub(super) fn condition(&mut self, f: &mut Frame, e: &'a Expression<'a>) -> Result<Value> {
        if self.undefined(f, e) {
            return Ok(self.literal(f, TypeDef::Bool, Literal::Bool { value: false }));
        }
        let value = self.expr(f, e)?;
        self.truthy(f, value)
    }

    /// Tests a value without replacing the operand returned by short circuiting.
    pub(super) fn truthy(&mut self, f: &mut Frame, v: Value) -> Result<Value> {
        let v = self.widen_enum(f, v)?;
        let boolean = self.ty(TypeDef::Bool);
        if self.is_null(v.ty) {
            return Ok(self.literal(f, TypeDef::Bool, Literal::Bool { value: false }));
        }
        if self.nullable_payload(v.ty).is_some() {
            return self.match_null(
                f,
                v,
                boolean,
                |this, arm| {
                    Ok(Some(this.literal(
                        arm,
                        TypeDef::Bool,
                        Literal::Bool { value: false },
                    )))
                },
                |this, arm, value| this.truthy(arm, value),
            );
        }
        match self.plan.types[v.ty.0 as usize] {
            TypeDef::Optional { value } => {
                let some = f.push(
                    boolean,
                    Operation::OptionalIsSome { value: v.id },
                    v.trace.clone(),
                );
                if matches!(self.plan.types[value.0 as usize], TypeDef::Reference { .. }) {
                    return Ok(some);
                }
                let mut yes = self.branch_frame(f, 0)?;
                let no = self.branch_frame(f, 1)?;
                let inner = yes.push(
                    value,
                    Operation::OptionalGet { value: v.id },
                    v.trace.clone(),
                );
                let test = self.truthy(&mut yes, inner)?;
                Ok(f.push(
                    boolean,
                    Operation::If {
                        condition: some.id,
                        yes: Box::new(yes.arm(boolean, Some(test.id))),
                        no: Box::new(no.arm(boolean, Some(some.id))),
                    },
                    v.trace,
                ))
            }
            TypeDef::Bool => Ok(v),
            TypeDef::Number | TypeDef::String => {
                // abs(x) > 0 rejects NaN and both signed zeros.
                let op = if self.plan.types[v.ty.0 as usize] == TypeDef::Number {
                    Op::MathAbs
                } else {
                    Op::StringLength
                };
                let magnitude = self.library(f, op, TypeDef::Number, vec![v]);
                let zero = self.literal(
                    f,
                    TypeDef::Number,
                    Literal::Number {
                        value: Number::new(0.),
                    },
                );
                self.binary(f, magnitude, ">", zero)
            }
            TypeDef::Int => {
                let zero = self.literal(f, TypeDef::Int, Literal::Int { value: 0 });
                Ok(f.push(
                    boolean,
                    Operation::IntCompare {
                        op: Comparison::NotEqual,
                        left: v.id,
                        right: zero.id,
                    },
                    v.trace,
                ))
            }
            _ if self.always_true(v.ty) => {
                let mut yes = self.literal(f, TypeDef::Bool, Literal::Bool { value: true });
                yes.trace = v.trace;
                Ok(yes)
            }
            TypeDef::Opaque => Err(f.fail(UNKNOWN)),
            _ => Err(f.fail("unsupported truth value")),
        }
    }

    pub(super) fn logical(
        &mut self,
        f: &mut Frame,
        left: Value,
        expression: &'a LogicalExpression<'a>,
    ) -> Result<Value> {
        let op = expression.operator.as_str();
        let right = &expression.right;
        let span = expression.span;
        let truth = self.is_condition(f, span);
        let left = if truth { self.truthy(f, left)? } else { left };
        if op == "&&" && self.always_true(left.ty) {
            return self.expr(f, right);
        }
        if matches!(
            self.plan.types[left.ty.0 as usize],
            TypeDef::Reference { .. }
        ) {
            return Ok(left);
        }
        if op == "||" && self.only_null(left.ty) {
            return self.expr(f, right);
        }
        let condition = if op == "??" {
            if !matches!(
                self.plan.types[left.ty.0 as usize],
                TypeDef::Optional { .. }
            ) {
                return Ok(left);
            }
            f.push(
                self.ty(TypeDef::Bool),
                Operation::OptionalIsSome { value: left.id },
                left.trace.clone(),
            )
        } else {
            self.truthy(f, left.clone())?
        };
        let and = op == "&&";
        let mut evaluate = self.branch_frame(f, u32::from(!and))?;
        if op != "??" {
            self.narrow_wish(&mut evaluate, &expression.left, and)?;
        }
        evaluate.branch.extend(left.trace.iter().cloned());
        let mut trace = left.trace.clone();
        let null = self.admits_null(left.ty);
        let row = self.row_reference(left.ty);
        // One of two records can leave out optional fields that the other has.
        let record = !truth
            && !and
            && !self.is_row(&left)
            && matches!(self.graph.checked(&f.file, span)?, Ty::Record(_));
        let literal = record
            && matches!(
                right.get_inner_expression(),
                Expression::ObjectExpression(_)
            );
        let other = if truth {
            self.condition(&mut evaluate, right)?
        } else if self.undefined(f, right) {
            let ty = self.row_or_nothing(f, span, row)?;
            evaluate.push(ty, Operation::OptionalNone, Trace::new())
        } else if null && op == "??" || literal {
            let ty = self.row_or_nothing(f, span, row)?;
            let ty = self.with_fields(&f.file, ty, left.ty, &[])?;
            let ty = self.kept(f, right, ty)?;
            self.expected(&mut evaluate, right, ty)?
        } else {
            self.expr(&mut evaluate, right)?
        };
        trace.extend(other.trace.clone());
        let kept = match self.plan.types[left.ty.0 as usize] {
            TypeDef::Optional { value } => value,
            _ => left.ty,
        };
        let kept = self.nullable_payload(kept).unwrap_or(kept);
        let record = literal || record && kept != other.ty && !self.is_row(&other);
        let absent = and
            && matches!(self.plan.types[left.ty.0 as usize], TypeDef::Optional { value }
            if self.always_true(value));
        let ty = if (null && op != "||") || record || self.admits_null(other.ty) {
            let row = row.or_else(|| self.row_reference(other.ty));
            let ty = self.row_or_nothing(f, span, row)?;
            if and {
                ty
            } else {
                let ty = self.with_fields(&f.file, ty, left.ty, &[])?;
                self.with_fields(&f.file, ty, other.ty, &[])?
            }
        } else if absent {
            self.optional(other.ty)
        } else if and
            && matches!(
                self.plan.types[left.ty.0 as usize],
                TypeDef::Optional { .. }
            )
        {
            left.ty
        } else {
            other.ty
        };
        let (keep, mut allocations) = if op != "??" && !absent && left.ty == ty {
            let exit = Exit::Yield {
                value: Some(left.id),
            };
            (self.forwarding_arm(f, Some(ty), exit)?, left.allocations)
        } else {
            let mut keep = self.branch_frame(f, u32::from(and))?;
            let first = if and && null {
                self.falsy(&mut keep, left, ty)?
            } else if absent {
                keep.push(ty, Operation::OptionalNone, Trace::new())
            } else {
                let value = if op == "??"
                    && let TypeDef::Optional { value } = self.plan.types[left.ty.0 as usize]
                {
                    keep.push(value, Operation::OptionalGet { value: left.id }, left.trace)
                        .with_allocations(left.allocations)
                } else {
                    left
                };
                let place = expression.left.span();
                if record {
                    let value = self.present(&mut keep, value)?;
                    let left = expression.left.get_inner_expression().span();
                    let checked = self.graph.checked(&f.file, left)?.present().clone();
                    self.convert_checked_value(&mut keep, value, ty, Some(&checked))
                        .map_err(|error| self.locate(&f.file, place, error))?
                } else {
                    self.cast_value(&mut keep, value, ty, place)?
                }
            };
            (Box::new(keep.arm(ty, Some(first.id))), first.allocations)
        };
        let other = if record {
            let place = right.get_inner_expression().span();
            let checked = self.graph.checked(&f.file, place)?.clone();
            self.convert_checked_value(&mut evaluate, other, ty, Some(&checked))
                .map_err(|error| self.locate(&f.file, right.span(), error))?
        } else {
            self.cast_value(&mut evaluate, other, ty, right.span())?
        };
        if !f.pure {
            f.branch.extend(evaluate.branch.iter().cloned());
        }
        f.merge_bindings(&evaluate, self.graph.budget)?;
        allocations.merge(&other.allocations);
        let evaluate = Box::new(evaluate.arm(ty, Some(other.id)));
        let (yes, no) = if and {
            (evaluate, keep)
        } else {
            (keep, evaluate)
        };
        Ok(f.push(
            ty,
            Operation::If {
                condition: condition.id,
                yes,
                no,
            },
            trace,
        )
        .with_allocations(allocations))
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

    /// Lowers a `switch` as a statement.
    pub(super) fn switch(&mut self, f: &mut Frame, sw: &'a SwitchStatement<'a>) -> Result<()> {
        if self.selects_variant(f, sw)? {
            self.select_variant(f, sw, None)?;
            Ok(())
        } else {
            self.compare_cases(f, sw)
        }
    }

    /// Lowers a `switch` that ends a function. Gives the result of the function
    /// if each case ends in a `return` of its value and none goes on after it.
    pub(super) fn returned_switch(
        &mut self,
        f: &mut Frame,
        sw: &'a SwitchStatement<'a>,
    ) -> Result<Option<Value>> {
        fn returns(statements: &[Statement]) -> bool {
            match statements.last() {
                Some(Statement::ReturnStatement(r)) => r.argument.is_some(),
                Some(Statement::BlockStatement(b)) => returns(&b.body),
                _ => false,
            }
        }
        // A `break` in a loop or in another `switch` leaves only that one.
        fn breaks(st: &Statement) -> bool {
            match st {
                Statement::BreakStatement(_) => true,
                Statement::BlockStatement(b) => b.body.iter().any(breaks),
                Statement::IfStatement(i) => {
                    breaks(&i.consequent) || i.alternate.as_ref().is_some_and(breaks)
                }
                _ => false,
            }
        }
        if let Some(ty) = f.returns
            && sw.cases.iter().all(|case| returns(&case.consequent))
            && !sw
                .cases
                .iter()
                .any(|case| case.consequent.iter().any(breaks))
            && self.selects_variant(f, sw)?
        {
            let value = self.select_variant(f, sw, Some(ty))?;
            f.block.exit = Exit::Return {
                value: value.as_ref().map(|v| v.id),
            };
            return Ok(value);
        }
        self.switch(f, sw)?;
        Ok(None)
    }

    /// Whether there are cases, and each has statements of its own and names one
    /// variant of a tagged union by its tag.
    fn selects_variant(&self, f: &Frame, sw: &'a SwitchStatement<'a>) -> Result<bool> {
        let Expression::StaticMemberExpression(m) = sw.discriminant.get_inner_expression() else {
            return Ok(false);
        };
        let Ty::Union(variants) = self.graph.checked(&f.file, m.object.span())? else {
            return Ok(false);
        };
        let tag = m.property.name.as_str();
        let named = |case: &SwitchCase| {
            let Some(Expression::StringLiteral(s)) = &case.test else {
                return false;
            };
            !case.consequent.is_empty()
                && Ty::tagged_case(variants, tag, &crate::frontend::literal(s)).is_some()
        };
        Ok(!sw.cases.is_empty() && sw.cases.iter().all(named))
    }

    /// Lowers a `switch` on the tag of a union. With `result`, each case yields
    /// the value that its last statement returns.
    fn select_variant(
        &mut self,
        f: &mut Frame,
        sw: &'a SwitchStatement<'a>,
        result: Option<TypeId>,
    ) -> Result<Option<Value>> {
        let Expression::StaticMemberExpression(m) = sw.discriminant.get_inner_expression() else {
            unreachable!("the caller checked the discriminant");
        };
        let union = self.expr(f, &m.object)?;
        let variants =
            self.variants.get(&union.ty).cloned().ok_or_else(|| {
                self.plan_error(&f.file, sw.discriminant.span(), "expected a union")
            })?;
        let mut arms = Map::new();
        let mut trace = union.trace.clone();
        // No case sees what another one assigned.
        let (rows, env) = (f.rows.clone(), f.env.clone());
        for case in &sw.cases {
            let Some(Expression::StringLiteral(s)) = &case.test else {
                unreachable!("the caller checked the cases");
            };
            let name = crate::frontend::literal(s);
            // An argument of a helper can have fewer variants than its parameter.
            let Some(tag) = Ty::tagged_case(&variants, m.property.name.as_str(), &name) else {
                continue;
            };
            let tag = tag as u32;
            let mut arm = self.branch_frame(f, tag)?;
            arm.rows = rows.clone();
            arm.env = env.clone();
            arm.branch.extend(union.trace.clone());
            arm.exits.on_break = Some(arm.path.len());
            self.statements(&mut arm, &case.consequent)?;
            if let Some(ty) = result
                && let Exit::Return { value: Some(value) } = arm.block.exit
            {
                arm.block.result = Some(ty);
                arm.block.exit = Exit::Yield { value: Some(value) };
            } else if arm.block.exit == arm.leave(arm.path.len()) {
                arm.block.exit = Exit::Yield { value: None };
            }
            f.merge_bindings(&arm, self.graph.budget)?;
            some_reads(&mut trace, &arm.branch, &mut self.path_reads);
            arms.insert(tag, arm.into_arm());
        }
        // The type of a narrowed value excludes the variants without a case.
        for tag in 0..variants.len() as u32 {
            if let std::collections::btree_map::Entry::Vacant(place) = arms.entry(tag) {
                let mut arm = self.branch_frame(f, tag)?;
                arm.block.result = result;
                arm.block.exit = Exit::InvalidValue;
                place.insert(arm.into_arm());
            }
        }
        let op = Operation::Switch {
            value: union.id,
            arms,
            default: None,
        };
        // What follows runs only where no case left with a `throw`.
        f.branch.extend(trace.iter().cloned());
        if let Some(ty) = result {
            let value = f.push(ty, op, trace);
            Ok(Some(value.with_allocations(f.return_allocations.clone())))
        } else {
            f.effect(op);
            Ok(None)
        }
    }

    /// Lowers a `switch` that compares its value with each case in turn, in a
    /// block that each case leaves at its end. The statements of `default` come
    /// last. A case that shares them with `default` and has other cases after it
    /// goes to them directly, so the comparisons then have a block of their own.
    fn compare_cases(&mut self, f: &mut Frame, sw: &'a SwitchStatement<'a>) -> Result<()> {
        let value = self.expr(f, &sw.discriminant)?;
        f.branch.extend(value.trace.iter().cloned());
        let mut tests = self.branch_frame(f, 0)?;
        let end = tests.path.len();
        let mut after = f.branch.clone();
        let (groups, default) = crate::frontend::cases(sw);
        let jumps = default.is_some_and(|at| at + 1 < groups.len() && groups[at].len() > 1);
        let around = if jumps {
            let inner = self.branch_frame(&tests, 0)?;
            Some(std::mem::replace(&mut tests, inner))
        } else {
            None
        };
        // A case sees what the tests before it assigned, and not what another
        // case did. This has what the cases assigned.
        let mut cases: Option<Frame> = None;
        for (index, group) in groups.iter().enumerate() {
            let mut matched: Option<Value> = None;
            for test in group.iter().filter_map(|case| case.test.as_ref()) {
                matched = Some(
                    self.case_matches(&mut tests, matched, &value, test)
                        .map_err(|error| self.locate(&tests.file, test.span(), error))?,
                );
            }
            let Some(matched) = matched else {
                continue;
            };
            let arm = if default != Some(index) {
                let statements = &group[group.len() - 1].consequent;
                let arm = self.case_arm(&tests, end, statements)?;
                self.merge_case(&mut cases, &tests, &arm)?;
                arm
            } else if jumps {
                self.case_arm(&tests, tests.path.len(), &[])?
            } else {
                continue;
            };
            some_reads(&mut after, &arm.branch, &mut self.path_reads);
            let no = self.forwarding_arm(&tests, None, Exit::Yield { value: None })?;
            tests.effect(Operation::If {
                condition: matched.id,
                yes: Box::new(arm.into_arm()),
                no,
            });
        }
        some_reads(&mut after, &tests.branch, &mut self.path_reads);
        let mut block = if let Some(mut block) = around {
            some_reads(&mut block.branch, &tests.branch, &mut self.path_reads);
            block.merge_bindings(&tests, self.graph.budget)?;
            block.effect(Operation::Block {
                arm: Box::new(tests.into_arm()),
            });
            block
        } else {
            tests
        };
        if let Some(at) = default {
            let statements = &groups[at][groups[at].len() - 1].consequent;
            let arm = self.case_arm(&block, end, statements)?;
            some_reads(&mut after, &arm.branch, &mut self.path_reads);
            self.merge_case(&mut cases, &block, &arm)?;
            block.effect(Operation::Block {
                arm: Box::new(arm.into_arm()),
            });
        }
        if let Some(cases) = cases {
            block.merge_bindings(&cases, self.graph.budget)?;
        }
        f.merge_bindings(&block, self.graph.budget)?;
        f.branch = after;
        f.effect(Operation::Block {
            arm: Box::new(block.into_arm()),
        });
        Ok(())
    }

    /// Adds what a case of `block` assigned to what the cases before it did.
    fn merge_case(&mut self, cases: &mut Option<Frame>, block: &Frame, arm: &Frame) -> Result<()> {
        let mut all = match cases.take() {
            Some(all) => all,
            None => self.branch_frame(block, 0)?,
        };
        all.merge_bindings(arm, self.graph.budget)?;
        *cases = Some(all);
        Ok(())
    }

    /// Lowers the statements of a case that ends by leaving the block whose
    /// path has `end` entries.
    fn case_arm(
        &mut self,
        block: &Frame,
        end: usize,
        statements: &'a [Statement<'a>],
    ) -> Result<Frame> {
        let mut arm = self.branch_frame(block, 0)?;
        arm.exits.on_break = Some(end);
        self.statements(&mut arm, statements)?;
        if !arm.ended() {
            arm.block.exit = arm.leave(end);
        }
        Ok(arm)
    }

    /// Whether `value` equals that of `test`, or a case before it that shares
    /// its statements matched. The test runs only where none of those did.
    fn case_matches(
        &mut self,
        f: &mut Frame,
        earlier: Option<Value>,
        value: &Value,
        test: &'a Expression<'a>,
    ) -> Result<Value> {
        let Some(earlier) = earlier else {
            let equal = self.equal(f, value.clone(), test)?;
            f.branch.extend(equal.trace.iter().cloned());
            return Ok(equal);
        };
        let mut later = self.branch_frame(f, 1)?;
        let equal = self.equal(&mut later, value.clone(), test)?;
        f.merge_bindings(&later, self.graph.budget)?;
        later.branch.extend(equal.trace.iter().cloned());
        some_reads(&mut f.branch, &later.branch, &mut self.path_reads);
        let mut trace = earlier.trace.clone();
        some_reads(&mut trace, &equal.trace, &mut self.path_reads);
        let yes = Exit::Yield {
            value: Some(earlier.id),
        };
        let op = Operation::If {
            condition: earlier.id,
            yes: self.forwarding_arm(f, Some(earlier.ty), yes)?,
            no: Box::new(later.arm(equal.ty, Some(equal.id))),
        };
        Ok(f.push(earlier.ty, op, trace))
    }

    /// Lowers statements in their order.
    pub(super) fn statements(
        &mut self,
        f: &mut Frame,
        statements: &'a [Statement<'a>],
    ) -> Result<()> {
        for st in statements {
            if f.ended() {
                return Err(self.plan_error(&f.file, st.span(), UNREACHABLE));
            }
            self.statement(f, st)?;
        }
        Ok(())
    }
}

/// Adds the reads of `branch`, which were made on some of the paths to a place.
/// Notes in `paths` those whose label is known otherwise.
pub(super) fn some_reads(reads: &mut Trace, branch: &Trace, paths: &mut Set<flow::ReadPlace>) {
    for mut read in branch.difference(reads).cloned().collect::<Vec<_>>() {
        if !read.dynamic {
            paths.insert(read.place());
        }
        Rc::make_mut(&mut read).dynamic = true;
        reads.insert(read);
    }
}
