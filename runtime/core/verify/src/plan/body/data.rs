//! Local data and numeric operations.

use super::*;

impl InstructionCheck<'_, '_, '_> {
    pub(super) fn data_or_state(&self, operation: &Operation) -> Check<u128> {
        let s = self.schema();
        let origins = match operation {
            Operation::Constant { constant } => {
                self.exact_result(Some(s.value_constant(*constant)?))?;
                0
            }
            Operation::Copy { value } => {
                let value = self.value(*value)?;
                self.exact_result(Some(value.ty))?;
                value.provenance.origins
            }
            Operation::Null => {
                self.result(&TypeDef::FunctionLocal {
                    ty: FunctionType::Null,
                })?;
                0
            }
            Operation::Not { value } => {
                self.operand(*value, &TypeDef::Bool)?;
                self.result(&TypeDef::Bool)?;
                0
            }
            Operation::BoolEq { left, right } => {
                self.binary(*left, *right, &TypeDef::Bool, &TypeDef::Bool)?
            }
            Operation::NumberArithmetic { left, right, .. } => {
                self.binary(*left, *right, &TypeDef::Number, &TypeDef::Number)?
            }
            Operation::NumberCompare { left, right, .. } => {
                self.binary(*left, *right, &TypeDef::Number, &TypeDef::Bool)?
            }
            Operation::IntArithmetic { op, left, right } => {
                require(!matches!(op, Arithmetic::Power), InvalidNumericOperation)?;
                self.binary(*left, *right, &TypeDef::Int, &TypeDef::Int)?
            }
            Operation::IntCompare { left, right, .. } => {
                self.binary(*left, *right, &TypeDef::Int, &TypeDef::Bool)?
            }
            Operation::DecimalArithmetic {
                op,
                left,
                right,
                scale,
                rounding,
            } => {
                let (left, right) = (self.decimal(*left)?, self.decimal(*right)?);
                let valid = match op {
                    Arithmetic::Add | Arithmetic::Subtract => {
                        rounding.is_none() && *scale == left.max(right)
                    }
                    Arithmetic::Multiply => {
                        rounding.is_none() && left.checked_add(right) == Some(*scale)
                    }
                    Arithmetic::Divide => rounding.is_some(),
                    Arithmetic::Remainder | Arithmetic::Power => false,
                };
                require(valid, InvalidNumericOperation)?;
                self.result(&TypeDef::Decimal { scale: *scale })?;
                0
            }
            Operation::DecimalCompare { left, right, .. } => {
                self.decimal(*left)?;
                self.decimal(*right)?;
                self.result(&TypeDef::Bool)?;
                0
            }
            Operation::NumberNegate { value } => self.unary_numeric(*value, &TypeDef::Number)?,
            Operation::IntNegate { value } => self.unary_numeric(*value, &TypeDef::Int)?,
            Operation::DecimalNegate { value } => self.unary_numeric(
                *value,
                &TypeDef::Decimal {
                    scale: self.decimal(*value)?,
                },
            )?,
            Operation::Convert {
                from,
                to,
                value,
                loss,
            } => {
                self.operand(*value, &numeric(from))?;
                require(
                    !matches!(loss, ConversionLoss::Saturate),
                    InvalidNumericOperation,
                )?;
                self.result(&numeric(to))?;
                0
            }
            Operation::Library {
                op,
                arguments,
                regex,
            } => {
                profile::library_call(
                    s,
                    *op,
                    arguments
                        .iter()
                        .map(|&id| self.value(id).map(|value| value.ty)),
                    *regex,
                    self.body.regexes,
                    self.result,
                )?;
                0
            }
            Operation::RecordNew { fields } => self.record_fields(self.outcome()?, fields, true)?,
            Operation::RecordGet { record, field } => {
                let value = self.value(*record)?;
                let TypeDef::Record { fields } = s.ty(value.ty)? else {
                    return Err(OperandType);
                };
                self.field_result(fields.get(field).ok_or(UnknownField(FieldId(*field)))?)?;
                value.provenance.origins
            }
            Operation::RecordWith { record, fields } => {
                let value = self.value(*record)?;
                self.exact_result(Some(value.ty))?;
                value.provenance.origins | self.record_fields(s.ty(value.ty)?, fields, false)?
            }
            Operation::OptionalNone => {
                require(
                    matches!(self.outcome()?, TypeDef::Optional { .. }),
                    ResultType,
                )?;
                0
            }
            Operation::OptionalSome { value } => {
                let value = self.value(*value)?;
                self.result(&TypeDef::Optional { value: value.ty })?;
                value.provenance.origins
            }
            Operation::OptionalIsSome { value } => {
                require(
                    matches!(self.ty(*value)?, TypeDef::Optional { .. }),
                    OperandType,
                )?;
                self.result(&TypeDef::Bool)?;
                0
            }
            Operation::OptionalGet { value } => {
                let TypeDef::Optional { value: ty } = self.ty(*value)? else {
                    return Err(OperandType);
                };
                let value = self.value(*value)?;
                require(value.tag == Tag::Case(1), UnprovenProjection)?;
                self.exact_result(Some(*ty))?;
                value.provenance.origins
            }
            Operation::UnionNew { tag, value } => {
                let TypeDef::Union { cases } = self.outcome()? else {
                    return Err(ResultType);
                };
                self.typed(*value, *cases.get(tag).ok_or(OperandType)?)?
                    .provenance
                    .origins
            }
            Operation::UnionTag { value } => {
                require(
                    matches!(self.ty(*value)?, TypeDef::Union { .. }),
                    OperandType,
                )?;
                self.result(&TypeDef::Int)?;
                0
            }
            Operation::UnionGet { union, tag } => {
                let TypeDef::Union { cases } = self.ty(*union)? else {
                    return Err(OperandType);
                };
                let union = self.value(*union)?;
                require(union.tag == Tag::Case(*tag), UnprovenProjection)?;
                self.exact_result(Some(*cases.get(tag).ok_or(OperandType)?))?;
                union.provenance.origins
            }
            Operation::EnumEq { left, right } => {
                let value = self.value(*left)?;
                require(matches!(s.ty(value.ty)?, TypeDef::Enum { .. }), OperandType)?;
                self.typed(*right, value.ty)?;
                self.result(&TypeDef::Bool)?;
                0
            }
            Operation::ArrayNew { elements } => {
                let TypeDef::Array { element } = self.outcome()? else {
                    return Err(ResultType);
                };
                self.elements(elements, *element)?
            }
            Operation::ArrayLen { array } => {
                self.array(*array)?;
                self.result(&TypeDef::Int)?;
                0
            }
            Operation::ArrayGet {
                array,
                index,
                out_of_range,
            } => {
                let (array, element) = self.array(*array)?;
                self.index(*index)?;
                match out_of_range {
                    OutOfRange::Fault => self.exact_result(Some(element))?,
                    OutOfRange::Absent => self.result(&TypeDef::Optional { value: element })?,
                }
                self.array_origins(array, element)
            }
            Operation::ArrayPush { array, value } => {
                let (array, element) = self.array(*array)?;
                let value = self.typed(*value, element)?;
                self.result(&TypeDef::Int)?;
                self.array_write(array, element, value.provenance.origins)?;
                0
            }
            Operation::ArraySet { array, value, .. }
            | Operation::ArrayFill { array, value, .. } => {
                let (array, element) = self.array(*array)?;
                let value = self.typed(*value, element)?;
                match operation {
                    Operation::ArraySet { index, .. } => self.index(*index)?,
                    Operation::ArrayFill { start, end, .. } => self.slice(*start, *end)?,
                    _ => {}
                }
                self.exact_result(Some(array.ty))?;
                self.array_write(array, element, value.provenance.origins)?;
                self.array_origins(array, element)
            }
            Operation::ArraySlice { array, start, end } => {
                self.slice(*start, *end)?;
                self.same_array(*array)?
            }
            Operation::ArrayConcat { arrays } => {
                let TypeDef::Array { element } = self.outcome()? else {
                    return Err(ResultType);
                };
                let ty = self.result.ok_or(ResultType)?;
                arrays.iter().try_fold(0, |bits, &id| -> Check<_> {
                    Ok(bits | self.array_origins(self.typed(id, ty)?, *element))
                })?
            }
            Operation::ArrayPop { array } => {
                let (_, element) = self.array(*array)?;
                self.result(&TypeDef::Optional { value: element })?;
                // Array writes can change which reference the pop returns.
                0
            }
            Operation::ArraySplice {
                array,
                start,
                delete,
                insert,
            } => {
                let (array, element) = self.array(*array)?;
                self.index(*start)?;
                self.index(*delete)?;
                self.exact_result(Some(array.ty))?;
                self.array_write(array, element, self.elements(insert, element)?)?;
                self.array_origins(array, element)
            }
            Operation::ArrayShift { array } | Operation::ArrayReverse { array } => {
                self.same_array(*array)?
            }
            Operation::ArraySort {
                array,
                compare,
                captures,
            } => {
                let (array, element) = self.array(*array)?;
                let (params, result) = s.pure(*compare)?;
                require(params.starts_with(&[element, element]), FunctionSignature)?;
                let mut values = self.arguments(captures, &params[2..], FunctionSignature)?;
                let origins = self.array_origins(array, element);
                let item = Value::new(element, origins);
                values.splice(..0, [item, item]);
                require(
                    matches!(s.ty(result)?, TypeDef::Number | TypeDef::Int),
                    FunctionSignature,
                )?;
                self.cover_call(*compare, &values)?;
                self.exact_result(Some(array.ty))?;
                self.array_origins(array, element)
            }
            Operation::MapNew { entries } => {
                let TypeDef::Map { key, value } = self.outcome()? else {
                    return Err(ResultType);
                };
                let mut bits = 0;
                for entry in entries {
                    bits |= self.typed(entry.key, *key)?.provenance.origins
                        | self.typed(entry.value, *value)?.provenance.origins;
                }
                bits
            }
            Operation::MapGet { map, key }
            | Operation::MapSet { map, key, .. }
            | Operation::MapHas { map, key }
            | Operation::MapDelete { map, key } => {
                let map = self.value(*map)?;
                let TypeDef::Map {
                    key: key_type,
                    value,
                } = s.ty(map.ty)?
                else {
                    return Err(OperandType);
                };
                let key = self.typed(*key, *key_type)?;
                match operation {
                    Operation::MapGet { .. } => {
                        self.result(&TypeDef::Optional { value: *value })?;
                        map.provenance.origins
                    }
                    Operation::MapSet { value: id, .. } => {
                        self.exact_result(Some(map.ty))?;
                        map.provenance.origins
                            | key.provenance.origins
                            | self.typed(*id, *value)?.provenance.origins
                    }
                    Operation::MapHas { .. } => {
                        self.result(&TypeDef::Bool)?;
                        0
                    }
                    _ => {
                        self.exact_result(Some(map.ty))?;
                        map.provenance.origins
                    }
                }
            }
            Operation::MapSize { map }
            | Operation::MapClear { map }
            | Operation::MapEntries { map } => {
                let map = self.value(*map)?;
                let TypeDef::Map { key, value } = s.ty(map.ty)? else {
                    return Err(OperandType);
                };
                match operation {
                    Operation::MapSize { .. } => self.result(&TypeDef::Int)?,
                    Operation::MapClear { .. } => self.exact_result(Some(map.ty))?,
                    _ => {
                        let TypeDef::Array { element } = self.outcome()? else {
                            return Err(ResultType);
                        };
                        let TypeDef::Record { fields } = s.ty(*element)? else {
                            return Err(ResultType);
                        };
                        require(
                            fields.len() == 2
                                && fields
                                    .get(&0)
                                    .is_some_and(|field| !field.optional && field.ty == *key)
                                && fields
                                    .get(&1)
                                    .is_some_and(|field| !field.optional && field.ty == *value),
                            ResultType,
                        )?;
                    }
                }
                map.provenance.origins
            }
            Operation::SetNew { values } => {
                let TypeDef::Set { element } = self.outcome()? else {
                    return Err(ResultType);
                };
                self.elements(values, *element)?
            }
            Operation::SetAdd { set, value }
            | Operation::SetDelete { set, value }
            | Operation::SetHas { set, value } => {
                let set = self.value(*set)?;
                let TypeDef::Set { element } = s.ty(set.ty)? else {
                    return Err(OperandType);
                };
                let value = self.typed(*value, *element)?;
                if matches!(operation, Operation::SetHas { .. }) {
                    self.result(&TypeDef::Bool)?;
                    0
                } else {
                    self.exact_result(Some(set.ty))?;
                    set.provenance.origins | value.provenance.origins
                }
            }
            Operation::SetSize { set }
            | Operation::SetClear { set }
            | Operation::SetValues { set } => {
                let set = self.value(*set)?;
                let TypeDef::Set { element } = s.ty(set.ty)? else {
                    return Err(OperandType);
                };
                match operation {
                    Operation::SetSize { .. } => self.result(&TypeDef::Int)?,
                    Operation::SetClear { .. } => self.exact_result(Some(set.ty))?,
                    _ => self.result(&TypeDef::Array { element: *element })?,
                }
                set.provenance.origins
            }
            Operation::RefEq { left, right } => {
                let left = self.value(*left)?;
                self.schema().reference(left.ty)?;
                self.typed(*right, left.ty)?;
                self.result(&TypeDef::Bool)?;
                0
            }
            Operation::ToVector { numbers } => {
                let (_, element) = self.array(*numbers)?;
                require(matches!(s.ty(element)?, TypeDef::Number), OperandType)?;
                self.result(&TypeDef::Vector {
                    source: VectorSource::Numbers,
                })?;
                0
            }
            Operation::Distance { left, right, .. } => {
                let left = self.value(*left)?;
                require(
                    matches!(s.ty(left.ty)?, TypeDef::Vector { .. })
                        && matches!(self.ty(*right)?, TypeDef::Vector { .. }),
                    OperandType,
                )?;
                self.result(&TypeDef::Number)?;
                0
            }
            Operation::SearchRanks { keys, target, spec } => {
                let (_, element) = self.array(*keys)?;
                match spec {
                    SearchSpec::Text { weights, .. } => {
                        self.operand(*target, &TypeDef::String)?;
                        require(
                            matches!(s.ty(element)?, TypeDef::Array { element }
                            if matches!(s.ty(*element), Ok(TypeDef::String))),
                            OperandType,
                        )?;
                        if let Some(weights) = weights {
                            s.charge(weights.len())?;
                            require(
                                weights.iter().all(|weight| {
                                    let weight = f64::from_bits(weight.bits());
                                    weight.is_finite() && weight > 0.0
                                }),
                                OperandType,
                            )?;
                        }
                    }
                    SearchSpec::Vector { .. } => {
                        let vector = |ty| -> Check<TypeId> {
                            let ty = match s.ty(ty)? {
                                TypeDef::Optional { value } => *value,
                                _ => ty,
                            };
                            require(matches!(s.ty(ty)?, TypeDef::Vector { .. }), OperandType)?;
                            Ok(ty)
                        };
                        require(
                            vector(element)? == vector(self.value(*target)?.ty)?,
                            OperandType,
                        )?;
                    }
                }
                let TypeDef::Array { element } = self.outcome()? else {
                    return Err(ResultType);
                };
                let TypeDef::Record { fields } = s.ty(*element)? else {
                    return Err(ResultType);
                };
                let field = |fields: &PlanTable<u32, FieldType>, id| -> Check<TypeId> {
                    let ty = fields.get(&id).ok_or(ResultType)?;
                    require(!ty.optional && ty.requires_integrity.is_none(), ResultType)?;
                    Ok(ty.ty)
                };
                let text = matches!(spec, SearchSpec::Text { .. });
                require(fields.len() == if text { 3 } else { 2 }, ResultType)?;
                require(
                    matches!(s.ty(field(fields, 0)?)?, TypeDef::Int)
                        && matches!(s.ty(field(fields, 1)?)?, TypeDef::Number),
                    ResultType,
                )?;
                if text {
                    let TypeDef::Array { element } = s.ty(field(fields, 2)?)? else {
                        return Err(ResultType);
                    };
                    let TypeDef::Record { fields } = s.ty(*element)? else {
                        return Err(ResultType);
                    };
                    require(fields.len() == 3, ResultType)?;
                    for id in 0..3 {
                        require(
                            matches!(s.ty(field(fields, id)?)?, TypeDef::Number),
                            ResultType,
                        )?;
                    }
                }
                0
            }
            Operation::ReasonIs { value, .. } => {
                let ty = self.value(*value)?.ty;
                let ty = match s.ty(ty)? {
                    TypeDef::Optional { value } => *value,
                    _ => ty,
                };
                require(
                    matches!(
                        s.ty(ty)?,
                        TypeDef::UnavailableReason | TypeDef::Available { .. }
                    ),
                    OperandType,
                )?;
                self.result(&TypeDef::Bool)?;
                0
            }
            _ => return self.state(operation),
        };
        Ok(origins)
    }

    pub(super) fn project_provenance(
        &self,
        operation: &Operation,
        origins: u128,
    ) -> Check<Provenance> {
        let records = &self.body.records;
        let (base, fields) = match operation {
            Operation::ArrayNew { .. }
            | Operation::ArraySlice { .. }
            | Operation::ArrayConcat { .. } => {
                let TypeDef::Array { element } = self.outcome()? else {
                    return Err(ResultType);
                };
                if self.schema().contains_reference(*element)? {
                    let array = self.body.array_writes.borrow_mut().allocate(*element);
                    return Ok(Provenance {
                        array: Some(array),
                        ..origins.into()
                    });
                }
                return Ok(origins.into());
            }
            Operation::ArraySet { array, .. }
            | Operation::ArrayFill { array, .. }
            | Operation::ArrayShift { array }
            | Operation::ArraySplice { array, .. }
            | Operation::ArrayReverse { array }
            | Operation::ArraySort { array, .. } => {
                return Ok(Provenance {
                    array: self.value(*array)?.provenance.array,
                    ..origins.into()
                });
            }
            Operation::RecordNew { fields } => (None, fields),
            Operation::RecordWith { record, fields } => {
                (self.value(*record)?.provenance.record, fields)
            }
            Operation::Copy { value }
            | Operation::OptionalSome { value }
            | Operation::OptionalGet { value }
            | Operation::UnionNew { value, .. }
            | Operation::UnionGet { union: value, .. } => {
                return Ok(self.value(*value)?.provenance);
            }
            Operation::RowGet {
                row: record,
                field: FieldId(field),
            }
            | Operation::RecordGet { record, field } => {
                let provenance = self.value(*record)?.provenance;
                return Ok(provenance.record.map_or_else(
                    || origins.into(),
                    |id| records.borrow()[id].get(field).copied().unwrap_or_default(),
                ));
            }
            _ => return Ok(origins.into()),
        };
        let mut records = records.borrow_mut();
        let index = records.len();
        let mut entries = Vec::new();
        if let Some(base) = base {
            self.schema().charge(records[base].len())?;
            entries.extend(records[base].iter().map(|(&key, &value)| (key, value)));
        } else if matches!(operation, Operation::RecordWith { .. }) {
            return Ok(origins.into());
        }
        self.schema().charge(fields.len())?;
        for field in fields {
            entries.push((field.field, self.value(field.value)?.provenance));
        }
        records.push(entries.into_iter().collect());
        Ok(Provenance {
            origins,
            record: Some(index),
            array: None,
        })
    }

    fn binary(
        &self,
        left: ValueId,
        right: ValueId,
        operand: &TypeDef,
        result: &TypeDef,
    ) -> Check<u128> {
        self.operand(left, operand)?;
        self.operand(right, operand)?;
        self.result(result)?;
        Ok(0)
    }

    fn unary_numeric(&self, id: ValueId, ty: &TypeDef) -> Check<u128> {
        self.operand(id, ty)?;
        self.result(ty)?;
        Ok(0)
    }

    fn decimal(&self, id: ValueId) -> Check<u32> {
        let TypeDef::Decimal { scale } = self.ty(id)? else {
            return Err(OperandType);
        };
        Ok(*scale)
    }

    fn record_fields(&self, ty: &TypeDef, entries: &[RecordEntry], complete: bool) -> Check<u128> {
        let (count, field, required): (usize, _, Vec<_>) = match ty {
            TypeDef::Record { fields } => (
                fields.len(),
                RecordFields::Record(fields),
                fields
                    .iter()
                    .filter_map(|(&id, field)| (!field.optional).then_some(id))
                    .collect(),
            ),
            TypeDef::Row { fields } if complete => (
                fields.len(),
                RecordFields::Row(fields),
                fields
                    .iter()
                    .filter_map(|(&id, field)| (!field.optional).then_some(id.0))
                    .collect(),
            ),
            TypeDef::Reference { .. } => return Err(InvalidReferenceOrigin),
            _ => return Err(ResultType),
        };
        require(entries.len() <= count, OperandType)?;
        let mut seen = std::collections::BTreeSet::new();
        let mut origins = 0;
        for entry in entries {
            let field = field
                .get(entry.field)
                .ok_or(UnknownField(FieldId(entry.field)))?;
            require(seen.insert(entry.field), OperandType)?;
            let value = self.value(entry.value)?;
            require(
                value.ty == field.ty
                    || (field.optional
                        && matches!(self.schema().ty(value.ty)?, TypeDef::Optional { value } if *value == field.ty)),
                OperandType,
            )?;
            origins |= value.provenance.origins;
        }
        require(
            !complete || required.iter().all(|slot| seen.contains(slot)),
            OperandType,
        )?;
        Ok(origins)
    }

    fn array(&self, id: ValueId) -> Check<(Value, TypeId)> {
        let value = self.value(id)?;
        let TypeDef::Array { element } = self.schema().ty(value.ty)? else {
            return Err(OperandType);
        };
        Ok((value, *element))
    }

    fn same_array(&self, id: ValueId) -> Check<u128> {
        let (array, element) = self.array(id)?;
        self.exact_result(Some(array.ty))?;
        Ok(self.array_origins(array, element))
    }

    fn elements(&self, elements: &[ValueId], ty: TypeId) -> Check<u128> {
        elements.iter().try_fold(0, |bits, &id| {
            Ok(bits | self.typed(id, ty)?.provenance.origins)
        })
    }

    fn index(&self, index: ValueId) -> Check {
        require(
            matches!(self.ty(index)?, TypeDef::Int | TypeDef::Number),
            OperandType,
        )
    }

    fn slice(&self, start: ValueId, end: Option<ValueId>) -> Check {
        self.index(start)?;
        end.map_or(Ok(()), |end| self.index(end))
    }
}

fn numeric(ty: &NumericType) -> TypeDef {
    match *ty {
        NumericType::Number => TypeDef::Number,
        NumericType::Int => TypeDef::Int,
        NumericType::Decimal { scale } => TypeDef::Decimal { scale },
    }
}

enum RecordFields<'a> {
    Record(&'a PlanTable<u32, FieldType>),
    Row(&'a super::super::schema::Fields),
}

impl RecordFields<'_> {
    fn get(&self, id: u32) -> Option<&FieldType> {
        match self {
            Self::Record(fields) => fields.get(&id),
            Self::Row(fields) => fields.get(&FieldId(id)),
        }
    }
}
