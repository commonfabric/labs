//! Evaluation of the plan instruction table.

use std::collections::BTreeMap;

use commonfabric_core_ir::plan::*;
use commonfabric_core_oplib::vector;

use super::{Datum, Frame, Machine, RunFault, Slot, Step, Value};
use crate::runtime::{Change, CollectionEdit, Destination, Read, Reference, numeric};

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

    // Projection keeps the selected component's label. A row reference
    // additionally observes authenticated membership and the field policy.
    fn project(&mut self, source: Datum, field: FieldId) -> Step<Option<Slot>> {
        match source.value.as_ref() {
            Value::Record(data) => match data.get(&field.0) {
                None => self.result(Value::Undefined, false).map(Some),
                Some(item) => self.select(item.clone()),
            },
            Value::Reference(Reference::Row(key)) => self
                .read_field(key, field, &source)
                .map(Slot::immutable)
                .map(Some),
            _ => Err(RunFault::InvalidValue.into()),
        }
    }

    fn literal_fields(
        &mut self,
        frame: &Frame<'_>,
        entries: &[RecordEntry],
        base: Option<ValueId>,
    ) -> Step<Value> {
        let mut fields = match base {
            None => BTreeMap::new(),
            Some(id) => {
                let source = self.arg(frame, id)?;
                self.branch_on()?;
                let Value::Record(data) = source.value.as_ref() else {
                    return Err(RunFault::InvalidValue.into());
                };
                self.charge(data.len() as u64)?;
                data.clone()
            }
        };
        self.charge(entries.len() as u64)?;
        let shape = self.operands.clone();
        for entry in entries {
            fields.insert(entry.field, self.arg(frame, entry.value)?);
        }
        self.operands = shape;
        Ok(Value::Record(fields))
    }

    fn message(&mut self, frame: &Frame<'_>, source: ValueId) -> Step<Datum> {
        let data = self.frozen_arg(frame, source)?;
        self.inspect(&data, true)?;
        Ok(data)
    }

    fn publish_message(&mut self, frame: &Frame<'_>, op: &Operation) -> Step<Option<Slot>> {
        use Operation::*;
        let (destination, change) = match *op {
            Send { handler, event } => (
                Destination::Handler(handler),
                Change::Send(handler, self.message(frame, event)?),
            ),
            Enqueue { effect, request } => (
                Destination::Effect(effect),
                Change::Enqueue(effect, self.message(frame, request)?),
            ),
            SendMember {
                member,
                interface,
                verb,
                event,
            } => {
                let receiver = self.arg(frame, member)?;
                (
                    Destination::Member(interface, verb),
                    Change::SendMember(receiver, interface, verb, self.message(frame, event)?),
                )
            }
            SendVerb { reference, event } => {
                let receiver = self.arg(frame, reference)?;
                let data = self.message(frame, event)?;
                (
                    Destination::Verb(Self::handle(&receiver)?),
                    Change::SendVerb(receiver, data),
                )
            }
            _ => return Err(RunFault::InvalidPlan.into()),
        };
        self.stage(frame, destination, change)?;
        Ok(None)
    }

    fn calculate(
        &mut self,
        frame: &Frame<'_>,
        op: &Operation,
        left: ValueId,
        right: ValueId,
    ) -> Step<Value> {
        use Operation::*;
        let lhs = self.arg(frame, left)?;
        let rhs = self.arg(frame, right)?;
        // Faulting arithmetic changes the control path as well as the result.
        if !matches!(
            op,
            NumberArithmetic {
                op: Arithmetic::Add
                    | Arithmetic::Subtract
                    | Arithmetic::Multiply
                    | Arithmetic::Divide
                    | Arithmetic::Remainder,
                ..
            } | NumberCompare { .. }
                | IntCompare { .. }
        ) {
            self.branch_on()?;
        }
        let (a, b, fuel) = (lhs.value.as_ref(), rhs.value.as_ref(), &mut self.fuel);
        let result = match op {
            IntArithmetic { op, .. } | NumberArithmetic { op, .. } => {
                numeric::arithmetic(op, a, b, fuel)
            }
            DecimalArithmetic {
                op,
                scale,
                rounding,
                ..
            } => numeric::decimal_arithmetic(op, a, b, *scale, rounding.as_ref(), fuel),
            IntCompare { op, .. } | NumberCompare { op, .. } | DecimalCompare { op, .. } => {
                numeric::comparison(op, a, b, fuel)
            }
            _ => Err(RunFault::InvalidPlan),
        };
        Ok(result?)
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
            BoolEq { left, right } | EnumEq { left, right } => {
                Value::Bool(self.arg(frame, *left)?.value == self.arg(frame, *right)?.value)
            }
            RefEq { left, right } => {
                let left = self.arg(frame, *left)?;
                let right = self.arg(frame, *right)?;
                self.inspect(&left, true)?;
                self.inspect(&right, true)?;
                let (left, right) = (Self::reference(&left)?, Self::reference(&right)?);
                Value::Bool(match (left, right) {
                    (
                        Reference::Field {
                            row: a, field: fa, ..
                        },
                        Reference::Field {
                            row: b, field: fb, ..
                        },
                    ) => a == b && fa == fb,
                    _ => left == right,
                })
            }
            NumberArithmetic { left, right, .. }
            | IntArithmetic { left, right, .. }
            | DecimalArithmetic { left, right, .. }
            | NumberCompare { left, right, .. }
            | IntCompare { left, right, .. }
            | DecimalCompare { left, right, .. } => {
                self.calculate(frame, &instruction.operation, *left, *right)?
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
                let arguments = self.frozen_args(frame, arguments)?;
                self.branch_on()?;
                for argument in &arguments {
                    self.inspect(argument, true)?;
                }
                let regex = regex
                    .map(|id| {
                        self.plan
                            .constants
                            .get(id.0 as usize)
                            .ok_or(RunFault::InvalidPlan)
                    })
                    .transpose()?;
                crate::eval::library::run(
                    *op,
                    &arguments,
                    regex,
                    &self.operation_label()?,
                    &mut self.fuel,
                )?
            }
            RecordGet { record, field } => {
                let source = self.arg(frame, *record)?;
                return self.project(source, FieldId(*field));
            }
            RowGet { row, field } => {
                let source = self.arg(frame, *row)?;
                return self.project(source, *field);
            }
            RecordNew { fields } => self.literal_fields(frame, fields, None)?,
            RecordWith { record, fields } => self.literal_fields(frame, fields, Some(*record))?,
            OptionalNone => Value::Undefined,
            OptionalSome { value } | UnionNew { value, .. } => {
                let shape = self.operands.clone();
                let payload = self.arg(frame, *value)?;
                self.operands = shape;
                match instruction.operation {
                    UnionNew { tag, .. } => Value::Union { tag, payload },
                    _ => Value::Some(payload),
                }
            }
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
                    Value::Some(value) => {
                        return self.select(value.clone());
                    }
                    value => value.clone(),
                }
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
                return self.select(payload.clone());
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
            RowSet {
                row: reference,
                value,
                ..
            }
            | FieldSet { reference, value } => {
                let destination = self.arg(frame, *reference)?;
                let payload = self.arg(frame, *value)?;
                let (key, field) = match (destination.value.as_ref(), &instruction.operation) {
                    (Value::Reference(Reference::Row(key)), RowSet { field, .. }) => (key, *field),
                    (
                        Value::Reference(Reference::Field {
                            row,
                            field,
                            writable: true,
                        }),
                        FieldSet { .. },
                    ) => (row, *field),
                    _ => {
                        self.branch_on()?;
                        return Err(RunFault::InvalidValue.into());
                    }
                };
                self.write_field(frame, key, field, &destination, payload)?;
                return Ok(None);
            }
            RowRemove { row } => {
                let source = self.arg(frame, *row)?;
                self.remove_row(frame, &source)?;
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
                self.pattern_bind(frame, &reference, bindings)?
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
                let clearance = self
                    .environment
                    .world
                    .integrity
                    .get(requirement)
                    .ok_or(RunFault::PolicyUnavailable)?;
                Value::Bool(self.labels.can_access_id(clearance, &value.label)?)
            }
            ReasonOf { input } => {
                let value = self
                    .environment
                    .world
                    .reasons
                    .get(input)
                    .ok_or(RunFault::PolicyUnavailable)?
                    .clone();
                self.use_read_label(&value.label)?;
                (*value.value).clone()
            }
            ReasonIs { value, reason } => {
                let value = self.arg(frame, *value)?;
                Value::Bool(*value.value == Value::Reason(*reason))
            }
            Send { .. } | SendVerb { .. } | SendMember { .. } | Enqueue { .. } => {
                return self.publish_message(frame, &instruction.operation);
            }
            Context { value } => {
                if self.plan.functions[frame.function.0 as usize].kind != FunctionKind::Handler {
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
                let locals = frame.locals.borrow();
                let source = locals[local.0 as usize]
                    .clone()
                    .ok_or(RunFault::InvalidPlan)?;
                return self.transfer(source).map(Some);
            }
            LocalSet { local, value } => {
                let slot = self.transfer(frame.slot(*value)?)?;
                frame.locals.borrow_mut()[local.0 as usize] = Some(slot);
                return Ok(None);
            }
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
                return Ok(Some(self.new_slot(copy, mutable)));
            }
            Block { .. } | If { .. } | Switch { .. } | Loop { .. } | Call { .. } => {
                return Err(RunFault::InvalidPlan.into());
            }
        };
        self.result(value, false).map(Some)
    }

    fn relational(&mut self, request: Read) -> Step<Option<Slot>> {
        Ok(Some(Slot::immutable(self.read(request)?)))
    }

    fn pattern_bind(
        &mut self,
        frame: &Frame<'_>,
        reference: &Datum,
        additions: &BTreeMap<InputId, ValueId>,
    ) -> Step<Value> {
        let Reference::Pattern { use_id, bindings } = Self::reference(reference)? else {
            return Err(RunFault::InvalidValue.into());
        };
        self.inspect(reference, true)?;
        let mut bindings = bindings.clone();
        for (input, value) in additions {
            let value = self.arg(frame, *value)?;
            self.inspect(&value, true)?;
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
        let target = self.pattern_bind(frame, reference, bindings)?;
        let label = self.operation_label()?;
        let target = self.freeze(Datum::new(target, label), 0)?;
        let instance = Value::Reference(Reference::Handle(self.created_id(site)?));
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

    fn vector(&mut self, value: &Value) -> Step<vector::Vector> {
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
