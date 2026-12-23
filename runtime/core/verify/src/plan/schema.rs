//! Type graph, row layout, and constant checks.

use std::cell::Cell;

use super::{facts::Facts, reasons::*, *};

pub(super) type Fields = PlanTable<FieldId, FieldType>;

/// The units that the checks of one plan can use (CORE-30).
const BUDGET: usize = 1_048_576;

/// Returns the units for comparing that many entries of a table, or for
/// reading that many bytes of text.
pub(super) const fn scan_work(entries: usize) -> usize {
    entries / 32
}

/// Retains the ABI limit signal even if schema construction fails.
#[derive(Default)]
pub(super) struct Budget {
    exceeded: Cell<bool>,
    used: Cell<usize>,
}

impl Budget {
    /// Charges dereferenced entries before following a shared declaration.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub fn charge(&self, entries: usize) -> Check {
        let used = self.used.get();
        self.limit(entries <= BUDGET - used)?;
        self.used.set(used + entries);
        Ok(())
    }

    /// Records a resource refusal at the check that exhausted the budget.
    pub fn limit(&self, within: bool) -> Check {
        if !within {
            self.exceeded.set(true);
            return Err(SizeLimit);
        }
        Ok(())
    }

    #[cfg(test)]
    pub fn used(&self) -> usize {
        self.used.get()
    }

    /// Preserves a limit refusal when the section checks omit rule details.
    pub fn rejection(&self, failure: impl Into<PlanRejection>) -> PlanRejection {
        if self.exceeded.get() {
            PlanRejection::SizeLimit
        } else {
            failure.into()
        }
    }
}

pub(super) fn contract(plan: &ExecutablePlan, id: InterfaceId) -> Check<&MinimumInterface> {
    plan.interface
        .requires
        .get(&id)
        .or_else(|| plan.interface.provides.get(&id))
        .ok_or(UnknownInterface(id))
}

pub(super) struct Schema<'a> {
    pub predecessor: bool,
    pub budget: &'a Budget,
    pub callers: Vec<Vec<FunctionId>>,
    pub member_reads: Vec<bool>,
    pub role_reads: Vec<bool>,
    pub role_query: Cell<bool>,
    pub runtime_reads: Vec<Cell<bool>>,
    pub parameter_reads: Vec<Cell<u64>>,
    pub imports: PlanMap<PlanHash, &'a ExecutablePlan>,
    pub plan: &'a ExecutablePlan,
    relations_by_row: Vec<Vec<RelationId>>,
    unstorable_types: Vec<Option<TypeId>>,
    reference_types: Vec<bool>,
    library_types: Vec<bool>,
    nested_fields: PlanMap<(TypeId, FieldId), &'a FieldType>,
    grouped: PlanSet<QueryId>,
    states: Vec<Vec<&'a PlanTable<ParameterId, InputId>>>,
    /// The number of fields that a value of each record or row type must have.
    required_fields: Vec<usize>,
    pub facts: Facts<'a>,
}

/// The fields of a record or row type.
pub(super) enum RecordFields<'a> {
    Record(&'a PlanTable<u32, FieldType>),
    Row(&'a Fields),
}

impl RecordFields<'_> {
    pub fn len(&self) -> usize {
        match self {
            Self::Record(fields) => fields.len(),
            Self::Row(fields) => fields.len(),
        }
    }

    pub fn get(&self, id: u32) -> Option<&FieldType> {
        match self {
            Self::Record(fields) => fields.get(&id),
            Self::Row(fields) => fields.get(&FieldId(id)),
        }
    }
}

impl<'a> Schema<'a> {
    pub(super) fn member_record(&self, id: TypeId) -> Check {
        let (role, subject) = match self.ty(id)? {
            TypeDef::Record { fields } if fields.len() == 2 => (fields.get(&0), fields.get(&1)),
            TypeDef::Row { fields } if fields.len() == 2 => {
                (fields.get(&FieldId(0)), fields.get(&FieldId(1)))
            }
            _ => return Err(InvalidBinding),
        };
        let role = role.ok_or(InvalidBinding)?;
        let subject = subject.ok_or(InvalidBinding)?;
        require(
            !role.optional
                && subject.optional
                && role.requires_integrity.is_none()
                && subject.requires_integrity.is_none()
                && *self.ty(role.ty)? == viewer_role_type()
                && matches!(self.ty(subject.ty)?, TypeDef::Principal),
            InvalidBinding,
        )
    }

