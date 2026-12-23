//! A query receives the caller's argument and returns the fields the reader
//! declared. Each side assigns its own record positions.

use super::*;

/// The translation between two checked declarations, in destination order.
#[derive(Clone, Debug)]
pub enum Translation {
    Copy,
    Optional(Box<Self>),
    // The provider omits the column itself when the value is absent.
    OptionalColumn(Box<Self>),
    Array(Box<Self>),
    Record(Vec<Column>),
    /// The translation of each case. Both sides give a case the same tag.
    Union(PlanTable<u32, Self>),
}

#[derive(Clone, Debug)]
pub struct Column {
    pub source: u32,
    pub target: u32,
    pub optional: bool,
    pub value: Translation,
}

impl Translation {
    /// A projection can retain direct-copy evidence only when it leaves the
    /// original scalar or scalar array intact.
    pub fn direct(&self) -> bool {
        match self {
            Self::Copy => true,
            Self::Array(value) => value.direct(),
            Self::Union(cases) => cases.values().all(Self::direct),
            Self::Optional(_) | Self::OptionalColumn(_) | Self::Record(_) => false,
        }
    }
}

/// A named value is one column. A keyed output can also expose its columns
/// directly as the fields of each requested record.
#[derive(Clone, Debug)]
pub struct MemberResult {
    pub view: ViewId,
    pub sequence: bool,
    pub wrap: bool,
    pub column: Option<FieldId>,
    pub value: Translation,
}

#[derive(Clone, Debug)]
pub struct MemberQuery {
    pub argument: Translation,
    pub result: MemberResult,
}

impl MemberResult {
    /// Pin the identity of the columns used by this projection across upgrades.
    pub fn selects(&self, field: FieldId) -> bool {
        match (&self.column, &self.value) {
            (Some(column), _) => *column == field,
            (None, Translation::Record(fields)) => fields.iter().any(|c| c.source == field.0),
            _ => false,
        }
    }
}

impl PlanSchema<'_> {
    pub fn inherits_query(
        &self,
        contract: &ContractQuery,
        provider: &PlanSchema<'_>,
        supplied: &ContractQuery,
    ) -> bool {
        let ([want], [have]) = (
            contract.parameters.as_slice(),
            supplied.parameters.as_slice(),
        ) else {
            return false;
        };
        let mut budget = 65_536;
        supplied.name.accepts(&contract.name)
            && want.source == ParameterSource::Caller
            && have.source == ParameterSource::Caller
            && translate(self, want.ty, provider, have.ty, 0, &mut budget).is_some()
            && translate(provider, have.ty, self, want.ty, 0, &mut budget).is_some()
            && translate(
                self,
                contract.row_type,
                provider,
                supplied.row_type,
                0,
                &mut budget,
            )
            .is_some()
    }
}

