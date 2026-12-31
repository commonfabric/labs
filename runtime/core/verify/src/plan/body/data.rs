//! Local data and numeric operations.

use super::*;
use kind::{BOOL, DECIMAL, INT, NUMBER};

impl InstructionCheck<'_, '_, '_> {
    /// Checks operands in source order before the result. Fixed signatures
    /// have homogeneous operands and yield no reference origins.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn fixed(
        &self,
        first: ValueId,
        second: Option<ValueId>,
        signature: &'static [u16; 2],
    ) -> Check<u128> {
        let &[input, output] = signature;
        require(kind::accepts(self.ty(first)?, input), OperandType)?;
        if let Some(id) = second {
            require(kind::accepts(self.ty(id)?, input), OperandType)?;
        }
        self.result_kind(output)?;
        Ok(0)
    }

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
                self.result(&TypeDef::Null)?;
                0
            }
            Operation::BlobType { value } | Operation::BlobSize { value } => {
                self.operand(*value, &TypeDef::Blob)?;
                self.result(if matches!(operation, Operation::BlobSize { .. }) {
                    &TypeDef::Number
                } else {
                    &TypeDef::String
                })?;
                0
            }
            Operation::BlobEq { left, right } => {
                self.operand(*left, &TypeDef::Blob)?;
                self.operand(*right, &TypeDef::Blob)?;
                self.result(&TypeDef::Bool)?;
                0
            }
            Operation::Not { value } => self.fixed(*value, None, &[BOOL, BOOL])?,
            Operation::NumberNegate { value } => self.fixed(*value, None, &[NUMBER, NUMBER])?,
            Operation::IntNegate { value } => self.fixed(*value, None, &[INT, INT])?,
            Operation::OptionalIsSome { value } => {
                self.fixed(*value, None, &[kind::OPTIONAL, BOOL])?
            }
            Operation::UnionTag { value } => self.fixed(*value, None, &[kind::UNION, INT])?,
            Operation::ArrayLen { array } => {
                self.fixed(*array, None, &[kind::ARRAY_OR_BYTES, INT])?
            }
            Operation::ContextNumber { value } => {
                self.fixed(*value, None, &[kind::DATE | kind::TIME, NUMBER])?
            }
            Operation::BoolEq { left, right } => self.fixed(*left, Some(*right), &[BOOL, BOOL])?,
            Operation::NumberArithmetic { left, right, .. } => {
                self.fixed(*left, Some(*right), &[NUMBER, NUMBER])?
            }
            Operation::NumberCompare { left, right, .. } => {
                self.fixed(*left, Some(*right), &[NUMBER, BOOL])?
            }
            Operation::IntArithmetic { op, left, right } => {
                require(!matches!(op, Arithmetic::Power), InvalidNumericOperation)?;
                self.fixed(*left, Some(*right), &[INT, INT])?
            }
            Operation::IntCompare { left, right, .. } => {
                self.fixed(*left, Some(*right), &[INT, BOOL])?
            }
            Operation::DecimalCompare { left, right, .. } => {
                self.fixed(*left, Some(*right), &[DECIMAL, BOOL])?
            }
            Operation::Distance { left, right, .. } => {
                self.fixed(*left, Some(*right), &[kind::VECTOR, NUMBER])?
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
            Operation::DecimalNegate { value } => {
                self.result(&TypeDef::Decimal {
                    scale: self.decimal(*value)?,
                })?;
                0
            }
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
                if matches!(
                    *op,
                    LibraryOpId::SPACE_MEMBERS | LibraryOpId::VIEWER_MEMBERS
                ) {
                    require(regex.is_none(), OperandType)?;
                    let args = if *op == LibraryOpId::VIEWER_MEMBERS {
                        let (reader, rest) = arguments.split_first().ok_or(OperandType)?;
                        self.operand(*reader, &TypeDef::Principal)?;
                        rest
                    } else {
                        arguments.as_slice()
                    };
                    require(args.len() <= 1, OperandType)?;
                    if let Some(id) = args.first() {
                        require(
                            matches!(
                                self.ty(*id)?,
                                TypeDef::Row { .. }
                                    | TypeDef::Reference {
                                        kind: RefKind::Instance { .. } | RefKind::RowRef { .. }
                                    }
                            ),
                            InvalidReferenceKind,
                        )?;
                    }
                    let TypeDef::Array { element } = self.outcome()? else {
                        return Err(InvalidBinding);
                    };
                    s.member_record(*element)?;
                    return Ok(0);
                }
                if op.is_json() {
                    let ([value], Some(shape)) = (arguments.as_slice(), regex) else {
                        return Err(LibraryArity(*op));
                    };
                    let ty = s.json_constant(*shape)?;
                    match *op {
                        LibraryOpId::JSON_PARSE => {
                            self.operand(*value, &TypeDef::String)?;
                            self.exact_result(Some(ty))?;
                        }
                        LibraryOpId::JSON_DECODE => {
                            self.operand(*value, &TypeDef::Opaque)?;
                            self.decoded(ty)?;
                        }
                        _ => {
                            // An absent value has no text.
                            require(!matches!(s.ty(ty)?, TypeDef::Optional { .. }), OperandType)?;
                            self.typed(*value, ty)?;
                            self.result(&TypeDef::String)?;
                        }
                    }
                    return Ok(0);
                }
                if *op == LibraryOpId::UNAVAILABLE {
                    let [arg] = arguments.as_slice() else {
                        return Err(OperandType);
                    };
                    self.value(*arg)?;
                    require(regex.is_none(), OperandType)?;
                    self.result(&TypeDef::Bool)?;
                    return Ok(0);
                }
                if let Some((kind, receiver, field)) = op.member_parts() {
                    require(regex.is_none(), OperandType)?;
                    let (first, rest) = arguments.split_first().ok_or(OperandType)?;
                    self.typed(*first, receiver)?;
                    let RefKind::Instance { interface } = *s.reference(receiver)? else {
                        return Err(InvalidReferenceKind);
                    };
                    let contract = s.interface(interface)?;
                    if kind == LibraryOpId::MEMBER_WINDOW {
                        let required = contract.outputs.get(&field).ok_or(InvalidBinding)?;
                        require(
                            self.body.function.kind == FunctionKind::Pure
                                && s.plan.interface.requires.contains_key(&interface)
                                && matches!(s.ty(required.ty.ty)?, TypeDef::Array { .. })
                                && !required.ty.optional
                                && required.ty.requires_integrity.is_none(),
                            InvalidBinding,
                        )?;
                        let (&count, predicate) = rest.split_first().ok_or(OperandType)?;
                        require(
                            self.ty(count)? == &TypeDef::Int
                                && matches!(self.value(count)?.tag, Tag::Index(0..=4096)),
                            OperandType,
                        )?;
                        match predicate {
                            [] => {}
                            [column, needle] => {
                                let Tag::Index(id) = self.value(*column)?.tag else {
                                    return Err(OperandType);
                                };
                                let TypeDef::Array { element } = s.ty(required.ty.ty)? else {
                                    return Err(InvalidBinding);
                                };
                                let TypeDef::Record { fields } = s.ty(*element)? else {
                                    return Err(OperandType);
                                };
                                let field = fields.get(&id).ok_or(OperandType)?;
                                require(
                                    !field.optional
                                        && field.requires_integrity.is_none()
                                        && s.ty(field.ty)? == &TypeDef::String
                                        && self.ty(*column)? == &TypeDef::Int
                                        && self.ty(*needle)? == &TypeDef::String,
                                    OperandType,
                                )?;
                            }
                            _ => return Err(OperandType),
                        }
                        self.exact_result(Some(required.ty.ty))?;
                        return Ok(0);
                    }
                    if kind == LibraryOpId::MEMBER_QUERY {
                        require(self.body.function.kind == FunctionKind::Pure, InvalidRule)?;
                        let contract = s
                            .plan
                            .interface
                            .requires
                            .get(&interface)
                            .ok_or(InvalidBinding)?;
                        let query = contract
                            .queries
                            .get(&ExportQueryId(field.0))
                            .ok_or(InvalidBinding)?;
                        let ([arg], [parameter]) = (rest, query.parameters.as_slice()) else {
                            return Err(OperandType);
                        };
                        require(
                            matches!(parameter.source, ParameterSource::Caller)
                                && !matches!(s.ty(query.row_type)?, TypeDef::Row { .. }),
                            InvalidBinding,
                        )?;
                        self.typed(*arg, parameter.ty)?;
                        self.exact_result(Some(query.row_type))?;
                        return Ok(0);
                    }
                    if matches!(
                        kind,
                        LibraryOpId::MEMBER_UNAVAILABLE
                            | LibraryOpId::MEMBER_SYNCING
                            | LibraryOpId::VIEW_UNAVAILABLE
                    ) {
                        require(
                            rest.is_empty()
                                && if kind == LibraryOpId::VIEW_UNAVAILABLE {
                                    field.0 == 0 && self.presents(contract)?
                                } else {
                                    contract.outputs.contains_key(&field)
                                },
                            InvalidBinding,
                        )?;
                        self.result(&TypeDef::Bool)?;
                        return Ok(0);
                    }
                    if kind == LibraryOpId::MEMBER_VIEW {
                        require(
                            rest.is_empty() && field.0 == 0 && self.presents(contract)?,
                            InvalidBinding,
                        )?;
                        let TypeDef::Optional { value } = self.outcome()? else {
                            return Err(ResultType);
                        };
                        require(s.ty(*value)? == &TypeDef::Bool, ResultType)?;
                    } else {
                        let export = contract.outputs.get(&field).ok_or(InvalidBinding)?;
                        if kind == LibraryOpId::MEMBER_VALUE {
                            require(rest.is_empty(), OperandType)?;
                            self.field_result(&export.ty)?;
                        } else {
                            require(
                                s.plan
                                    .interface
                                    .text_contracts
                                    .get(&interface)
                                    .is_some_and(|m| m.contains_key(&field)),
                                InvalidBinding,
                            )?;
                            if kind == LibraryOpId::MEMBER_VERSION {
                                require(rest.is_empty(), OperandType)?;
                                self.result(&TypeDef::Number)?;
                            } else {
                                self.member_range(rest)?;
                            }
                        }
                    }
                    return Ok(UNBOUND);
                }
                if op.is_text_field() {
                    require(regex.is_none(), OperandType)?;
                    return self.text_field(*op, arguments);
                }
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
            Operation::RecordNew { fields } => {
                self.record_fields(self.result.ok_or(ResultType)?, fields, true)?
            }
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
                value.provenance.origins | self.record_fields(value.ty, fields, false)?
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
                self.optional_result(value.ty)?;
                value.provenance.origins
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
                self.result_kind(kind::BOOL)?;
                0
            }
            Operation::ArrayNew { elements } => {
                let element = self.array_result()?;
                self.elements(elements, *element)?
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
                    OutOfRange::Absent => self.optional_result(element)?,
                }
                self.array_origins(array, element)
            }
            Operation::ArrayPush { array, value } => {
                let (array, element) = self.array(*array)?;
                let value = self.typed(*value, element)?;
                self.result_kind(kind::INT)?;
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
                let element = self.array_result()?;
                let ty = self.result.ok_or(ResultType)?;
                arrays.iter().try_fold(0, |bits, &id| -> Check<_> {
                    Ok(bits | self.array_origins(self.typed(id, ty)?, *element))
                })?
            }
            Operation::ArrayPop { array } | Operation::ArrayShift { array } => {
                let (_, element) = self.array(*array)?;
                self.optional_result(element)?;
                // Array writes can change which reference this returns.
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
            Operation::ArrayReverse { array } => self.same_array(*array)?,
            Operation::ArraySort {
                array,
                compare,
                captures,
            } => {
                let (array, element) = self.array(*array)?;
                let (params, result) = s.pure(*compare)?;
                require(params.starts_with(&[element, element]), FunctionSignature)?;
                let mut values = self.arguments(captures, &params[2..], FunctionSignature)?;
                let item = Value::new(element, self.array_origins(array, element));
                values.extend([item, item]);
                values.rotate_right(2);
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
                        self.optional_result(*value)?;
                        map.provenance.origins
                    }
                    Operation::MapSet { value: id, .. } => {
                        self.exact_result(Some(map.ty))?;
                        map.provenance.origins
                            | key.provenance.origins
                            | self.typed(*id, *value)?.provenance.origins
                    }
                    _ => {
                        self.result_kind(kind::BOOL)?;
                        0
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
                    Operation::MapSize { .. } => self.result_kind(kind::INT)?,
                    Operation::MapClear { .. } => self.exact_result(Some(map.ty))?,
                    _ => {
                        let element = self.array_result()?;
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
                if matches!(
                    operation,
                    Operation::SetHas { .. } | Operation::SetDelete { .. }
                ) {
                    self.result_kind(kind::BOOL)?;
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
                    Operation::SetSize { .. } => self.result_kind(kind::INT)?,
                    Operation::SetClear { .. } => self.exact_result(Some(set.ty))?,
                    _ => self.result(&TypeDef::Array { element: *element })?,
                }
                set.provenance.origins
            }
            Operation::RefEq { left, right } => {
                let left = self.value(*left)?;
                self.schema().reference(left.ty)?;
                self.typed(*right, left.ty)?;
                self.result_kind(kind::BOOL)?;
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
                        require(
                            s.search_vector_type(element)?
                                == s.search_vector_type(self.value(*target)?.ty)?,
                            OperandType,
                        )?;
                    }
                }
                use SearchField::*;
                const RANK: &[SearchField] = &[Scalar(INT), Scalar(NUMBER), Matches];
                let fields = if matches!(spec, SearchSpec::Text { .. }) {
                    RANK
                } else {
                    &RANK[..2]
                };
                s.search_record(*self.array_result()?, fields, None)?;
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
                self.result_kind(kind::BOOL)?;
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
                let element = self.array_result()?;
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
        records.push(PlanMap::from_entries(entries));
        Ok(Provenance {
            origins,
            record: Some(index),
            array: None,
        })
    }

    fn decimal(&self, id: ValueId) -> Check<u32> {
        let TypeDef::Decimal { scale } = self.ty(id)? else {
            return Err(OperandType);
        };
        Ok(*scale)
    }

    /// Reports whether an instance of the interface has a default view.
    fn presents(&self, contract: &MinimumInterface) -> Check<bool> {
        self.schema().charge_scan(contract.queries.len())?;
        Ok(contract
            .queries
            .values()
            .any(|q| q.name.current.index_key() == b"[UI]"))
    }

    fn record_fields(&self, ty: TypeId, entries: &[RecordEntry], complete: bool) -> Check<u128> {
        let fields = match self.schema().ty(ty)? {
            TypeDef::Record { fields } => RecordFields::Record(fields),
            TypeDef::Row { fields } if complete => RecordFields::Row(fields),
            TypeDef::Reference { .. } => return Err(InvalidReferenceOrigin),
            _ => return Err(ResultType),
        };
        require(entries.len() <= fields.len(), OperandType)?;
        let duplicate = first_duplicate(entries.iter().map(|entry| entry.field));
        let mut supplied = 0;
        let mut origins = 0;
        for (index, entry) in entries.iter().enumerate() {
            let field = fields
                .get(entry.field)
                .ok_or(UnknownField(FieldId(entry.field)))?;
            require(duplicate != Some(index), OperandType)?;
            let value = self.value(entry.value)?;
            if value.ty != field.ty {
                // On creation an optional operand can leave a column absent
                // (LANG-19). The same default and use checks apply as when
                // the column does not occur in the record at all.
                require(
                    (field.optional
                        || (matches!(fields, RecordFields::Row(_))
                            && !matches!(
                                self.schema().ty(field.ty)?,
                                TypeDef::Optional { .. } | TypeDef::Available { .. }
                            )))
                        && matches!(self.schema().ty(value.ty)?, TypeDef::Optional { value } if *value == field.ty),
                    OperandType,
                )?;
            } else {
                supplied += usize::from(!field.optional);
            }
            origins |= value.provenance.origins;
        }
        if complete && supplied != self.schema().required_fields(ty) {
            self.defaults_fill(ty, entries)?;
        }
        Ok(origins)
    }

    /// Whether a checked record of a new row leaves out a required field.
    pub(super) fn partial(&self, ty: TypeId, entries: &[RecordEntry]) -> bool {
        let Ok(TypeDef::Row { fields }) = self.schema().ty(ty) else {
            return false;
        };
        let supplied = entries.iter().filter(|entry| {
            fields
                .get(&FieldId(entry.field))
                .is_some_and(|field| !field.optional && self.supplied(entry, field))
        });
        supplied.count() != self.schema().required_fields(ty)
    }

    fn supplied(&self, entry: &RecordEntry, field: &FieldType) -> bool {
        self.slot(entry.value)
            .is_some_and(|value| value.ty == field.ty)
    }

    /// Requires a default for each field that the record of a new row leaves
    /// out, in every relation that can hold the row (LANG-19).
    fn defaults_fill(&self, ty: TypeId, entries: &[RecordEntry]) -> Check {
        let TypeDef::Row { fields } = self.schema().ty(ty)? else {
            return Err(OperandType);
        };
        let relations = self.schema().relations_for(ty)?;
        require(!relations.is_empty(), OperandType)?;
        for &id in relations {
            let relation = self.schema().relation(id)?;
            self.schema()
                .charge(scan_work(fields.len() * entries.len()))?;
            for (id, field) in fields.iter() {
                require(
                    field.optional
                        || entries
                            .iter()
                            .any(|entry| entry.field == id.0 && self.supplied(entry, field))
                        || relation
                            .fields
                            .get(id)
                            .is_some_and(|field| field.default.is_some()),
                    OperandType,
                )?;
            }
        }
        Ok(())
    }

    fn array(&self, id: ValueId) -> Check<(&Value, TypeId)> {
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
        require(kind::accepts(self.ty(index)?, kind::INDEX), OperandType)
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