    pub fn new(
        plan: &'a ExecutablePlan,
        imports: Vec<(PlanHash, &'a ExecutablePlan)>,
        budget: &'a Budget,
        predecessor: bool,
    ) -> Check<Self> {
        // Relation order says nothing about row type order. Build the index
        // in bulk, then check every declaration against its selected type.
        let mut nested_fields = Vec::new();
        for relation in plan.relations.values() {
            for (&field, slot) in &relation.fields {
                if slot.nested_path.is_some() {
                    nested_fields.push(((relation.row_type, field), &slot.ty));
                }
            }
        }
        let mut schema = Self {
            predecessor,
            budget,
            callers: vec![Vec::new(); plan.functions.len()],
            member_reads: vec![false; plan.functions.len()],
            role_reads: vec![false; plan.functions.len()],
            role_query: Cell::new(false),
            runtime_reads: vec![Cell::new(false); plan.functions.len()],
            parameter_reads: vec![Cell::new(0); plan.functions.len()],
            imports: PlanMap::from_entries(imports),
            plan,
            relations_by_row: vec![Vec::new(); plan.types.len()],
            unstorable_types: vec![None; plan.types.len()],
            reference_types: vec![false; plan.types.len()],
            library_types: vec![false; plan.types.len()],
            nested_fields: PlanMap::from_entries(nested_fields),
            grouped: PlanSet::new(),
            states: vec![Vec::new(); plan.functions.len()],
            required_fields: vec![0; plan.types.len()],
            facts: Facts::new(plan, budget, predecessor)?,
        };
        let mut grouped = Vec::new();
        for (&id, relation) in &plan.relations {
            // Out-of-range declarations fail at their normal validation step.
            if let Some(rows) = schema
                .relations_by_row
                .get_mut(relation.row_type.0 as usize)
            {
                rows.push(id);
            }
            if let RelationSource::Derived {
                query,
                kind: DerivedKind::Grouped,
                ..
            } = relation.source
            {
                grouped.push(query);
            }
            for (&field, slot) in &relation.fields {
                if slot.nested_path.is_some() {
                    require(
                        schema
                            .nested_fields
                            .get(&(relation.row_type, field))
                            .copied()
                            == Some(&slot.ty),
                        InvalidFieldLayout,
                    )?;
                }
            }
        }
        schema.grouped = grouped.into_iter().collect();
        for handler in plan.handlers.values() {
            if let Some(states) = schema.states.get_mut(handler.function.0 as usize) {
                states.push(&handler.state);
            }
        }
        let mut heights = vec![None; plan.types.len()];
        let mut ordered = Vec::with_capacity(plan.types.len());
        for (index, ty) in plan.types.iter().enumerate() {
            schema.type_height(TypeId(index as u32), 0, &mut heights, &mut ordered)?;
            let mut required = 0;
            let mut field_type = |field: &FieldType| {
                required += usize::from(!field.optional);
                schema.field_type(field)
            };
            match ty {
                TypeDef::Record { fields } => fields.values().try_for_each(&mut field_type)?,
                TypeDef::Row { fields } => fields.values().try_for_each(&mut field_type)?,
                TypeDef::Reference { kind } => schema.reference_kind(kind)?,
                TypeDef::Vector {
                    source: VectorSource::Effect { sink },
                } => {
                    schema.effect(*sink)?;
                }
                TypeDef::Vector {
                    source: VectorSource::Embedding { sink, repeatable },
                } => {
                    require(
                        *repeatable && !sink.is_empty() && sink != "numbers",
                        InvalidBinding,
                    )?;
                    let text = 1 + scan_work(sink.len());
                    schema.charge(plan.effects.len().saturating_mul(text))?;
                    let sink = Text::from(sink.as_str());
                    require(
                        plan.effects
                            .values()
                            .all(|effect| effect.sink != sink || effect.repeatable),
                        InvalidBinding,
                    )?;
                }
                TypeDef::Available { value } => {
                    require(
                        !matches!(
                            schema.ty(*value)?,
                            TypeDef::Available { .. } | TypeDef::Signature { .. }
                        ),
                        InvalidAvailability,
                    )?;
                }
                _ => {}
            }
            schema.required_fields[index] = required;
        }
        // Resolve optional and union keys once per type in dependency order.
        let mut scalar_keys = vec![false; plan.types.len()];
        for id in ordered {
            let ty = schema.ty(id)?;
            if let TypeDef::Map { key, .. } | TypeDef::Set { element: key } = ty {
                require(scalar_keys[key.0 as usize], OperandType)?;
            }
            scalar_keys[id.0 as usize] = match ty {
                TypeDef::Optional { value } => scalar_keys[value.0 as usize],
                TypeDef::Union { cases } => cases.values().all(|case| scalar_keys[case.0 as usize]),
                TypeDef::Reference {
                    kind: RefKind::RowRef { .. } | RefKind::Instance { .. },
                }
                | TypeDef::Blob
                | TypeDef::FunctionLocal {
                    ty: FunctionType::Null,
                } => true,
                // Only the operations of JSON read an unknown value (LANG-142).
                TypeDef::Opaque => false,
                _ => kind::accepts(ty, kind::ORDERED | kind::PRINCIPAL | kind::UNIT),
            };
            let mut unstorable = matches!(
                ty,
                TypeDef::FunctionLocal { .. } | TypeDef::Map { .. } | TypeDef::Set { .. }
            )
            .then_some(id);
            let mut reference = matches!(ty, TypeDef::Reference { .. });
            let mut library_type = profile::is_scalar(ty)
                || matches!(
                    ty,
                    TypeDef::Record { .. }
                        | TypeDef::Array { .. }
                        | TypeDef::Optional { .. }
                        | TypeDef::FunctionLocal {
                            ty: FunctionType::Null
                        }
                );
            visit_types(ty, |id| {
                unstorable = unstorable.or(schema.unstorable_types[id.0 as usize]);
                reference |= schema.reference_types[id.0 as usize];
                library_type &= schema.library_types[id.0 as usize];
                Ok(())
            })?;
            schema.unstorable_types[id.0 as usize] = unstorable;
            schema.reference_types[id.0 as usize] = reference;
            schema.library_types[id.0 as usize] = library_type;
        }
        Ok(schema)
    }

    fn type_height(
        &self,
        id: TypeId,
        depth: u8,
        heights: &mut [Option<u8>],
        ordered: &mut Vec<TypeId>,
    ) -> Check<u8> {
        const VISITING: u8 = u8::MAX;
        const MAX_DEPTH: u8 = 48;
        require(depth <= MAX_DEPTH, TypeDepth)?;
        let ty = self.ty(id)?;
        let index = id.0 as usize;
        if let Some(height) = heights[index] {
            require(height != VISITING, RecursiveValueType)?;
            require(depth + height <= MAX_DEPTH, TypeDepth)?;
            return Ok(height);
        }
        heights[index] = Some(VISITING);
        let mut height = 0;
        visit_types(ty, |child| {
            height = height.max(1 + self.type_height(child, depth + 1, heights, ordered)?);
            Ok(())
        })?;
        heights[index] = Some(height);
        ordered.push(id);
        Ok(height)
    }

    pub fn charge(&self, entries: usize) -> Check {
        self.budget.charge(entries)
    }

    pub fn limit(&self, within: bool) -> Check {
        self.budget.limit(within)
    }

    pub fn has_grouped_relation(&self, query: QueryId) -> bool {
        self.grouped.contains(&query)
    }

    pub fn states_for(&self, function: FunctionId) -> &[&'a PlanTable<ParameterId, InputId>] {
        self.states
            .get(function.0 as usize)
            .map_or(&[], Vec::as_slice)
    }

    pub fn contains_reference(&self, ty: TypeId) -> Check<bool> {
        self.ty(ty)?;
        Ok(self.reference_types[ty.0 as usize])
    }

    pub fn library_data(&self, ty: TypeId) -> Check<bool> {
        self.ty(ty)?;
        Ok(self.library_types[ty.0 as usize])
    }

    pub fn storable(&self, id: TypeId) -> Check {
        self.ty(id)?;
        match self.unstorable_types[id.0 as usize] {
            Some(leaf) if matches!(self.ty(leaf)?, TypeDef::FunctionLocal { .. }) => {
                Err(StoredNull(leaf))
            }
            Some(leaf) => Err(StoredCollection(leaf)),
            None => Ok(()),
        }
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub fn ty(&self, id: TypeId) -> Check<&'a TypeDef> {
        self.plan.types.get(id.0 as usize).ok_or(UnknownType(id))
    }

    pub fn row(&self, id: TypeId) -> Check<&'a Fields> {
        match self.ty(id)? {
            TypeDef::Row { fields } => Ok(fields),
            _ => Err(InvalidRelationShape),
        }
    }

