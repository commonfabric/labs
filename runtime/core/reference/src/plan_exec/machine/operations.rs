//! Evaluation of the plan instruction table.

use std::collections::BTreeMap;

use commonfabric_core_ir::plan::*;
use commonfabric_core_kernel::{Access, PrincipalClaim};
use commonfabric_core_oplib::{collections::MAX_MEDIA_TYPE, profile::BootstrapLibraryOp, vector};

use super::{Datum, Failure, Frame, Machine, RunFault, Slot, Step, Value};
use crate::plan_exec::{Change, CollectionEdit, Destination, Read, Reference, library, numeric};

impl Machine<'_, '_, '_> {
    pub(super) fn constant(&mut self, id: ConstantId) -> Step<Datum> {
        let Some(Constant::Value { value, .. }) = self.plan.constants.get(id.0 as usize) else {
            return Err(RunFault::InvalidPlan.into());
        };
        let mut stack = vec![(value, 0)];
        while let Some((value, depth)) = stack.pop() {
            if depth > commonfabric_core_oplib::collections::MAX_DEPTH {
                return Err(RunFault::ResourceLimit.into());
            }
            let size = match value {
                Literal::String { value } => value.index_key().len(),
                Literal::Bytes { value } | Literal::Opaque { value } => value.0.len(),
                Literal::Vector { components, .. } => components.len().saturating_mul(4),
                Literal::Record { fields } => {
                    stack.extend(fields.iter().map(|f| (&f.value, depth + 1)));
                    fields.len().saturating_mul(32)
                }
                Literal::Array { elements } => {
                    stack.extend(elements.iter().map(|value| (value, depth + 1)));
                    elements.len().saturating_mul(32)
                }
                Literal::Union { payload, .. } | Literal::Some { value: payload } => {
                    stack.push((payload, depth + 1));
                    0
                }
                _ => 0,
            };
            self.charge(1 + size as u64)?;
            self.allocate(32 + size)?;
        }
        let label = self.operation_label()?;
        Ok(Datum::new(Value::literal(value, &label), label))
    }

    /// An optional field of a record holds the value itself, or no value. Its
    /// one label covers the presence and the value.
    fn record_field(&mut self, ty: Option<TypeId>, id: u32, value: Datum) -> Step<Datum> {
        let types = &self.plan.types;
        let (Some(TypeDef::Record { fields }), Value::Some(content)) =
            (ty.and_then(|ty| types.get(ty.0 as usize)), &*value.value)
        else {
            return Ok(value);
        };
        let field = fields.get(&id).ok_or(RunFault::InvalidPlan)?;
        let ty = types
            .get(field.ty.0 as usize)
            .ok_or(RunFault::InvalidPlan)?;
        if !field.optional || matches!(ty, TypeDef::Optional { .. } | TypeDef::Available { .. }) {
            return Ok(value);
        }
        let mut content = content.clone();
        content.label = self.labels.observe(&content.label, &value.label)?;
        Ok(content)
    }

    fn record_entries(
        &mut self,
        frame: &Frame<'_>,
        ty: Option<TypeId>,
        fields: &[RecordEntry],
        mut entries: BTreeMap<u32, Datum>,
    ) -> Step<BTreeMap<u32, Datum>> {
        self.charge(fields.len() as u64)?;
        self.members(|vm| {
            for field in fields {
                let value = vm.part(frame, field.value)?;
                entries.insert(field.field, vm.record_field(ty, field.field, value)?);
            }
            Ok(entries)
        })
    }

    fn embedding(&mut self, frame: &Frame<'_>, sink: &str, text: ValueId) -> Step<Value> {
        let mut input = self.arg(frame, text)?;
        let binding = self
            .environment
            .world
            .embeddings
            .get(sink)
            .filter(|binding| binding.dimension > 0)
            .ok_or(RunFault::PolicyUnavailable)?;
        input.label = self.operation_label()?;
        let asking = self.environment.clearance;
        let sent = self
            .labels
            .may_send(asking, &input.label, binding.recipient)?;
        let response = if sent == Access::Allowed {
            let mut response = self.read(Read::Embedding {
                sink: sink.to_owned(),
                model: binding.model,
                dimension: binding.dimension,
                text: input,
            })?;
            self.use_read_label(&binding.response)?;
            response.label = self.operation_label()?;
            response
        } else {
            // SEARCH-32 exposes a labeled error without contacting the sink.
            self.branch_on()?;
            Datum::new(
                Value::Text(Text::from("The service may not receive this text")),
                input.label,
            )
        };
        let label = response.label.clone();
        let mut fields = BTreeMap::new();
        let pending = match &*response.value {
            Value::Undefined => true,
            Value::Text(_) => {
                fields.insert(0, response);
                false
            }
            Value::Vector { origin, components } if binding.accepts(origin, components) => {
                fields.insert(2, response);
                false
            }
            _ => return Err(RunFault::InvalidValue.into()),
        };
        fields.insert(1, Datum::new(Value::Bool(pending), label));
        Ok(Value::Record(fields))
    }

    pub(super) fn operation(
        &mut self,
        frame: &Frame<'_>,
        instruction: &Instruction,
        calls: usize,
    ) -> Step<Option<Slot>> {
        use Operation::*;
        let value = match &instruction.operation {
            Constant { constant } => return Ok(Some(Slot::immutable(self.constant(*constant)?))),
            Null => Value::Null,
            Not { value } => {
                let value = self.arg(frame, *value)?;
                let Value::Bool(value) = &*value.value else {
                    return Err(RunFault::InvalidValue.into());
                };
                Value::Bool(!value)
            }
            BoolEq { left, right } | EnumEq { left, right } | BlobEq { left, right } => {
                let left = self.arg(frame, *left)?.value;
                let right = self.arg(frame, *right)?.value;
                if matches!(*left, Value::Reason(_)) || matches!(*right, Value::Reason(_)) {
                    return Err(RunFault::InvalidValue.into());
                }
                Value::Bool(left == right)
            }
            RefEq { left, right } => {
                let left = self.arg(frame, *left)?;
                let right = self.arg(frame, *right)?;
                let left = self.freeze(left, 0)?;
                let right = self.freeze(right, 0)?;
                self.inspect(&left, true)?;
                self.inspect(&right, true)?;
                Value::Bool(match (Self::reference(&left)?, Self::reference(&right)?) {
                    (
                        Reference::Field {
                            row: a, field: fa, ..
                        },
                        Reference::Field {
                            row: b, field: fb, ..
                        },
                    ) => a == b && fa == fb,
                    _ => left.value == right.value,
                })
            }
            NumberArithmetic { op, left, right } | IntArithmetic { op, left, right } => {
                let (left, right) = (self.arg(frame, *left)?, self.arg(frame, *right)?);
                if matches!(&instruction.operation, IntArithmetic { .. })
                    || matches!(op, Arithmetic::Power)
                {
                    self.branch_on()?;
                }
                numeric::arithmetic(op, &left.value, &right.value, &mut self.fuel)?
            }
            DecimalArithmetic {
                op,
                left,
                right,
                scale,
                rounding,
            } => {
                let (left, right) = (self.arg(frame, *left)?, self.arg(frame, *right)?);
                self.branch_on()?;
                numeric::decimal_arithmetic(
                    op,
                    &left.value,
                    &right.value,
                    *scale,
                    rounding.as_ref(),
                    &mut self.fuel,
                )?
            }
            NumberCompare { op, left, right }
            | IntCompare { op, left, right }
            | DecimalCompare { op, left, right } => {
                let (left, right) = (self.arg(frame, *left)?, self.arg(frame, *right)?);
                if matches!(&instruction.operation, DecimalCompare { .. }) {
                    self.branch_on()?;
                }
                numeric::comparison(op, &left.value, &right.value, &mut self.fuel)?
            }
            NumberNegate { value } | IntNegate { value } | DecimalNegate { value } => {
                let value = self.arg(frame, *value)?;
                if !matches!(&instruction.operation, NumberNegate { .. }) {
                    self.branch_on()?;
                }
                numeric::negate(&value.value, &mut self.fuel)?
            }
            Convert {
                from,
                to,
                value,
                loss,
            } => {
                let value = self.arg(frame, *value)?;
                self.branch_on()?;
                numeric::convert(from, to, &value.value, loss, &mut self.fuel)?
            }
            Library {
                op,
                arguments,
                regex,
            } => {
                if let Some(from) = BootstrapLibraryOp::elements_from(op.0)
                    && self.environment.library.contains_key(op)
                {
                    return self.choose_elements(frame, *op, from, arguments);
                }
                let arguments = self.frozen_args(frame, arguments)?;
                self.branch_on()?;
                let in_place = self
                    .environment
                    .library
                    .get(op)
                    .is_some_and(|op| op.reads_in_place());
                for argument in &arguments {
                    self.inspect(argument, !in_place)?;
                    if in_place {
                        self.branch_on()?;
                        self.charge(1)?;
                    }
                }
                let label = self.operation_label()?;
                let value = if op.is_json() {
                    let ([value], Some(shape)) = (arguments.as_slice(), regex) else {
                        return Err(RunFault::InvalidPlan.into());
                    };
                    library::json(self.plan, *op, value, *shape, &label, &mut self.fuel)?
                } else {
                    let op = self
                        .environment
                        .library
                        .get(op)
                        .ok_or(RunFault::UnknownLibraryOperation)?;
                    let regex = regex
                        .map(|id| {
                            self.plan
                                .constants
                                .get(id.0 as usize)
                                .ok_or(RunFault::InvalidPlan)
                        })
                        .transpose()?;
                    op.run(&arguments, regex, &label, &mut self.fuel)?
                };
                // An array is new, so the function can change it.
                let mutable = matches!(value, Value::Array(_));
                let mut result = self.result(value, mutable)?;
                if BootstrapLibraryOp::keeps_writer(op.0)
                    && let [text] = arguments.as_slice()
                {
                    let label = &mut result.datum.label;
                    *label = self.labels.with_writer(label, &text.label)?;
                }
                return Ok(Some(result));
            }
            RecordNew { fields } => Value::Record(self.record_entries(
                frame,
                instruction.result,
                fields,
                BTreeMap::new(),
            )?),
            RecordGet { record, field } => {
                let value = self.arg(frame, *record)?;
                let Value::Record(fields) = &*value.value else {
                    return Err(RunFault::InvalidValue.into());
                };
                if let Some(field) = fields.get(field) {
                    return self.select(field);
                } else {
                    Value::Undefined
                }
            }
            RecordWith { record, fields } => {
                let record = self.arg(frame, *record)?;
                let Value::Record(previous) = &*record.value else {
                    return Err(RunFault::InvalidValue.into());
                };
                self.branch_on()?;
                self.charge(previous.len() as u64)?;
                let previous = previous.clone();
                Value::Record(self.record_entries(frame, instruction.result, fields, previous)?)
            }
            OptionalNone => Value::Undefined,
            OptionalSome { value } => Value::Some(self.members(|vm| vm.part(frame, *value))?),
            OptionalIsSome { value } => {
                let value = self.arg(frame, *value)?;
                self.branch_on()?;
                Value::Bool(*value.value != Value::Undefined)
            }
            OptionalGet { value } => {
                let value = self.arg(frame, *value)?;
                self.branch_on()?;
                match &*value.value {
                    Value::Undefined => return Err(RunFault::Range.into()),
                    Value::Some(inner) => {
                        return self.select(inner);
                    }
                    // Map and array lookups use the selected datum directly.
                    _ => return self.select(&value),
                }
            }
            UnionNew { tag, value } => {
                let payload = self.members(|vm| vm.part(frame, *value))?;
                Value::Union { tag: *tag, payload }
            }
            UnionTag { value } => {
                let value = self.arg(frame, *value)?;
                let Value::Union { tag, .. } = &*value.value else {
                    return Err(RunFault::InvalidValue.into());
                };
                Value::Int(i64::from(*tag))
            }
            UnionGet { union, tag } => {
                let value = self.arg(frame, *union)?;
                self.branch_on()?;
                let Value::Union {
                    tag: actual,
                    payload,
                } = &*value.value
                else {
                    return Err(RunFault::InvalidValue.into());
                };
                if tag != actual {
                    return Err(RunFault::Range.into());
                }
                return self.select(payload);
            }
            ArrayNew { .. }
            | ArrayLen { .. }
            | ArrayGet { .. }
            | ArrayPush { .. }
            | ArraySet { .. }
            | ArraySlice { .. }
            | ArrayConcat { .. }
            | ArrayPop { .. }
            | ArrayShift { .. }
            | ArraySplice { .. }
            | ArrayReverse { .. }
            | ArrayFill { .. }
            | ArraySort { .. } => return self.array(frame, instruction, calls),
            MapNew { .. }
            | MapGet { .. }
            | MapSet { .. }
            | MapHas { .. }
            | MapDelete { .. }
            | MapSize { .. }
            | MapEntries { .. }
            | MapClear { .. }
            | SetNew { .. }
            | SetAdd { .. }
            | SetHas { .. }
            | SetDelete { .. }
            | SetSize { .. }
            | SetValues { .. }
            | SetClear { .. } => return self.keyed(frame, instruction),
            RowSeek {
                relation,
                index,
                values,
                first,
            } => {
                let args = self.frozen_args(frame, values)?;
                return self.seek_rows(*relation, *index, &args, *first).map(Some);
            }
            RowScan { relation } => self.scan_references(*relation)?,
            RowProbe {
                relation,
                row,
                field,
                reason,
            } => {
                let link = self.arg(frame, *row)?;
                let key = Self::row_key(&link)?;
                if key.relation != *relation {
                    return Err(RunFault::InvalidValue.into());
                }
                // The reference interpreter has only local, loaded relations.
                match self.read_field(key, *field, &link) {
                    Ok(_) => Value::Bool(false),
                    Err(Failure::Run(RunFault::MissingRow)) if self.removed(key) => {
                        Value::Bool(reason.is_none_or(|wanted| wanted == UnavailableReason::Error))
                    }
                    Err(failure) => return Err(failure),
                }
            }
            MyRole { .. } => Value::Reason(UnavailableReason::Refused),
            PrincipalOf { values, kind } => {
                let fields = self.args(frame, values)?;
                let observed = self.operation_label()?;
                let (subject, label) = self.labels.principal_of(
                    self.environment.clearance,
                    fields.iter().map(|v| &v.label),
                    &observed,
                    match *kind {
                        atom_kind::REPRESENTS_PRINCIPAL => PrincipalClaim::Represents,
                        atom_kind::AUTHORED_FOR => PrincipalClaim::AuthoredFor,
                        _ => PrincipalClaim::AuthoredBy,
                    },
                )?;
                let result = if let Some(reason) = fields.iter().find_map(|v| match *v.value {
                    Value::Reason(r) => Some(r),
                    _ => None,
                }) {
                    Value::Reason(reason)
                } else if let Some(name) = subject {
                    let principal = Value::Principal(Text::from(name.as_str()));
                    self.allocate_value(&principal)?;
                    Value::Some(Datum::new(principal, label.clone()))
                } else {
                    Value::Undefined
                };
                self.allocate_value(&result)?;
                return Ok(Some(Slot::immutable(Datum::new(result, label))));
            }
            RowResolve { relation, row } => {
                let link = self.arg(frame, *row)?;
                let key = Self::row_key(&link)?;
                if matches!(
                    instruction
                        .result
                        .map(|id| self
                            .plan
                            .types
                            .get(id.0 as usize)
                            .ok_or(RunFault::InvalidPlan))
                        .transpose()?,
                    Some(TypeDef::Optional { .. })
                ) {
                    // A membership probe observes the requested collection even for
                    // a reference owned by another relation of the same row type.
                    if key.relation != *relation {
                        let label = self.relation_existence(*relation)?;
                        self.use_read_label(&label)?;
                        Value::Undefined
                    } else if self.exists(&link)? {
                        Value::Some(link)
                    } else {
                        Value::Undefined
                    }
                } else {
                    if key.relation != *relation {
                        return Err(RunFault::InvalidValue.into());
                    }
                    self.existence(key, &link)?.ok_or(RunFault::MissingRow)?;
                    return self.select(&link);
                }
            }
            RowMoveAfter { row, previous } => {
                let link = self.arg(frame, *row)?;
                let anchor = self.arg(frame, *previous)?;
                let key = Self::row_key(&link)?;
                let before = Self::row_key(&anchor)?;
                if key.relation != before.relation {
                    return Err(RunFault::InvalidValue.into());
                }
                self.existence(key, &link)?.ok_or(RunFault::MissingRow)?;
                self.existence(before, &anchor)?
                    .ok_or(RunFault::MissingRow)?;
                if key != before {
                    self.stage(
                        frame,
                        Destination::Membership(key.relation),
                        Change::MoveAfter(key.clone(), before.clone()),
                    )?;
                }
                return Ok(None);
            }
            RowGet { row, field } => {
                let link = self.arg(frame, *row)?;
                if let Value::Record(fields) = &*link.value {
                    return match fields.get(&field.0) {
                        Some(value) => self.select(value),
                        None => self.result(Value::Undefined, false).map(Some),
                    };
                }
                return Ok(Some(Slot::immutable(self.read_field(
                    Self::row_key(&link)?,
                    *field,
                    &link,
                )?)));
            }
            RowExists { row } => {
                let link = self.arg(frame, *row)?;
                Value::Bool(matches!(&*link.value, Value::Record(_)) || self.exists(&link)?)
            }
            FieldGet { reference } => {
                let link = self.arg(frame, *reference)?;
                let Reference::Field { row, field, .. } = Self::reference(&link)? else {
                    return Err(RunFault::InvalidValue.into());
                };
                return Ok(Some(Slot::immutable(self.read_field(row, *field, &link)?)));
            }
            RowCreate {
                relation,
                site,
                record,
            } => {
                let record = self.arg(frame, *record)?;
                self.create_row(frame, *relation, *site, &record)?
            }
            RowSet { row, field, value } => {
                let link = self.arg(frame, *row)?;
                let value = self.arg(frame, *value)?;
                self.write_field(frame, Self::row_key(&link)?, *field, &link, value)?;
                return Ok(None);
            }
            RowRemove { row } => {
                let link = self.arg(frame, *row)?;
                self.remove_row(frame, &link)?;
                return Ok(None);
            }
            FieldSet { reference, value } => {
                let link = self.arg(frame, *reference)?;
                let value = self.arg(frame, *value)?;
                let Reference::Field {
                    row,
                    field,
                    writable: true,
                } = Self::reference(&link)?
                else {
                    self.branch_on()?;
                    return Err(RunFault::InvalidValue.into());
                };
                self.write_field(frame, row, *field, &link, value)?;
                return Ok(None);
            }
            Query {
                query,
                arguments,
                cardinality,
            } => {
                let arguments = self.frozen_args(frame, arguments)?;
                return Ok(Some(Slot::immutable(self.query(
                    *query,
                    arguments,
                    cardinality,
                    calls,
                )?)));
            }
            QueryRef {
                reference,
                arguments,
                cardinality,
            } => {
                let reference = self.arg(frame, *reference)?;
                let arguments = self.frozen_args(frame, arguments)?;
                return self.relational(Read::QueryRef(reference, arguments, cardinality.clone()));
            }
            TextSearch { query, arguments } => {
                let arguments = self.frozen_args(frame, arguments)?;
                return self.relational(Read::TextSearch(*query, arguments));
            }
            Nearest { query, arguments } => {
                let arguments = self.frozen_args(frame, arguments)?;
                return self.relational(Read::Nearest(*query, arguments));
            }
            CollectionRead { collection } => {
                let collection = self.arg(frame, *collection)?;
                return self.relational(Read::Collection(collection));
            }
            CollectionPointRead {
                collection,
                reference,
            } => {
                let collection = self.arg(frame, *collection)?;
                let reference = self.arg(frame, *reference)?;
                return self.relational(Read::CollectionPoint(collection, reference));
            }
            OutputRead {
                output,
                cardinality,
            } => {
                let output = self.arg(frame, *output)?;
                return self.relational(Read::Output(output, cardinality.clone()));
            }
            CollectionAppend { collection, value }
            | CollectionInsert {
                collection, value, ..
            } => {
                let collection = self.arg(frame, *collection)?;
                let value = self.frozen_arg(frame, *value)?;
                self.inspect(&value, true)?;
                Self::storable(&value)?;
                let handle = Self::handle(&collection)?;
                let before = if let CollectionInsert { before, .. } = instruction.operation {
                    Some(self.arg(frame, before)?)
                } else {
                    None
                };
                let occurrence = self.occurrence(handle)?;
                let edit = match before {
                    Some(before) => CollectionEdit::Insert {
                        collection,
                        value,
                        before,
                        occurrence: occurrence.clone(),
                    },
                    None => CollectionEdit::Append {
                        collection,
                        value,
                        occurrence: occurrence.clone(),
                    },
                };
                self.stage(
                    frame,
                    Destination::Collection(handle),
                    Change::Collection(edit),
                )?;
                return Ok(Some(Slot::immutable(occurrence)));
            }
            CollectionMove {
                collection,
                occurrence,
                before,
            } => {
                let collection = self.arg(frame, *collection)?;
                let occurrence = self.arg(frame, *occurrence)?;
                let before = before.map(|value| self.arg(frame, value)).transpose()?;
                self.branch_on()?;
                let handle = Self::handle(&collection)?;
                let edit = CollectionEdit::Move {
                    collection,
                    occurrence,
                    before,
                };
                self.stage(
                    frame,
                    Destination::Collection(handle),
                    Change::Collection(edit),
                )?;
                return Ok(None);
            }
            CollectionRemove {
                collection,
                occurrence,
            } => {
                let collection = self.arg(frame, *collection)?;
                let occurrence = self.arg(frame, *occurrence)?;
                self.branch_on()?;
                let handle = Self::handle(&collection)?;
                let edit = CollectionEdit::Remove {
                    collection,
                    occurrence,
                };
                self.stage(
                    frame,
                    Destination::Collection(handle),
                    Change::Collection(edit),
                )?;
                return Ok(None);
            }
            PatternRef { sub_plan } => {
                self.plan
                    .sub_plans
                    .get(sub_plan)
                    .ok_or(RunFault::InvalidPlan)?;
                Value::Reference(Reference::Pattern {
                    use_id: *sub_plan,
                    bindings: BTreeMap::new(),
                })
            }
            PatternBind {
                reference,
                bindings,
            } => {
                let reference = self.arg(frame, *reference)?;
                self.pattern_bind(frame, &reference, bindings, false)?
            }
            InstanceCreate { sub_plan, bindings } => {
                let reference = Datum::new(
                    Value::Reference(Reference::Pattern {
                        use_id: *sub_plan,
                        bindings: BTreeMap::new(),
                    }),
                    self.operation_label()?,
                );
                return self.create_instance(frame, *sub_plan, &reference, bindings);
            }
            InstanceCreateRef {
                sub_plan,
                reference,
                bindings,
            } => {
                let reference = self.arg(frame, *reference)?;
                return self.create_instance(frame, *sub_plan, &reference, bindings);
            }
            LabelMeets { value, requirement } => {
                let value = self.arg(frame, *value)?;
                Value::Bool(self.meets_requirement(*requirement, &value.label)?)
            }
            BlobType { value } | BlobSize { value } => {
                let input = self.arg(frame, *value)?;
                let Value::Blob(file) = &*input.value else {
                    return Err(RunFault::InvalidValue.into());
                };
                if matches!(instruction.operation, BlobType { .. }) {
                    // The length can be private, and the memory that is left is
                    // not. So every media type costs as much as the longest.
                    let length = file.2.index_key().len();
                    self.allocate(MAX_MEDIA_TYPE.saturating_sub(length))?;
                    Value::Text(file.2.clone())
                } else {
                    Value::Number(Number::new(file.3 as f64))
                }
            }
            ContextNumber { value } => {
                let value = self.arg(frame, *value)?;
                match *value.value {
                    Value::Time(ticks) | Value::Date(ticks) => {
                        Value::Number(Number::new(ticks as f64))
                    }
                    _ => return Err(RunFault::InvalidValue.into()),
                }
            }
            RequireIntegrity { value, meets } => {
                let meets = self.arg(frame, *meets)?;
                self.branch_on()?;
                if *meets.value != Value::Bool(true) {
                    return Err(RunFault::ReadRefused.into());
                }
                let value = self.arg(frame, *value)?;
                return Ok(Some(Slot::immutable(self.with_branch(value)?)));
            }
            ReasonOf { .. } => return Err(RunFault::InvalidPlan.into()),
            SearchRanks { keys, target, spec } => {
                let keys = self.frozen_arg(frame, *keys)?;
                let target = self.arg(frame, *target)?;
                return self.search_ranks(&keys, &target, spec).map(Some);
            }
            ReasonIs { value, reason } => {
                let value = self.arg(frame, *value)?;
                let value = if let Value::Some(child) = &*value.value {
                    self.operand(&child.label)?;
                    &child.value
                } else {
                    &value.value
                };
                Value::Bool(**value == Value::Reason(*reason))
            }
            Send { handler, event } => {
                let event = self.frozen_arg(frame, *event)?;
                self.inspect(&event, true)?;
                self.stage(
                    frame,
                    Destination::Handler(*handler),
                    Change::Send(*handler, event),
                )?;
                return Ok(None);
            }
            Enqueue { effect, request } => {
                let request = self.frozen_arg(frame, *request)?;
                self.inspect(&request, true)?;
                self.stage(
                    frame,
                    Destination::Effect(*effect),
                    Change::Enqueue(*effect, request),
                )?;
                return Ok(None);
            }
            Space { action, subject } => {
                let subject = subject.map(|id| self.frozen_arg(frame, id)).transpose()?;
                if let Some(value) = &subject {
                    self.inspect(value, true)?;
                }
                self.stage(frame, Destination::Space, Change::Space(*action, subject))?;
                return Ok(None);
            }
            SendMember {
                member,
                interface,
                verb,
                event,
            } => {
                let member = self.arg(frame, *member)?;
                let event = self.frozen_arg(frame, *event)?;
                self.inspect(&event, true)?;
                self.stage(
                    frame,
                    Destination::Member(*interface, *verb),
                    Change::SendMember(member, *interface, *verb, event),
                )?;
                return Ok(None);
            }
            SendVerb { reference, event } => {
                let reference = self.arg(frame, *reference)?;
                let event = self.frozen_arg(frame, *event)?;
                self.inspect(&event, true)?;
                let handle = Self::handle(&reference)?;
                self.stage(
                    frame,
                    Destination::Verb(handle),
                    Change::SendVerb(reference, event),
                )?;
                return Ok(None);
            }
            Context { value } => {
                if self
                    .plan
                    .functions
                    .get(frame.function.0 as usize)
                    .ok_or(RunFault::InvalidPlan)?
                    .kind
                    != FunctionKind::Handler
                {
                    return Err(RunFault::InvalidPlan.into());
                }
                let datum = self
                    .environment
                    .world
                    .context
                    .get(value)
                    .ok_or(RunFault::PolicyUnavailable)?
                    .clone();
                self.use_read_label(&datum.label)?;
                (*datum.value).clone()
            }
            LocalGet { local } => {
                let mut slot = frame
                    .locals
                    .borrow()
                    .get(local.0 as usize)
                    .and_then(Clone::clone)
                    .ok_or(RunFault::InvalidPlan)?;
                let datum = self.datum(&slot)?;
                slot.datum.label = self.with_branch(datum)?.label;
                return Ok(Some(slot));
            }
            LocalSet { local, value } => {
                let mut slot = frame.slot(*value)?;
                let datum = self.datum(&slot)?;
                slot.datum.label = self.with_branch(datum)?.label;
                let mut locals = frame.locals.borrow_mut();
                *locals
                    .get_mut(local.0 as usize)
                    .ok_or(RunFault::InvalidPlan)? = Some(slot);
                return Ok(None);
            }
            Issue { .. } => {
                Value::Record([(1, Datum::new(Value::Bool(true), self.operation_label()?))].into())
            }
            Request {
                rule,
                arguments,
                owner,
            } => {
                if let Some(sink) = self.plan.embedding_sink(*rule) {
                    self.embedding(frame, sink, arguments[0])?
                } else {
                    if let Some(owner) = owner {
                        self.arg(frame, *owner)?;
                    }
                    let query = self.plan.rules[rule].query;
                    let arguments = self.frozen_args(frame, arguments)?;
                    let asked = self.query(query, arguments, &Cardinality::Many, calls)?;
                    // No answer is stored here, so the request is pending. Which
                    // request it is depends on everything that it holds.
                    let mut parts = vec![&asked];
                    while let Some(part) = parts.pop() {
                        self.operand(&part.label)?;
                        parts.extend(part.children());
                    }
                    Value::Record(
                        [(1, Datum::new(Value::Bool(true), self.operation_label()?))].into(),
                    )
                }
            }
            Embedding { sink, text } => self.embedding(frame, sink, *text)?,
            ToVector { numbers } => {
                let value = self.arg(frame, *numbers)?;
                self.inspect(&value, true)?;
                let Value::Array(values) = &*value.value else {
                    return Err(RunFault::InvalidValue.into());
                };
                let numbers = values
                    .iter()
                    .map(|value| numeric::as_number(&value.value))
                    .collect::<Result<Vec<_>, _>>()?;
                let vector = vector::Vector::new("numbers", &numbers, &mut self.fuel)
                    .map_err(numeric::fault)?;
                let components = vector
                    .components()
                    .iter()
                    .map(|n| Component::new(*n).map_err(|_| RunFault::Range))
                    .collect::<Result<_, _>>()?;
                Value::Vector {
                    origin: VectorOrigin::Numbers,
                    components,
                }
            }
            Distance {
                left,
                right,
                metric,
            } => {
                let left = self.arg(frame, *left)?;
                let right = self.arg(frame, *right)?;
                self.inspect(&left, true)?;
                self.inspect(&right, true)?;
                let left = self.vector(&left.value)?;
                let right = self.vector(&right.value)?;
                let metric = match metric {
                    Metric::Cosine => vector::Metric::Cosine,
                    Metric::Euclidean => vector::Metric::Euclidean,
                };
                match vector::distance(&left, &right, metric, &mut self.fuel)
                    .map_err(numeric::fault)?
                {
                    Some(value) => numeric::number(value),
                    None => Value::Undefined,
                }
            }
            Copy { value } => {
                let datum = self.arg(frame, *value)?;
                self.branch_on()?;
                if let Value::Object(fields) = &*datum.value {
                    self.charge(fields.len() as u64)?;
                }
                self.charge(datum.value.allocation_bytes() as u64)?;
                self.allocate_value(&datum.value)?;
                let datum = self.with_branch(datum)?;
                let copy = Datum::new((*datum.value).clone(), datum.label);
                let mutable = matches!(
                    &*copy.value,
                    Value::Array(_) | Value::Map(_) | Value::Set(_)
                );
                return self.new_slot(copy, mutable).map(Some);
            }
            Block { .. } | If { .. } | Switch { .. } | Loop { .. } | Call { .. } => {
                return Err(RunFault::InvalidPlan.into());
            }
        };
        self.result(value, false).map(Some)
    }

    pub(super) fn reason_of(&mut self, root: &Frame<'_>, input: ParameterId) -> Step<Slot> {
        let argument = self.arg(root, ValueId(input.0))?;
        let reason = match &*argument.value {
            Value::Reason(_) => {
                self.use_read_label(&argument.label)?;
                (*argument.value).clone()
            }
            _ if matches!(self.plan.functions.get(root.function.0 as usize),
                Some(function) if function.kind == FunctionKind::Handler) =>
            {
                match self.environment.world.reasons.get(&input).cloned() {
                    Some(reason) => {
                        self.use_read_label(&reason.label)?;
                        (*reason.value).clone()
                    }
                    None => Value::Undefined,
                }
            }
            _ => Value::Undefined,
        };
        self.result(reason, false)
    }

    fn relational(&mut self, request: Read) -> Step<Option<Slot>> {
        Ok(Some(Slot::immutable(self.read(request)?)))
    }

    /// The reference keeps the label of what the argument holds now, even
    /// when the array it points to changes before the instance is made.
    fn inspect_binding(&mut self, value: &Datum) -> Step<()> {
        if value.has_aliases() {
            let snapshot = self.freeze(value.clone(), 0)?;
            self.inspect(&snapshot, true)
        } else {
            self.inspect(value, true)
        }
    }

    /// Adds arguments to a pattern. With `freeze`, a later change of an array no
    /// longer reaches them.
    fn pattern_bind(
        &mut self,
        frame: &Frame<'_>,
        reference: &Datum,
        additions: &BTreeMap<InputId, ValueId>,
        freeze: bool,
    ) -> Step<Value> {
        let Reference::Pattern { use_id, bindings } = Self::reference(reference)? else {
            return Err(RunFault::InvalidValue.into());
        };
        self.inspect_binding(reference)?;
        let mut bindings = bindings.clone();
        for (input, value) in additions {
            let value = if freeze {
                self.frozen_arg(frame, *value)?
            } else {
                self.arg(frame, *value)?
            };
            self.inspect_binding(&value)?;
            if bindings.insert(*input, value).is_some() {
                return Err(RunFault::InvalidValue.into());
            }
        }
        Ok(Value::Reference(Reference::Pattern {
            use_id: *use_id,
            bindings,
        }))
    }

    fn create_instance(
        &mut self,
        frame: &Frame<'_>,
        use_id: SubPlanUseId,
        reference: &Datum,
        bindings: &BTreeMap<InputId, ValueId>,
    ) -> Step<Option<Slot>> {
        let site = self
            .plan
            .sub_plans
            .get(&use_id)
            .ok_or(RunFault::InvalidPlan)?
            .site;
        // An array can have changed since it went into an argument. The new
        // instance gets what is there now, and its label.
        let reference = self.freeze(reference.clone(), 0)?;
        let target = self.pattern_bind(frame, &reference, bindings, true)?;
        // An argument can have as many levels as a value can, and the instance
        // adds one.
        self.allocate_value(&target)?;
        let label = self.operation_label()?;
        let target = Datum::new(target, label);
        let id = self.created_id(site)?;
        let id = if self.plan.sub_plans[&use_id].mode == SubPlanMode::NewSpace {
            #[cfg(target_arch = "wasm32")]
            return Err(RunFault::InvalidValue.into());
            #[cfg(not(target_arch = "wasm32"))]
            self.environment
                .world
                .new_space
                .as_ref()
                .and_then(|allocate| allocate(use_id, id))
                .ok_or(RunFault::InvalidValue)?
        } else {
            id
        };
        let instance = Value::Reference(Reference::Handle(id));
        let label = self.operation_label()?;
        let instance = Datum::new(instance, label.clone());
        self.stage(
            frame,
            Destination::Instance(use_id),
            Change::CreateInstance {
                target,
                instance: instance.clone(),
            },
        )?;
        Ok(Some(Slot::immutable(instance)))
    }

    pub(super) fn vector(&mut self, value: &Value) -> Step<vector::Vector> {
        let Value::Vector { origin, components } = value else {
            return Err(RunFault::InvalidValue.into());
        };
        let source = match origin {
            VectorOrigin::Numbers => "numbers".to_owned(),
            VectorOrigin::Model { digest } => digest.iter().map(|b| format!("{b:02x}")).collect(),
        };
        let values = components
            .iter()
            .map(|n| f64::from(f32::from_bits(n.bits())))
            .collect::<Vec<_>>();
        Ok(vector::Vector::new(&source, &values, &mut self.fuel).map_err(numeric::fault)?)
    }
}