impl VerifiedPlan<'_> {
    pub fn member_query(
        &self,
        contract: &ContractQuery,
        provider: &VerifiedPlan<'_>,
    ) -> Option<MemberQuery> {
        let [required] = contract.parameters.as_slice() else {
            return None;
        };
        if !matches!(required.source, ParameterSource::Caller) {
            return None;
        }
        let result = self.member_result(&contract.name, contract.row_type, provider)?;
        let query = &provider.queries[&provider.views[&result.view].query];
        let mut parameters = query
            .parameters
            .iter()
            .filter(|p| matches!(p.source, ParameterSource::Caller));
        let parameter = parameters.next()?;
        if parameters.next().is_some() {
            return None;
        }
        let argument = translate(provider, parameter.ty, self, required.ty, 0, &mut 65_536)?;
        // A caller may use the full declared argument. Check both directions
        // so an independently published query cannot silently ignore a key.
        translate(self, required.ty, provider, parameter.ty, 0, &mut 65_536)?;
        Some(MemberQuery { argument, result })
    }

    /// A plain array field cannot stand in for a method that needs a caller.
    /// The optional wrapper belongs to the reader when the export is required.
    pub fn array_result(
        &self,
        field: &ContractField,
        provider: &VerifiedPlan<'_>,
    ) -> Option<MemberResult> {
        let ty = self.array_type(field)?;
        let mut shape = self
            .member_result(&field.name, field.ty.ty, provider)
            .or_else(|| {
                (field.ty.ty != ty)
                    .then(|| self.member_result(&field.name, ty, provider))
                    .flatten()
            })
            .or_else(|| {
                // A singleton array in a plan without record names can still
                // satisfy the existing positional contract. Never retry a failed
                // named match positionally.
                if !self.interface.record_names.is_empty()
                    && !provider.interface.record_names.is_empty()
                {
                    return None;
                }
                let mut outputs = provider
                    .interface
                    .outputs
                    .iter()
                    .filter(|(_, o)| o.name.accepts(&field.name));
                let (&view, output) = outputs.next()?;
                let column = output.fields.values().next()?;
                (outputs.next().is_none()
                    && !provider.interface.sequences.contains(&view)
                    && output.fields.len() == 1
                    && (!column.ty.optional || field.ty.ty != ty)
                    && column.name.accepts(&field.name)
                    && self.accepts_export(ty, provider, column.ty.ty))
                .then_some(MemberResult {
                    view,
                    sequence: false,
                    wrap: false,
                    column: Some(column.field),
                    value: if column.ty.optional {
                        Translation::OptionalColumn(Box::new(Translation::Copy))
                    } else {
                        Translation::Copy
                    },
                })
            })?;
        shape.wrap = field.ty.ty != ty
            && (shape.sequence
                || !matches!(
                    shape.value,
                    Translation::Optional(_) | Translation::OptionalColumn(_)
                ));
        let query = &provider.queries[&provider.views[&shape.view].query];
        (!query
            .parameters
            .iter()
            .any(|p| p.source == ParameterSource::Caller))
        .then_some(shape)
    }

    pub(super) fn forwarded_field(
        &self,
        required: &ContractField,
        provider: &VerifiedPlan<'_>,
        supplied: &ContractField,
    ) -> bool {
        if self.array_type(required).is_some()
            && !self.interface.record_names.is_empty()
            && !provider.interface.record_names.is_empty()
        {
            translate(
                self,
                required.ty.ty,
                provider,
                supplied.ty.ty,
                0,
                &mut 65_536,
            )
            .is_some()
        } else {
            self.accepts_export(required.ty.ty, provider, supplied.ty.ty)
        }
    }

    pub fn array_type(&self, field: &ContractField) -> Option<TypeId> {
        let ty = match self.types[field.ty.ty.0 as usize] {
            TypeDef::Optional { value } => value,
            _ => field.ty.ty,
        };
        matches!(self.types[ty.0 as usize], TypeDef::Array { .. }).then_some(ty)
    }

    pub fn member_result(
        &self,
        name: &ExportName,
        ty: TypeId,
        provider: &VerifiedPlan<'_>,
    ) -> Option<MemberResult> {
        let mut matches = provider
            .interface
            .outputs
            .iter()
            .filter(|(_, out)| out.name.accepts(name));
        let (&view, output) = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        let sequence = provider.interface.sequences.contains(&view);
        let ty = if sequence {
            let TypeDef::Array { element } = self.types[ty.0 as usize] else {
                return None;
            };
            element
        } else {
            ty
        };
        let mut budget = 65_536;
        if output.fields.len() == 1
            && let Some(field) = output.fields.values().next()
            && field.name.accepts(name)
            && (!field.ty.optional || matches!(self.types[ty.0 as usize], TypeDef::Optional { .. }))
            && let Some(value) =
                translate(self, ty, provider, field.ty.ty, 0, &mut budget).or_else(|| {
                    let TypeDef::Optional { value } = self.types[ty.0 as usize] else {
                        return None;
                    };
                    if sequence
                        || !field.ty.optional
                        || !matches!(self.types[value.0 as usize], TypeDef::Array { .. })
                    {
                        return None;
                    }
                    Some(Translation::OptionalColumn(Box::new(translate(
                        self,
                        value,
                        provider,
                        field.ty.ty,
                        0,
                        &mut budget,
                    )?)))
                })
        {
            return Some(MemberResult {
                view,
                sequence,
                wrap: false,
                column: Some(field.field),
                value,
            });
        }
        if !sequence {
            return None;
        }
        let TypeDef::Record { fields } = &self.types[ty.0 as usize] else {
            return None;
        };
        let names = self.interface.record_names.get(&ty)?;
        let mut columns = Vec::new();
        for (&target, required) in fields {
            budget = budget.checked_sub(output.fields.len())?;
            let mut fields = output.fields.values().filter(|f| {
                f.name.current == names[target as usize]
                    || f.name.former.contains(&names[target as usize])
            });
            let field = fields.next()?;
            if fields.next().is_some() || field.ty.optional && !required.optional {
                return None;
            }
            columns.push(Column {
                source: field.field.0,
                target,
                optional: required.optional,
                value: translate(self, required.ty, provider, field.ty.ty, 1, &mut budget)?,
            });
        }
        Some(MemberResult {
            view,
            sequence,
            wrap: false,
            column: None,
            value: Translation::Record(columns),
        })
    }
}

