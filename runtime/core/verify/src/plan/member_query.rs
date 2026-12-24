//! A query receives the caller's argument and returns the fields the reader
//! declared. Each side assigns its own record positions.

use super::*;

/// The translation between two checked declarations, in destination order.
#[derive(Clone, Debug)]
pub enum Translation {
    Copy,
    Optional(Box<Self>),
    // The reader allows a missing value, which the type of the provider does not
    // state: the provider omits the column itself, or always has a value.
    OptionalColumn(Box<Self>),
    Array(Box<Self>),
    // The keys are copied. Only the values can hold fields to select.
    Map(Box<Self>),
    Record(Vec<MemberColumn>),
    /// The translation of each case. Both sides give a case the same tag.
    Union(PlanTable<u32, Self>),
}

#[derive(Clone, Debug)]
pub struct MemberColumn {
    pub source: u32,
    pub target: u32,
    pub optional: bool,
    pub value: Translation,
}

impl Translation {
    /// A projection can retain direct-copy evidence only when it leaves the
    /// original value intact.
    pub fn direct(&self) -> bool {
        match self {
            Self::Copy => true,
            Self::Array(value) => value.direct(),
            Self::Union(cases) => cases.values().all(Self::direct),
            Self::Optional(_) | Self::OptionalColumn(_) | Self::Map(_) | Self::Record(_) => false,
        }
    }