    pub fn row_field(&self, row: TypeId, field: FieldId) -> Check<&'a FieldType> {
        self.row(row)?
            .get(&field)
            .or_else(|| self.nested_fields.get(&(row, field)).copied())
            .ok_or(UnknownField(field))
    }

    pub fn reference(&self, id: TypeId) -> Check<&'a RefKind> {
        match self.ty(id)? {
            TypeDef::Reference { kind } => Ok(kind),
            _ => Err(InvalidReferenceKind),
        }
    }

    pub fn signature(&self, id: TypeId) -> Check<(&'a [TypeId], TypeId)> {
        match self.ty(id)? {
            TypeDef::Signature { parameters, result } => Ok((parameters, *result)),
            _ => Err(FunctionSignature),
        }
    }

    pub fn function_signature(&self, id: FunctionId) -> Check<(&'a [TypeId], TypeId)> {
        self.signature(self.function(id)?.signature)
    }

    pub fn pure(&self, id: FunctionId) -> Check<(&'a [TypeId], TypeId)> {
        require(
            self.function(id)?.kind == FunctionKind::Pure,
            InvalidFunctionKind,
        )?;
        self.function_signature(id)
    }

    /// A query whose rows a function may count. A listing leaves out rows that
    /// its reader may not see, so only a view may show its result.
    pub fn strict_query(&self, id: QueryId) -> Check<&'a QueryDef> {
        require(
            !self.plan.interface.listing_reads.contains_key(&id),
            QueryRowSetMode,
        )?;
        self.query(id)
    }

    /// Only client projections and session-local events can consume room snapshots.
    pub fn durable_query(&self, id: QueryId) -> Check<&'a QueryDef> {
        require(!self.reads_room(id)?, InvalidBinding)?;
        self.strict_query(id)
    }

    /// Charges for comparing each entry of a table, or for reading that many
    /// bytes of text.
    pub fn charge_scan(&self, entries: usize) -> Check {
        self.charge(1 + scan_work(entries))
    }

    fn durable_reads(&self, effects: &EffectSummary) -> Check {
        for &id in &effects.reads.queries {
            self.durable_query(id)?;
        }
        Ok(())
    }

    pub fn durable_pure(&self, id: FunctionId) -> Check<(&'a [TypeId], TypeId)> {
        self.durable_reads(&self.function(id)?.effects)?;
        self.pure(id)
    }

    pub fn durable_handler(&self, id: HandlerId) -> Check<&'a HandlerDef> {
        let handler = self.handler(id)?;
        self.durable_reads(&handler.effects)?;
        Ok(handler)
    }

    pub fn relation(&self, id: RelationId) -> Check<&'a RelationDef> {
        self.plan.relations.get(&id).ok_or(UnknownRelation(id))
    }

    /// Lists the relations of a row type. Each caller follows all of them, so
    /// the lookup charges for that.
    pub fn relations_for(&self, row: TypeId) -> Check<&[RelationId]> {
        let relations = self
            .relations_by_row
            .get(row.0 as usize)
            .map_or(&[][..], Vec::as_slice);
        self.charge(relations.len())?;
        Ok(relations)
    }

    /// Returns the number of fields that a value of the type must have.
    pub fn required_fields(&self, ty: TypeId) -> usize {
        self.required_fields
            .get(ty.0 as usize)
            .copied()
            .unwrap_or(0)
    }

    pub fn field_use(&self, field: &FieldUse) -> Check<&'a FieldType> {
        let slot = self
            .relation(field.relation)?
            .fields
            .get(&field.field)
            .ok_or(UnknownField(field.field))?;
        Ok(&slot.ty)
    }

    pub fn input(&self, id: InputId) -> Check<&'a InputDef> {
        self.plan.inputs.get(&id).ok_or(UnknownInput(id))
    }

    pub fn query(&self, id: QueryId) -> Check<&'a QueryDef> {
        self.plan.queries.get(&id).ok_or(UnknownQuery(id))
    }

    pub fn view(&self, id: ViewId) -> Check<&'a ViewDef> {
        self.plan.views.get(&id).ok_or(UnknownView(id))
    }

    pub fn function(&self, id: FunctionId) -> Check<&'a Function> {
        self.plan
            .functions
            .get(id.0 as usize)
            .ok_or(UnknownFunction(id))
    }

    pub fn handler(&self, id: HandlerId) -> Check<&'a HandlerDef> {
        self.plan.handlers.get(&id).ok_or(UnknownHandler(id))
    }

    pub fn effect(&self, id: EffectId) -> Check<&'a EffectDef> {
        self.plan.effects.get(&id).ok_or(UnknownEffect(id))
    }

    pub fn template(&self, id: TemplateId) -> Check<&'a PlanTemplate> {
        self.plan.templates.get(&id).ok_or(UnknownTemplate(id))
    }

    pub fn sub_plan(&self, id: SubPlanUseId) -> Check<&'a SubPlanUse> {
        self.plan.sub_plans.get(&id).ok_or(UnknownSubPlan(id))
    }

    pub fn interface(&self, id: InterfaceId) -> Check<&'a MinimumInterface> {
        contract(self.plan, id)
    }

    pub fn verb(&self, interface: InterfaceId, verb: VerbId) -> Check<&'a ContractVerb> {
        self.interface(interface)?
            .verbs
            .get(&verb)
            .or_else(|| {
                self.plan
                    .interface
                    .member_setters
                    .get(&interface)?
                    .get(&verb)
                    .map(|s| &s.verb)
            })
            .ok_or(UnknownVerb(verb))
    }

    pub fn optional_policy(&self, id: Option<PolicyId>) -> Check {
        if let Some(id) = id {
            require(!self.policy(id)?.write_conditions, InvalidPolicy)?;
        }
        Ok(())
    }

    pub fn constant(&self, id: ConstantId) -> Check<&'a Constant> {
        self.plan
            .constants
            .get(id.0 as usize)
            .ok_or(UnknownConstant(id))
    }

    pub fn value_constant(&self, id: ConstantId) -> Check<TypeId> {
        match self.constant(id)? {
            Constant::Value { ty, .. } => Ok(*ty),
            _ => Err(InvalidConstant),
        }
    }

    /// Returns the type of the values that a JSON shape describes.
    pub fn json_constant(&self, id: ConstantId) -> Check<TypeId> {
        match self.constant(id)? {
            Constant::Json { ty, .. } => Ok(*ty),
            _ => Err(InvalidConstant),
        }
    }

    fn json_shape(&self, index: usize, ty: TypeId, shape: &JsonShape) -> Check {
        // Every shape follows the shapes that it names, so none contains itself.
        let child = |id: ConstantId, ty: TypeId| {
            require(
                (id.0 as usize) < index && self.json_constant(id)? == ty,
                InvalidConstant,
            )
        };
        let slots = |fields: &PlanTable<u32, FieldType>, count: usize| {
            require(
                fields.len() == count
                    && fields.iter().enumerate().all(|(index, (&slot, field))| {
                        slot as usize == index && field.requires_integrity.is_none()
                    }),
                InvalidConstant,
            )
        };
        let numbered = |cases: &PlanTable<u32, TypeId>, count: usize| {
            require(
                cases.len() == count && cases.keys().zip(0..).all(|(&tag, index)| tag == index),
                InvalidConstant,
            )
        };
        match (self.ty(ty)?, shape) {
            (
                TypeDef::Bool | TypeDef::Number | TypeDef::String | TypeDef::Enum { .. },
                JsonShape::Scalar,
            ) => Ok(()),
            (
                TypeDef::Opaque
                | TypeDef::FunctionLocal {
                    ty: FunctionType::Null,
                },
                JsonShape::Scalar,
            ) => Ok(()),
            (TypeDef::Union { cases: types }, JsonShape::Nullable { value }) => {
                numbered(types, 2)?;
                require(
                    matches!(
                        self.ty(types[&0])?,
                        TypeDef::FunctionLocal {
                            ty: FunctionType::Null
                        }
                    ),
                    InvalidConstant,
                )?;
                child(*value, types[&1])?;
                // A `null` in the text has one reading.
                require(
                    !matches!(
                        self.constant(*value)?,
                        Constant::Json {
                            shape: JsonShape::Nullable { .. },
                            ..
                        }
                    ) && !matches!(self.ty(types[&1])?, TypeDef::Opaque),
                    InvalidConstant,
                )
            }
            (TypeDef::Bool | TypeDef::Number | TypeDef::String, JsonShape::Literals { values }) => {
                require(!values.is_empty(), InvalidConstant)?;
                values.iter().try_for_each(|value| self.literal(ty, value))
            }
            (TypeDef::Array { element: ty }, JsonShape::Array { element }) => child(*element, *ty),
            (TypeDef::Optional { value: ty }, JsonShape::Optional { value }) => child(*value, *ty),
            (TypeDef::Record { fields: types }, JsonShape::Record { fields }) => {
                slots(types, fields.len())?;
                require(
                    fields.windows(2).all(|pair| pair[0].name < pair[1].name),
                    InvalidConstant,
                )?;
                fields
                    .iter()
                    .zip(types.values())
                    .try_for_each(|(field, ty)| child(field.shape, ty.ty))
            }
            (TypeDef::Record { fields: types }, JsonShape::Tuple { elements }) => {
                slots(types, elements.len())?;
                elements
                    .iter()
                    .zip(types.values())
                    .try_for_each(|(id, ty)| {
                        require(!ty.optional, InvalidConstant)?;
                        child(*id, ty.ty)
                    })
            }
            (TypeDef::Union { cases: types }, JsonShape::Union { cases }) => {
                numbered(types, cases.len())?;
                cases.iter().zip(types.values()).try_for_each(|(id, ty)| {
                    child(*id, *ty)?;
                    let Constant::Json { shape, .. } = self.constant(*id)? else {
                        return Err(InvalidConstant);
                    };
                    // An opaque case would match every value.
                    require(
                        matches!(shape, JsonShape::Scalar | JsonShape::Literals { .. })
                            && !matches!(self.ty(*ty)?, TypeDef::Opaque),
                        InvalidConstant,
                    )
                })
            }
            (TypeDef::Union { cases: types }, JsonShape::Tagged { tag, cases }) => {
                numbered(types, cases.len())?;
                cases.iter().zip(types.values()).try_for_each(|(id, ty)| {
                    child(*id, *ty)?;
                    self.json_tag(*id, tag)
                })
            }
            _ => Err(InvalidConstant),
        }
    }

    /// Requires that every value of a case has the field that tells it from
    /// the other cases, and that the field holds only listed texts.
    fn json_tag(&self, case: ConstantId, tag: &Text) -> Check {
        let Constant::Json {
            ty,
            shape: JsonShape::Record { fields },
        } = self.constant(case)?
        else {
            return Err(InvalidConstant);
        };
        // Many cases can name one record. The search compares the tag with at
        // most 17 names, because a plan table holds at most 65,536 entries.
        self.charge(1 + tag.index_key().len() / 2)?;
        let slot = fields
            .binary_search_by(|field| field.name.cmp(tag))
            .map_err(|_| InvalidConstant)?;
        let TypeDef::Record { fields: types } = self.ty(*ty)? else {
            return Err(InvalidConstant);
        };
        let Constant::Json { ty, shape } = self.constant(fields[slot].shape)? else {
            return Err(InvalidConstant);
        };
        require(
            types
                .get(&(slot as u32))
                .is_some_and(|field| !field.optional)
                && *self.ty(*ty)? == TypeDef::String
                && matches!(shape, JsonShape::Literals { .. }),
            InvalidConstant,
        )
    }

    pub fn field_type(&self, field: &FieldType) -> Check {
        require(
            !matches!(self.ty(field.ty)?, TypeDef::Signature { .. }),
            InvalidFieldLayout,
        )?;
        self.optional_policy(field.requires_integrity)
    }

    fn reference_kind(&self, kind: &RefKind) -> Check {
        match *kind {
            RefKind::RowRef { row_type } => {
                self.row(row_type)?;
            }
            RefKind::Collection { row_type } | RefKind::Output { row_type } => {
                self.ty(row_type)?;
            }
            RefKind::FieldRef { row_type, field } | RefKind::Writable { row_type, field } => {
                self.row_field(row_type, field)?;
            }
            RefKind::Query { signature } => {
                self.signature(signature)?;
            }
            RefKind::Verb { signature } => {
                let (params, _) = self.signature(signature)?;
                require(params.len() == 1, InvalidReferenceKind)?;
                self.row(params[0])?;
            }
            RefKind::Members { interface }
            | RefKind::PatternRef { interface }
            | RefKind::Instance { interface } => {
                self.interface(interface)?;
            }
            RefKind::PerRowRef { interface, owner } => {
                self.interface(interface)?;
                require(
                    matches!(self.reference(owner)?, RefKind::RowRef { .. }),
                    InvalidReferenceKind,
                )?;
            }
        }
        Ok(())
    }

    pub fn constants(&self) -> Check<CompiledRegexes> {
        let mut regexes = PlanTable::new();
        for (index, constant) in self.plan.constants.iter().enumerate() {
            match constant {
                Constant::Value { ty, value } => {
                    self.storable(*ty)?;
                    self.literal(*ty, value)?;
                }
                Constant::Json { ty, shape } => self.json_shape(index, *ty, shape)?,
                _ => {
                    let (source, flags) = constant.regexp().ok_or(InvalidConstant)?;
                    let id = ConstantId(index as u32);
                    let (search, groups) = source
                        .compile_regexp_with_groups(&flags)
                        .map_err(|fault| InvalidRegExp(id, fault))?;
                    regexes.insert(id, CompiledRegex { search, groups });
                }
            }
        }
        Ok(regexes)
    }

    fn literal(&self, id: TypeId, literal: &Literal) -> Check {
        match (self.ty(id)?, literal) {
            (TypeDef::Unit, Literal::Unit)
            | (TypeDef::Bool, Literal::Bool { .. })
            | (TypeDef::Int, Literal::Int { .. })
            | (TypeDef::Time, Literal::Time { .. })
            | (TypeDef::Date, Literal::Date { .. }) => Ok(()),
            (TypeDef::Number, Literal::Number { value }) => require(
                Number::new(f64::from_bits(value.bits())) == *value,
                NonCanonicalFloat,
            ),
            (TypeDef::String, Literal::String { value }) => self.limit(value.fits_value_limit()),
            (TypeDef::Bytes, Literal::Bytes { .. }) | (TypeDef::Opaque, Literal::Opaque { .. }) => {
                Ok(())
            }
            (TypeDef::Decimal { scale }, Literal::Decimal { scale: actual, .. }) => {
                require(scale == actual, InvalidConstant)
            }
            (TypeDef::Enum { cases }, Literal::Enum { tag }) => {
                require(cases.contains_key(tag), InvalidConstant)
            }
            (TypeDef::Record { fields }, Literal::Record { fields: entries }) => {
                self.literal_fields(id, entries, RecordFields::Record(fields))
            }
            (TypeDef::Row { fields }, Literal::Record { fields: entries }) => {
                self.literal_fields(id, entries, RecordFields::Row(fields))
            }
            (TypeDef::Union { cases }, Literal::Union { tag, payload }) => {
                self.literal(*cases.get(tag).ok_or(InvalidConstant)?, payload)
            }
            (TypeDef::Array { element }, Literal::Array { elements }) => {
                for item in elements {
                    self.literal(*element, item)?;
                }
                Ok(())
            }
            (TypeDef::Optional { .. }, Literal::None) => Ok(()),
            (TypeDef::Optional { value }, Literal::Some { value: inner }) => {
                self.literal(*value, inner)
            }
            (
                TypeDef::Vector {
                    source: VectorSource::Numbers,
                },
                Literal::Vector {
                    origin: VectorOrigin::Numbers,
                    components,
                },
            ) => require(!components.is_empty(), InvalidConstant),
            (TypeDef::Reference { .. }, _) => Err(InvalidReferenceOrigin),
            _ => Err(InvalidConstant),
        }
    }

    fn literal_fields(
        &self,
        ty: TypeId,
        entries: &[LiteralField],
        fields: RecordFields<'_>,
    ) -> Check {
        require(entries.len() <= fields.len(), InvalidConstant)?;
        let mut supplied = Vec::new();
        for entry in entries {
            let field = fields
                .get(entry.field)
                .ok_or(UnknownField(FieldId(entry.field)))?;
            self.literal(field.ty, &entry.value)?;
            if !field.optional {
                supplied.push(entry.field);
            }
        }
        let supplied: PlanKeys<_> = supplied.into_iter().collect();
        require(supplied.len() == self.required_fields(ty), InvalidConstant)
    }

    pub fn relations_and_inputs(&self) -> Check {
        for (&id, relation) in &self.plan.relations {
            self.layout(relation)?;
            for (&field, def) in &relation.fields {
                if def.storage != StorageClass::Presence {
                    continue;
                }
                require(
                    relation.presence()
                        || self.plan.interface.field_scopes.get(&FieldUse {
                            relation: id,
                            field,
                        }) == Some(&Scope::PerSession),
                    InvalidRelationShape,
                )?;
                require(
                    def.ty.optional && relation.indexes.is_empty(),
                    InvalidRelationShape,
                )?;
                require(
                    relation.policies.authorized_writers.is_none(),
                    InvalidPolicy,
                )?;
                for policy in [
                    def.ty.requires_integrity,
                    def.write_ceiling,
                    def.floor,
                    relation.policies.write_ceiling,
                    relation.policies.declared_floor,
                ]
                .into_iter()
                .flatten()
                {
                    require(
                        self.plan
                            .policies
                            .get(&policy)
                            .ok_or(InvalidPolicy)?
                            .authorized_writers
                            .is_none(),
                        InvalidPolicy,
                    )?;
                }
                let mut seen = PlanKeys::new();
                let mut pending = vec![def.ty.ty];
                while let Some(ty) = pending.pop() {
                    self.charge(1)?;
                    if !seen.insert(ty) {
                        continue;
                    }
                    match self.ty(ty)? {
                        TypeDef::Bool
                        | TypeDef::Number
                        | TypeDef::Int
                        | TypeDef::String
                        | TypeDef::Bytes
                        | TypeDef::Principal
                        | TypeDef::Enum { .. }
                        | TypeDef::Reference {
                            kind: RefKind::RowRef { .. },
                        } => {}
                        TypeDef::Record { fields } => pending.extend(fields.values().map(|f| f.ty)),
                        _ => return Err(InvalidRelationShape),
                    }
                }
            }
        }
        self.collection_defaults()?;
        for input in self.plan.inputs.values() {
            if matches!(
                &input.wish,
                Some(WishSpec {
                    source: WishSource::Home,
                    ..
                })
            ) && matches!(input.scope, Some(Scope::PerSession | Scope::PerSpace))
            {
                return Err(InvalidInputKind);
            }
            self.storable(input.ty)?;
            self.optional_policy(input.requires_integrity)?;
            if let Some(default) = input.default {
                require(self.value_constant(default)? == input.ty, InvalidConstant)?;
            }
            match &input.kind {
                InputKind::Value => {
                    require(
                        !matches!(
                            self.ty(input.ty)?,
                            TypeDef::Reference { .. } | TypeDef::Signature { .. }
                        ),
                        InvalidInputKind,
                    )?;
                }
                InputKind::Reference { reads, writes } => {
                    let kind = self.reference(input.ty)?;
                    for &field in reads {
                        self.reference_field(kind, field, false)?;
                    }
                    for &field in writes {
                        self.reference_field(kind, field, true)?;
                    }
                }
                InputKind::Query { parameters } => {
                    self.parameters(parameters)?;
                    let RefKind::Query { signature } = self.reference(input.ty)? else {
                        return Err(InvalidInputKind);
                    };
                    let (types, _) = self.signature(*signature)?;
                    require(
                        types.iter().copied().eq(parameters
                            .iter()
                            .filter(|p| p.source == ParameterSource::Caller)
                            .map(|p| p.ty)),
                        InvalidInputKind,
                    )?;
                }
            }
        }
        Ok(())
    }

    fn collection_defaults(&self) -> Check {
        if self.plan.interface.collection_defaults.is_empty() {
            return Ok(());
        }
        let mut seen = PlanKeys::new();
        let mut singletons = PlanKeys::new();
        for input in self.plan.inputs.values() {
            if let TypeDef::Reference {
                kind: RefKind::Writable { row_type, .. },
            } = self.ty(input.ty)?
            {
                singletons.insert(*row_type);
            }
        }
        for (&id, defaults) in &self.plan.interface.collection_defaults {
            let relation = self.relation(id)?;
            let input = self.input(defaults.input)?;
            let Constant::Value {
                value: Literal::Array { elements },
                ..
            } = self.constant(input.default.ok_or(InvalidConstant)?)?
            else {
                return Err(InvalidConstant);
            };
            require(
                seen.insert(defaults.input)
                    && input.kind == InputKind::Value
                    && input.wish.is_none()
                    && input.scope.is_none()
                    && input.requires_integrity.is_none()
                    && elements.is_empty(),
                InvalidInputKind,
            )?;
            let TypeDef::Array { element } = self.ty(input.ty)? else {
                return Err(InvalidInputKind);
            };
            require(
                self.reference(*element)?
                    == &RefKind::RowRef {
                        row_type: relation.row_type,
                    },
                InvalidInputKind,
            )?;
            require(
                relation.kind == RowKind::Record
                    && relation.scope == Scope::PerSpace
                    && relation.source == RelationSource::Stored
                    && relation.owner_column.is_none()
                    && relation.policies == RelationPolicies::default()
                    && !singletons.contains(&relation.row_type),
                InvalidRelationShape,
            )?;
            for (&field, def) in &relation.fields {
                require(
                    def.storage == StorageClass::Column
                        && def.nested_path.is_none()
                        && def.default.is_none()
                        && def.write_ceiling.is_none()
                        && def.floor.is_none()
                        && def.ty.requires_integrity.is_none()
                        && !self.plan.interface.field_scopes.contains_key(&FieldUse {
                            relation: id,
                            field,
                        })
                        && matches!(
                            self.ty(def.ty.ty)?,
                            TypeDef::Bool
                                | TypeDef::String
                                | TypeDef::Number
                                | TypeDef::Enum { .. }
                        ),
                    InvalidRelationShape,
                )?;
            }
            require(!defaults.rows.is_empty(), InvalidConstant)?;
            for row in &defaults.rows {
                self.charge(1 + relation.fields.len() + relation.indexes.len())?;
                let Literal::Record { fields } = row else {
                    return Err(InvalidConstant);
                };
                require(
                    fields.windows(2).all(|pair| pair[0].field < pair[1].field),
                    InvalidConstant,
                )?;
                self.literal(relation.row_type, row)?;
            }
        }
        Ok(())
    }

    pub fn reference_field(
        &self,
        reference: &RefKind,
        field: FieldId,
        writing: bool,
    ) -> Check<&'a FieldType> {
        match *reference {
            RefKind::RowRef { row_type } => self.row_field(row_type, field),
            RefKind::FieldRef {
                row_type,
                field: declared,
            } if !writing && field == declared => self.row_field(row_type, field),
            RefKind::Writable {
                row_type,
                field: declared,
            } if field == declared => self.row_field(row_type, field),
            _ => Err(InvalidReferenceKind),
        }
    }

    fn layout(&self, relation: &RelationDef) -> Check {
        let row = self.row(relation.row_type)?;
        for (&id, ty) in row {
            let slot = relation.fields.get(&id).ok_or(InvalidFieldLayout)?;
            require(slot.ty == *ty, InvalidFieldLayout)?;
        }
        // Compare paths in bulk so descending field order cannot force
        // quadratic insertion work. Report the duplicate at its original slot.
        let mut paths = Vec::new();
        for (&id, field) in &relation.fields {
            if let Some(path) = &field.nested_path {
                paths.push((path, id));
            }
        }
        let member = |m: &NestedMember| match m {
            NestedMember::RecordField { slot } => (0, *slot),
            NestedMember::UnionCase { tag } => (1, *tag),
        };
        stable_sort_by(&mut paths, |(a, _), (b, _)| {
            a.root.cmp(&b.root).then_with(|| {
                a.members
                    .iter()
                    .map(member)
                    .cmp(b.members.iter().map(member))
            })
        });
        let duplicate = paths
            .windows(2)
            .filter(|p| p[0].0 == p[1].0)
            .map(|p| p[1].1)
            .min();
        for (&id, slot) in &relation.fields {
            if slot.storage == StorageClass::CollaborativeText {
                require(
                    matches!(relation.source, RelationSource::Stored)
                        && !slot.ty.optional
                        && slot.nested_path.is_none()
                        && self.ty(slot.ty.ty)? == &TypeDef::String,
                    InvalidRelationShape,
                )?;
            }
            self.storable(slot.ty.ty)?;
            self.field_type(&slot.ty)?;
            self.optional_policy(slot.floor)?;
            if let Some(id) = slot.write_ceiling {
                self.policy(id)?;
            }
            if let Some(default) = slot.default {
                require(self.value_constant(default)? == slot.ty.ty, InvalidConstant)?;
            }
            if let Some(path) = &slot.nested_path {
                require(
                    id != path.root && !path.members.is_empty(),
                    InvalidNestedPath,
                )?;
                let root = relation
                    .fields
                    .get(&path.root)
                    .ok_or(UnknownField(path.root))?;
                require(root.nested_path.is_none(), InvalidNestedPath)?;
                let mut ty = root.ty.ty;
                let mut optional = root.ty.optional;
                for member in &path.members {
                    match (member, self.ty(ty)?) {
                        (NestedMember::RecordField { slot }, TypeDef::Record { fields }) => {
                            let field = fields.get(slot).ok_or(InvalidNestedPath)?;
                            ty = field.ty;
                            optional |= field.optional;
                        }
                        (NestedMember::UnionCase { tag }, TypeDef::Union { cases }) => {
                            ty = *cases.get(tag).ok_or(InvalidNestedPath)?;
                            optional = true;
                        }
                        _ => return Err(InvalidNestedPath),
                    }
                }
                require(
                    ty == slot.ty.ty && optional == slot.ty.optional && Some(id) != duplicate,
                    InvalidNestedPath,
                )?;
            } else {
                require(row.contains_key(&id), InvalidFieldLayout)?;
            }
        }
        if let RowKind::Statement { subject } = relation.kind {
            require(
                !matches!(relation.source, RelationSource::Stored)
                    || relation.owner_column.is_some(),
                InvalidRelationShape,
            )?;
            let field = self.row_field(relation.row_type, subject)?;
            require(
                !field.optional && matches!(self.reference(field.ty)?, RefKind::RowRef { .. }),
                InvalidRelationShape,
            )?;
        }
        if let Some(owner) = relation.owner_column {
            let field = self.row_field(relation.row_type, owner)?;
            require(
                !field.optional
                    && match relation.kind {
                        RowKind::Statement { .. } => self.ty(field.ty)? == &TypeDef::Principal,
                        RowKind::Record => {
                            matches!(self.reference(field.ty)?, RefKind::RowRef { .. })
                        }
                    },
                InvalidRelationShape,
            )?;
        }
        let p = &relation.policies;
        for policy in [
            p.existence,
            p.declared_floor,
            p.write_ceiling,
            p.authorship,
            p.represented_principal,
        ] {
            self.optional_policy(policy)?;
        }
        if let Some(id) = p.authorized_writers {
            require(!self.policy(id)?.adds_integrity, InvalidPolicy)?;
        }
        match &relation.source {
            RelationSource::Stored => {}
            RelationSource::Derived { query, key, .. } => {
                require(
                    self.durable_query(*query)?.output.row_type == relation.row_type,
                    QueryEdgeType,
                )?;
                for &id in key {
                    self.row_field(relation.row_type, id)?;
                }
            }
            RelationSource::Interface {
                collection,
                interface,
                fields,
            } => {
                if let CollectionSource::Query { query } = collection {
                    self.durable_query(*query)?;
                }
                self.collection_type(collection)?;
                let contract = self.interface(*interface)?;
                for (&field, export) in fields {
                    let ty = self.row_field(relation.row_type, field)?;
                    require(
                        contract
                            .outputs
                            .get(export)
                            .is_some_and(|entry| entry.ty == *ty),
                        InvalidRelationShape,
                    )?;
                }
                require(fields.len() == row.len(), InvalidRelationShape)?;
            }
            RelationSource::Occurrences { member, order } => {
                let member_ty = self.row_field(relation.row_type, *member)?;
                let order_ty = self.row_field(relation.row_type, *order)?;
                require(
                    member != order
                        && matches!(self.ty(order_ty.ty)?, TypeDef::Int | TypeDef::Opaque)
                        && matches!(
                            self.reference(member_ty.ty)?,
                            RefKind::RowRef { .. } | RefKind::Instance { .. }
                        ),
                    InvalidRelationShape,
                )?;
            }
        }
        for index in relation.indexes.values() {
            match index {
                IndexDef::Ordered { keys } => self.index_key(relation.row_type, keys)?,
                IndexDef::Text { fields, filter, .. } => {
                    for field in fields {
                        require(
                            matches!(
                                self.ty(self.row_field(relation.row_type, field.column)?.ty)?,
                                TypeDef::String
                            ) && f64::from_bits(field.weight.bits()).is_finite(),
                            InvalidRelationShape,
                        )?;
                    }
                    self.index_filter(*filter, relation.row_type)?;
                }
                IndexDef::Vector { key, filter, .. } => {
                    require(
                        matches!(
                            self.ty(self.row_field(relation.row_type, *key)?.ty)?,
                            TypeDef::Vector { .. }
                        ),
                        InvalidRelationShape,
                    )?;
                    self.index_filter(*filter, relation.row_type)?;
                }
                IndexDef::Search {
                    key,
                    filter,
                    parts,
                    spec,
                    ..
                } => {
                    self.index_filter(*filter, relation.row_type)?;
                    let (params, result) = self.durable_pure(*key)?;
                    require(params == [relation.row_type], FunctionSignature)?;
                    match spec {
                        SearchSpec::Text { weights, .. } => {
                            require(
                                matches!(self.ty(result)?, TypeDef::Array { element }
                                if matches!(self.ty(*element), Ok(TypeDef::String))),
                                InvalidRelationShape,
                            )?;
                            if let Some(weights) = weights {
                                self.charge(weights.len())?;
                                require(
                                    weights.iter().all(|weight| {
                                        let weight = f64::from_bits(weight.bits());
                                        weight.is_finite() && weight > 0.0
                                    }),
                                    InvalidRelationShape,
                                )?;
                            }
                        }
                        SearchSpec::Vector { .. } => {
                            self.search_vector_type(result)?;
                        }
                    }
                    self.charge(parts.len())?;
                    for &key in parts {
                        let (params, result) = self.durable_pure(key)?;
                        require(
                            params == [relation.row_type] && self.equality_key(result)?,
                            InvalidRelationShape,
                        )?;
                    }
                    for function in [Some(*key), *filter]
                        .into_iter()
                        .flatten()
                        .chain(parts.iter().copied())
                    {
                        let reads = &self.function(function)?.effects.reads;
                        require(
                            reads.inputs.is_empty()
                                && reads.through_parameters.is_empty()
                                && reads.queries.is_empty(),
                            UndeclaredRead,
                        )?;
                    }
                }
                IndexDef::Inverse { reference } => {
                    require(
                        matches!(
                            self.reference(self.row_field(relation.row_type, *reference)?.ty)?,
                            RefKind::RowRef { .. }
                        ),
                        InvalidRelationShape,
                    )?;
                }
                IndexDef::Owner => require(relation.owner_column.is_some(), InvalidRelationShape)?,
            }
        }
        Ok(())
    }

    fn index_filter(&self, id: Option<FunctionId>, row: TypeId) -> Check {
        if let Some(id) = id {
            let (params, result) = self.durable_pure(id)?;
            require(
                params == [row] && matches!(self.ty(result)?, TypeDef::Bool),
                FunctionSignature,
            )?;
        }
        Ok(())
    }

    pub fn parameters(&self, parameters: &[Parameter]) -> Check {
        let duplicate = first_duplicate(parameters.iter().map(|parameter| parameter.id.0));
        for (index, parameter) in parameters.iter().enumerate() {
            self.storable(parameter.ty)?;
            let ty = self.ty(parameter.ty)?;
            require(duplicate != Some(index), InvalidParameter)?;
            let valid = match parameter.source {
                ParameterSource::Caller => !matches!(ty, TypeDef::Signature { .. }),
                ParameterSource::Input { input } => self.input(input)?.ty == parameter.ty,
                ParameterSource::Viewer => matches!(ty, TypeDef::Principal),
                ParameterSource::CurrentDate => matches!(ty, TypeDef::Date),
                ParameterSource::TimeBucket { seconds } => {
                    seconds > 0 && matches!(ty, TypeDef::Time)
                }
                ParameterSource::Owner => matches!(
                    ty,
                    TypeDef::Reference {
                        kind: RefKind::RowRef { .. }
                    }
                ),
                ParameterSource::Locale | ParameterSource::TimeZone => {
                    matches!(ty, TypeDef::String)
                }
            };
            require(valid, InvalidParameter)?;
        }
        Ok(())
    }
}

pub(super) fn visit_types(ty: &TypeDef, mut visit: impl FnMut(TypeId) -> Check) -> Check {
    match ty {
        TypeDef::Row { fields } => {
            for field in fields.values() {
                visit(field.ty)?;
            }
        }
        TypeDef::Record { fields } => {
            for field in fields.values() {
                visit(field.ty)?;
            }
        }
        TypeDef::Union { cases } => {
            for &ty in cases.values() {
                visit(ty)?;
            }
        }
        TypeDef::Signature { parameters, result } => {
            for &ty in parameters {
                visit(ty)?;
            }
            visit(*result)?;
        }
        TypeDef::Array { element } | TypeDef::Set { element } => visit(*element)?,
        TypeDef::Optional { value } | TypeDef::Available { value } => visit(*value)?,
        TypeDef::Map { key, value } => {
            visit(*key)?;
            visit(*value)?;
        }
        _ => {}
    }
    Ok(())
}