// Type graphs can share subtrees. Bound the expanded translation as well
// as its depth, including the work of looking up a name in a wide record.
fn translate(
    target: &PlanSchema<'_>,
    to: TypeId,
    source: &PlanSchema<'_>,
    from: TypeId,
    depth: usize,
    budget: &mut usize,
) -> Option<Translation> {
    if depth >= 32 {
        return None;
    }
    *budget = budget.checked_sub(1)?;
    match (&target.types[to.0 as usize], &source.types[from.0 as usize]) {
        (TypeDef::Record { fields: required }, TypeDef::Record { fields: provided }) => {
            let target_names = target.interface.record_names.get(&to)?;
            let source_names = source.interface.record_names.get(&from)?;
            let mut columns = Vec::new();
            for (&dest, field) in required {
                *budget = budget.checked_sub(source_names.len())?;
                let index = source_names
                    .iter()
                    .position(|name| name == &target_names[dest as usize])?
                    as u32;
                let supplied = &provided[&index];
                if supplied.optional && !field.optional {
                    return None;
                }
                columns.push(Column {
                    source: index,
                    target: dest,
                    optional: field.optional,
                    value: translate(target, field.ty, source, supplied.ty, depth + 1, budget)?,
                });
            }
            Some(Translation::Record(columns))
        }
        (TypeDef::Array { element: a }, TypeDef::Array { element: b }) => Some(Translation::Array(
            Box::new(translate(target, *a, source, *b, depth + 1, budget)?),
        )),
        (TypeDef::Optional { value: a }, TypeDef::Optional { value: b }) => {
            Some(Translation::Optional(Box::new(translate(
                target,
                *a,
                source,
                *b,
                depth + 1,
                budget,
            )?)))
        }
        // The type of a plain case tells it from the others, as `null` from a
        // record. Two cases that need names could have changed places.
        (TypeDef::Union { cases: a }, TypeDef::Union { cases: b }) => {
            if !a.keys().eq(b.keys()) {
                return None;
            }
            let cases = a
                .iter()
                .zip(b.values())
                .map(|((&tag, &a), &b)| {
                    Some((tag, translate(target, a, source, b, depth + 1, budget)?))
                })
                .collect::<Option<PlanTable<_, _>>>()?;
            let named = cases.values().filter(|case| !case.direct()).count();
            (named < 2).then_some(Translation::Union(cases))
        }
        // These shapes need their own name and identity translation.
        // Ordinal equality alone cannot establish a record's meaning.
        (
            TypeDef::Map { .. }
            | TypeDef::Set { .. }
            | TypeDef::Row { .. }
            | TypeDef::Union { .. }
            | TypeDef::Signature { .. }
            | TypeDef::Available { .. }
            | TypeDef::Reference { .. },
            _,
        ) => None,
        _ => target
            .accepts_export(to, source, from)
            .then_some(Translation::Copy),
    }
}