    /// Whether the reader gets a record with fields selected by name, so that the
    /// value is a new one.
    pub fn selects_fields(&self) -> bool {
        match self {
            Self::Copy => false,
            Self::Record(_) => true,
            Self::Array(value)
            | Self::Map(value)
            | Self::Optional(value)
            | Self::OptionalColumn(value) => value.selects_fields(),
            Self::Union(cases) => cases.values().any(Self::selects_fields),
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
    /// Whether a value of the provider's type supplies every field that this
    /// plan's type names. A read through the pair drops the other fields.
    pub fn reads_type(&self, wanted: TypeId, provider: &PlanSchema<'_>, supplied: TypeId) -> bool {
        Match::new(self, provider)
            .translate(wanted, supplied, 0)
            .is_some()
    }

    fn names(&self, record: TypeId) -> Option<&Vec<Text>> {
        self.interface.record_names.get(&record)
    }

    fn names_records(&self, provider: &PlanSchema<'_>) -> bool {
        !self.interface.record_names.is_empty() && !provider.interface.record_names.is_empty()
    }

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
        let mut types = Match::new(self, provider);
        supplied.name.accepts(&contract.name)
            && want.source == ParameterSource::Caller
            && have.source == ParameterSource::Caller
            // `member_query` refuses such an argument at the provider.
            && !self.holds_instance(want.ty, None)
            && types.translate(want.ty, have.ty, 0).is_some()
            && types
                .translate(contract.row_type, supplied.row_type, 0)
                .is_some()
            && types.reversed().translate(have.ty, want.ty, 0).is_some()
    }

    pub fn member_query(
        &self,
        contract: &ContractQuery,
        provider: &PlanSchema<'_>,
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
        // The provider's query has no access to an instance its caller names.
        if self.holds_instance(required.ty, None) {
            return None;
        }
        let mut types = Match::new(provider, self);
        let argument = types.translate(parameter.ty, required.ty, 0)?;
        // A caller may use the full declared argument. Check both directions
        // so an independently published query cannot silently ignore a key.
        types.reversed().translate(required.ty, parameter.ty, 0)?;
        Some(MemberQuery { argument, result })
    }

    /// Whether the provider's column has exactly the shape the reader states.
    /// An optional wrapper can belong to the reader alone.
    pub fn copies_field(&self, field: &ContractField, provider: &PlanSchema<'_>) -> bool {
        self.array_type(field).is_none()
            && provider.interface.outputs.iter().any(|(view, out)| {
                !provider.interface.sequences.contains(view)
                    && out.name.accepts(&field.name)
                    && out.fields.values().any(|column| {
                        column.name.accepts(&field.name)
                            && [field.ty.ty, self.present_type(field)]
                                .iter()
                                .any(|&ty| self.accepts_export(ty, provider, column.ty.ty))
                    })
            })
    }

    /// Resolves a field that the reader declares as an array.
    pub fn array_result(
        &self,
        field: &ContractField,
        provider: &PlanSchema<'_>,
    ) -> Option<MemberResult> {
        self.array_type(field)?;
        self.field_result(field, provider)
    }

    /// Resolves an array, or a value from which the reader selects fields by
    /// name (DATA-34). A caller copies any other value whole when
    /// [`Self::copies_field`] accepts it.
    ///
    /// A plain array field cannot stand in for a method that needs a caller.
    /// The optional wrapper belongs to the reader when the export is required.
    pub fn field_result(
        &self,
        field: &ContractField,
        provider: &PlanSchema<'_>,
    ) -> Option<MemberResult> {
        let ty = self.present_type(field);
        let array = self.array_type(field).is_some();
        if self.copies_field(field, provider) {
            return None;
        }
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
                if !array || self.names_records(provider) {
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
        ((array || !shape.sequence)
            && !query
                .parameters
                .iter()
                .any(|p| p.source == ParameterSource::Caller))
        .then_some(shape)
    }

    pub(super) fn forwarded_field(
        &self,
        required: &ContractField,
        provider: &PlanSchema<'_>,
        supplied: &ContractField,
    ) -> bool {
        self.reads_type(required.ty.ty, provider, supplied.ty.ty)
            || (self.array_type(required).is_none() || !self.names_records(provider))
                && self.accepts_export(required.ty.ty, provider, supplied.ty.ty)
    }

    fn present_type(&self, field: &ContractField) -> TypeId {
        match self.types[field.ty.ty.0 as usize] {
            TypeDef::Optional { value } => value,
            _ => field.ty.ty,
        }
    }

    pub fn array_type(&self, field: &ContractField) -> Option<TypeId> {
        let ty = self.present_type(field);
        matches!(self.types[ty.0 as usize], TypeDef::Array { .. }).then_some(ty)
    }

    pub fn member_result(
        &self,
        name: &ExportName,
        ty: TypeId,
        provider: &PlanSchema<'_>,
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
        let mut types = Match::new(self, provider);
        if output.fields.len() == 1
            && let Some(field) = output.fields.values().next()
            && field.name.accepts(name)
            && (!field.ty.optional || matches!(self.types[ty.0 as usize], TypeDef::Optional { .. }))
            && let Some(value) = types.translate(ty, field.ty.ty, 0).or_else(|| {
                let TypeDef::Optional { value } = self.types[ty.0 as usize] else {
                    return None;
                };
                if sequence
                    || !field.ty.optional
                    || !matches!(
                        self.types[value.0 as usize],
                        TypeDef::Array { .. }
                            | TypeDef::Record { .. }
                            | TypeDef::Map { .. }
                            | TypeDef::Union { .. }
                    )
                {
                    return None;
                }
                let value = types.translate(value, field.ty.ty, 0)?;
                Some(Translation::OptionalColumn(Box::new(value)))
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
            types.charge(output.fields.len())?;
            let mut fields = output.fields.values().filter(|f| {
                f.name.current == names[target as usize]
                    || f.name.former.contains(&names[target as usize])
            });
            let field = fields.next()?;
            if fields.next().is_some() {
                return None;
            }
            columns.push(MemberColumn {
                source: field.field.0,
                target,
                optional: required.optional,
                value: types.field(required, &field.ty, 1)?,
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

/// Compares the types of a reader with those of a provider.
struct Match<'a> {
    target: &'a PlanSchema<'a>,
    source: &'a PlanSchema<'a>,
    // Type graphs can share subtrees. This bounds the expanded translation,
    // including the work of looking up a name in a wide record.
    entries: usize,
    // Every value that is copied whole draws on one budget. A pair that was
    // accepted is not compared again.
    budget: schema::Budget,
    whole: TypePairs,
}

impl<'a> Match<'a> {
    fn new(target: &'a PlanSchema<'a>, source: &'a PlanSchema<'a>) -> Self {
        Self {
            target,
            source,
            entries: 65_536,
            budget: Default::default(),
            whole: TypePairs::new(),
        }
    }

    /// Compares in the other direction with what is left of both limits.
    fn reversed(self) -> Self {
        Self {
            target: self.source,
            source: self.target,
            whole: TypePairs::new(),
            ..self
        }
    }

    fn charge(&mut self, entries: usize) -> Option<()> {
        self.entries = self.entries.checked_sub(entries)?;
        Some(())
    }

    fn copy(&mut self, to: TypeId, from: TypeId) -> Option<Translation> {
        let (target, source) = (self.target.plan, self.source.plan);
        let same = imports::compatible_unless(
            &mut self.whole,
            &self.budget,
            (target, to),
            (source, from),
            true,
        );
        if !matches!(same, Ok(true)) {
            // A failed search leaves pairs that it did not finish.
            self.whole = TypePairs::new();
            return None;
        }
        Some(Translation::Copy)
    }

    /// Translates one field of a record. A field that is left out reads like one
    /// that holds `undefined`, so `tag?: string` and `tag: string | undefined`
    /// can stand for each other.
    fn field(&mut self, to: &FieldType, from: &FieldType, depth: usize) -> Option<Translation> {
        let inner = |plan: &PlanSchema<'_>, ty: TypeId| match plan.types[ty.0 as usize] {
            TypeDef::Optional { value } => Some(value),
            _ => None,
        };
        let supplied = match (inner(self.target, to.ty), inner(self.source, from.ty)) {
            (None, Some(value)) if to.optional && !from.optional => value,
            (None, _) if from.optional && !to.optional => return None,
            _ => from.ty,
        };
        self.translate(to.ty, supplied, depth)
    }

    fn translate(&mut self, to: TypeId, from: TypeId, depth: usize) -> Option<Translation> {
        if depth >= 32 {
            return None;
        }
        self.charge(1)?;
        let (target, source) = (self.target, self.source);
        match (&target.types[to.0 as usize], &source.types[from.0 as usize]) {
            (TypeDef::Record { fields: required }, TypeDef::Record { fields: provided }) => {
                let (target_names, source_names) = match (target.names(to), source.names(from)) {
                    (Some(ours), Some(theirs)) => (ours, theirs),
                    // A tuple has no names. It is matched whole.
                    (None, None) if target.names_records(source) => {
                        for (a, b) in required.values().zip(provided.values()) {
                            self.translate(a.ty, b.ty, depth + 1)?;
                        }
                        return self.copy(to, from);
                    }
                    _ => return None,
                };
                let mut columns = Vec::new();
                for (&dest, field) in required {
                    self.charge(source_names.len())?;
                    let index = source_names
                        .iter()
                        .position(|name| name == &target_names[dest as usize])?
                        as u32;
                    columns.push(MemberColumn {
                        source: index,
                        target: dest,
                        optional: field.optional,
                        value: self.field(field, &provided[&index], depth + 1)?,
                    });
                }
                Some(Translation::Record(columns))
            }
            (TypeDef::Array { element: a }, TypeDef::Array { element: b }) => {
                let element = self.translate(*a, *b, depth + 1)?;
                Some(Translation::Array(Box::new(element)))
            }
            (TypeDef::Optional { value: a }, TypeDef::Optional { value: b }) => {
                let value = self.translate(*a, *b, depth + 1)?;
                Some(Translation::Optional(Box::new(value)))
            }
            // A whole field has its own rule in `member_result`.
            (TypeDef::Optional { value }, _) if depth > 0 => {
                let value = self.translate(*value, from, depth + 1)?;
                Some(Translation::OptionalColumn(Box::new(value)))
            }
            // Two keys that differ only in a dropped field would become one.
            (TypeDef::Map { key: a, value: x }, TypeDef::Map { key: b, value: y }) => {
                self.translate(*a, *b, depth + 1)?;
                self.copy(*a, *b)?;
                let value = self.translate(*x, *y, depth + 1)?;
                Some(Translation::Map(Box::new(value)))
            }
            (TypeDef::Set { element: a }, TypeDef::Set { element: b }) => {
                self.translate(*a, *b, depth + 1)?;
                self.copy(*a, *b)
            }
            // The contract of an instance names its members in both plans.
            (
                TypeDef::Reference {
                    kind: RefKind::Instance { .. },
                },
                _,
            ) => self.copy(to, from),
            // The type of a plain case tells it from the others, as `null` from
            // a record. A plan does not state the tag of a case, so with a
            // second record a field added to one could make it match the other.
            // Such a union is matched whole.
            (TypeDef::Union { cases: a }, TypeDef::Union { cases: b }) => {
                if !a.keys().eq(b.keys()) {
                    return None;
                }
                let mut cases = PlanTable::new();
                for ((&tag, &a), &b) in a.iter().zip(b.values()) {
                    cases.insert(tag, self.translate(a, b, depth + 1)?);
                }
                if cases.values().filter(|case| !case.direct()).count() == 1 {
                    return Some(Translation::Union(cases));
                }
                self.copy(to, from)
            }
            // These shapes need their own identity translation. Equal numbers in
            // two plans do not name the same column.
            (
                TypeDef::Row { .. }
                | TypeDef::Union { .. }
                | TypeDef::Signature { .. }
                | TypeDef::Available { .. }
                | TypeDef::Reference { .. },
                _,
            ) => None,
            _ => self.copy(to, from),
        }
    }
}
