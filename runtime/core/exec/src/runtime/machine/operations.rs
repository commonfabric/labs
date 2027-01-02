//! Evaluation of the plan instruction table.

use std::rc::Rc;

use crate::{eval::order::Key, issues::marker, try_map};
use commonfabric_core_ir::plan::*;
use commonfabric_core_kernel::{Access, PrincipalClaim};
use commonfabric_core_oplib::{profile::BootstrapLibraryOp, search, vector};

use super::{Datum, Failure, FailureKind, Frame, Machine, RunFault, Slot, Step, Value};
use crate::runtime::{Change, CollectionEdit, Destination, Read, Reference, numeric};

/// A pattern in a source, or a reference site declared by the current plan.
#[derive(PartialEq, Eq)]
enum PatternName {
    Source(LineageId, PlanHash),
    Local(SubPlanUseId),
}

/// Operations of the library that convert the text or the bytes in their first
/// argument. An event pays for that argument if it carries it (CORE-111).
const CONVERTS: [u32; 5] = [
    BootstrapLibraryOp::BytesFromBase64 as u32,
    BootstrapLibraryOp::BytesFromHex as u32,
    BootstrapLibraryOp::BytesFromText as u32,
    BootstrapLibraryOp::HtmlToMarkdown as u32,
    BootstrapLibraryOp::ParseMail as u32,
];

// The compiled member loop pairs each handle with its exported fields.
// It copies even unused columns. Forward a refused leaf through that copy
// only when no other instruction or branch can inspect this slot. A later
// field read (including a predicate or sort key) still refuses.
#[cfg(not(target_arch = "wasm32"))]
fn member_copy(frame: &Frame<'_>) -> bool {
    use Operation::*;
    if !matches!(
        frame.block.instructions[frame.next - 1].operation,
        RowGet { .. }
    ) {
        return false;
    }
    let leaf = ValueId(frame.slots.len() as u32);
    let Exit::Branch { target } = &frame.block.exit else {
        return false;
    };
    if target.arguments.contains(&leaf) {
        return false;
    }
    let mut copied = false;
    for instruction in &frame.block.instructions[frame.next..] {
        match &instruction.operation {
            RowGet { row, .. } if *row != leaf => {}
            RecordNew { fields } => copied |= fields.iter().any(|e| e.value == leaf),
            ArrayPush { array, value } if *array != leaf && *value != leaf => {}
            Constant { .. } => {}
            IntArithmetic { left, right, .. } if *left != leaf && *right != leaf => {}
            _ => return false,
        }
    }
    copied
}

impl Machine<'_, '_, '_> {
    pub(super) fn constant(&mut self, id: ConstantId) -> Step<Datum> {
        self.constant_of(self.plan, id)
    }

    /// Reads a constant of `plan`, which can be the plan of another instance.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(super) fn constant_of(&mut self, plan: &ExecutablePlan, id: ConstantId) -> Step<Datum> {
        let Some(Constant::Value { value, .. }) = plan.constants.get(id.0 as usize) else {
            return Err(Failure::invalid_plan());
        };
        let mut root = Some((value, 0));
        let mut stack = Vec::new();
        while let Some((value, depth)) = root.take().or_else(|| stack.pop()) {
            if depth > commonfabric_core_oplib::collections::MAX_DEPTH {
                return Err(Failure::value_depth());
            }
            let size = match value {
                Literal::String { value } => value.index_key().len(),
                Literal::Bytes { value } | Literal::Opaque { value } => value.0.len(),
                Literal::Vector { components, .. } => components.len().saturating_mul(4),
                Literal::Record { fields } => {
                    for field in fields {
                        stack.push((&field.value, depth + 1));
                    }
                    fields.len().saturating_mul(32)
                }
                Literal::Array { elements } => {
                    for element in elements {
                        stack.push((element, depth + 1));
                    }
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
        // A handler finds the fuel and the source of a text by the address of
        // the value, so each use of a constant is a value of its own there.
        let shared = self.handler.is_none()
            && matches!(
                value,
                Literal::Bool { .. }
                    | Literal::Int { .. }
                    | Literal::Number { .. }
                    | Literal::String { .. }
            );
        if !shared {
            return Ok(Datum::new(Value::literal(value, &label), label));
        }
        let kept = &mut self.constants[id.0 as usize % self.constants.len()];
        if let Some((used, value)) = kept
            && *used == id
        {
            return Ok(Datum::leaf(value.clone(), label));
        }
        let value = Rc::new(Value::literal(value, &label));
        *kept = Some((id, value.clone()));
        Ok(Datum::leaf(value, label))
    }

    // Projection keeps the selected component's label. A row reference
    // additionally observes authenticated membership and the field policy.
    fn project(&mut self, frame: &Frame<'_>, id: ValueId, field: FieldId) -> Step<Option<Slot>> {
        let source = self.arg_ref(frame, id)?;
        // Only a display-only leaf can be absent.
        // Resolve row existence normally, even when its field is unreadable.
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(reads) = &self.display_reads
            && reads.slots.get(frame.slots.len()) == Some(&true)
        {
            let display = reads.display.clone();
            let clearance = self.environment.session.clearance();
            let item = match source.value.as_ref() {
                Value::Record(data) => data.get(&field.0).cloned(),
                Value::Reference(Reference::Row(key)) => {
                    let item = self.existence(key, &source)?.fields.get(&field).cloned();
                    let floor = self
                        .environment
                        .world
                        .field_labels
                        .get(&(key.relation, field))
                        .ok_or_else(Failure::policy_unavailable)?;
                    if !self.labels.can_access_id(clearance, floor)?
                        || !self.labels.can_access_id(&display, floor)?
                    {
                        return self.immutable_result(Value::Undefined);
                    }
                    item
                }
                _ => return Err(Failure::invalid_value()),
            };
            if let Some(item) = item
                && (!crate::cfc::readable(&item, clearance, self.labels)?
                    || !crate::cfc::readable(&item, &display, self.labels)?)
            {
                return self.immutable_result(Value::Undefined);
            }
        }
        // A stored row can change, and a snapshot decides which refused fields
        // of a record stop the read.
        #[cfg(not(target_arch = "wasm32"))]
        if match source.value.as_ref() {
            Value::Record(data) => data.get(&field.0).is_some_and(|item| {
                matches!(*item.value, Value::Reason(UnavailableReason::Refused))
            }),
            _ => true,
        } {
            self.varies();
        }
        match source.value.as_ref() {
            Value::Record(data) => match data.get(&field.0) {
                None => self.immutable_result(Value::Undefined),
                #[cfg(not(target_arch = "wasm32"))]
                Some(item)
                    if matches!(*item.value, Value::Reason(UnavailableReason::Refused))
                        && self
                            .environment
                            .world
                            .deferred
                            .iter()
                            .any(|(_, leaf)| Rc::ptr_eq(&leaf.value, &item.value)) =>
                {
                    self.charge((frame.block.instructions.len() - frame.next) as u64)?;
                    if member_copy(frame) {
                        return self.select(item);
                    }
                    Err(Failure::read_refused())
                }
                Some(item) => self.select(item),
            },
            Value::Reference(Reference::Row(key)) => self
                .read_field(key, field, &source)
                .map(Slot::immutable)
                .map(Some),
            _ => Err(Failure::invalid_value()),
        }
    }

    /// Gives an optional field of a record the form that storage, an event and
    /// decoded JSON have: the value itself, or no value. The label of its
    /// presence moves to the value.
    fn record_field(&mut self, ty: Option<TypeId>, id: u32, value: Datum) -> Step<Datum> {
        let plan = self.plan;
        let ty = ty.and_then(|ty| plan.types.get(ty.0 as usize));
        let content = match ty {
            Some(TypeDef::Record { fields }) => {
                let field = fields.get(&id).ok_or_else(Failure::invalid_plan)?;
                crate::eval::types::content(plan, field, &value)
            }
            // A partial row can supply a required column conditionally.
            // Keep the presence label when the handler supplies its value.
            Some(TypeDef::Row { fields }) if matches!(*value.value, Value::Some(_)) => {
                let field = fields.get(&FieldId(id)).ok_or_else(Failure::invalid_plan)?;
                if field.optional {
                    return Ok(value);
                }
                let column = FieldType {
                    optional: true,
                    ..field.clone()
                };
                crate::eval::types::content(plan, &column, &value)
            }
            _ => None,
        };
        let Some(content) = content else {
            return Ok(value);
        };
        let mut content = content.clone();
        content.label = self.passed_through(&content.label, &value.label)?;
        Ok(content)
    }

    fn literal_fields(
        &mut self,
        frame: &Frame<'_>,
        ty: Option<TypeId>,
        entries: &[RecordEntry],
        base: Option<ValueId>,
    ) -> Step<Value> {
        // Evaluate in instruction order, then sort once. A replacement
        // follows the base field and wins when the table coalesces keys.
        let mut fields = match base {
            None => Vec::new(),
            Some(id) => {
                let source = self.branch_arg(frame, id)?;
                let Value::Record(data) = source.value.as_ref() else {
                    return Err(Failure::invalid_value());
                };
                self.charge(data.len() as u64)?;
                data.iter()
                    .map(|(&key, value)| (key, value.clone()))
                    .collect()
            }
        };
        self.charge(entries.len() as u64)?;
        self.members(|vm| {
            for entry in entries {
                // A failed property leaves the others available (VIEW-79).
                let value = vm.datum(frame.slot(entry.value)?)?;
                let value = vm.held(value)?;
                fields.push((entry.field, vm.record_field(ty, entry.field, value)?));
            }
            Ok(())
        })?;
        Ok(Value::Record(crate::table(fields)))
    }

    fn inspected_args(
        &mut self,
        frame: &Frame<'_>,
        op: LibraryOpId,
        ids: &[ValueId],
    ) -> Step<(Vec<Datum>, u64)> {
        let arguments = self.frozen_args(frame, ids)?;
        self.branch_on()?;
        let unspent = match (op, arguments.first()) {
            (LibraryOpId::JSON_PARSE | LibraryOpId::JSON_DECODE, Some(text)) => self.parses(text),
            (_, Some(source)) if CONVERTS.contains(&op.0) => {
                self.parses(source);
                0
            }
            _ => 0,
        };
        let in_place = commonfabric_core_oplib::profile::operation(op.0)
            .is_some_and(|operation| operation.reads_in_place());
        for argument in &arguments {
            if in_place {
                self.operand(&argument.label)?;
                self.branch_on()?;
                self.charge(1)?;
            } else {
                self.inspect(argument, false)?;
            }
        }
        Ok((arguments, unspent))
    }

    fn payload(&mut self, frame: &Frame<'_>, source: ValueId) -> Step<Datum> {
        let data = self.frozen_arg(frame, source)?;
        self.inspect(&data, false)?;
        Ok(data)
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn publish_message(&mut self, frame: &Frame<'_>, op: &Operation) -> Step<Option<Slot>> {
        use Operation::*;
        let (destination, change) = match *op {
            Send { handler, event } => (
                Destination::Handler(handler),
                Change::Send(handler, self.payload(frame, event)?),
            ),
            Enqueue { effect, request } => (
                Destination::Effect(effect),
                Change::Enqueue(effect, self.payload(frame, request)?),
            ),
            Space { action, subject } => {
                let subject = subject.map(|id| self.frozen_arg(frame, id)).transpose()?;
                if let Some(value) = &subject {
                    self.inspect(value, true)?;
                }
                (Destination::Space, Change::Space(action, subject))
            }
            SendMember {
                member,
                interface,
                verb,
                event,
            } => {
                let receiver = self.arg(frame, member)?;
                let payload = self.payload(frame, event)?;
                if let Some(setter) = self
                    .plan
                    .interface
                    .member_setters
                    .get(&interface)
                    .and_then(|setters| setters.get(&verb))
                {
                    let writer = self
                        .environment
                        .world
                        .member_writers
                        .get(&(Self::handle(&receiver)?, interface, setter.field))
                        .ok_or_else(Failure::policy_unavailable)?
                        .clone();
                    self.use_read_label(&receiver.label)?;
                    self.use_read_label(&writer.label)?;
                    (
                        Destination::Verb(Self::handle(&writer)?),
                        Change::SendVerb(writer, payload),
                    )
                } else {
                    (
                        Destination::Member(interface, verb),
                        Change::SendMember(receiver, interface, verb, payload),
                    )
                }
            }
            SendVerb { reference, event } => {
                let receiver = self.arg(frame, reference)?;
                let data = self.payload(frame, event)?;
                (
                    Destination::Verb(Self::handle(&receiver)?),
                    Change::SendVerb(receiver, data),
                )
            }
            _ => return Err(Failure::invalid_plan()),
        };
        self.stage(frame, destination, change)?;
        Ok(None)
    }

    /// Uses the verified instruction as the operand descriptor. Only
    /// operations whose control flow depends on the input join the branch.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn unary(&mut self, frame: &Frame<'_>, op: &Operation, id: ValueId) -> Step<Option<Slot>> {
        use Operation::*;
        let value = if matches!(op, ReasonIs { .. }) {
            self.datum_ref(frame.slot(id)?)?
        } else {
            self.arg_ref(frame, id)?
        };
        if matches!(
            op,
            IntNegate { .. }
                | DecimalNegate { .. }
                | Convert { .. }
                | OptionalIsSome { .. }
                | OptionalGet { .. }
                | UnionGet { .. }
        ) {
            self.branch_on()?;
        }
        let result = match op {
            Not { .. } => {
                let Value::Bool(value) = &*value.value else {
                    return Err(Failure::invalid_value());
                };
                Value::Bool(!value)
            }
            NumberNegate { .. } | IntNegate { .. } | DecimalNegate { .. } => {
                numeric::negate(&value.value, &mut self.fuel)?
            }
            // A collection's length is lowered as an integer followed by
            // conversion to Number. Preserve an unavailable length per row.
            Convert {
                from: NumericType::Int,
                to: NumericType::Number,
                ..
            } if matches!(*value.value, Value::Reason(_)) => (*value.value).clone(),
            Convert { from, to, loss, .. } => {
                numeric::convert(from, to, &value.value, loss, &mut self.fuel)?
            }
            OptionalIsSome { .. } => Value::Bool(*value.value != Value::Undefined),
            OptionalGet { .. } => match &*value.value {
                Value::Undefined => return Err(RunFault::Range.into()),
                Value::Some(inner) => return self.select(inner),
                // Map and array lookups use the selected datum directly.
                _ => return self.select(&value),
            },
            UnionTag { .. } => {
                let Value::Union { tag, .. } = &*value.value else {
                    return Err(Failure::invalid_value());
                };
                Value::Int(i64::from(*tag))
            }
            UnionGet { tag, .. } => {
                let Value::Union {
                    tag: actual,
                    payload,
                } = &*value.value
                else {
                    return Err(Failure::invalid_value());
                };
                if tag != actual {
                    return Err(RunFault::Range.into());
                }
                return self.select(payload);
            }
            LabelMeets { requirement, .. } => {
                Value::Bool(self.meets_requirement(*requirement, &value.label)?)
            }
            BlobType { .. } | BlobSize { .. } => {
                let Value::Blob(file) = &*value.value else {
                    return Err(Failure::invalid_value());
                };
                if matches!(op, BlobSize { .. }) {
                    numeric::number(file.size as f64)
                } else {
                    Value::Text(Text::from(file.media_type.as_str()))
                }
            }
            ContextNumber { .. } => match *value.value {
                Value::Time(ticks) | Value::Date(ticks) => numeric::number(ticks as f64),
                _ => return Err(Failure::invalid_value()),
            },
            ReasonIs { reason, .. } => {
                let value = if let Value::Some(child) = &*value.value {
                    self.operand(&child.label)?;
                    &child.value
                } else {
                    &value.value
                };
                Value::Bool(**value == Value::Reason(*reason))
            }
            ToVector { .. } => {
                self.inspect(&value, false)?;
                let Value::Array(values) = &*value.value else {
                    return Err(Failure::invalid_value());
                };
                let numbers = try_map(values, |v| numeric::as_number(&v.value))?;
                let vector = vector::Vector::new("numbers", &numbers, &mut self.fuel)
                    .map_err(numeric::fault)?;
                let components = try_map(vector.components(), |&n| {
                    Component::new(n).map_err(|_| RunFault::Range)
                })?;
                Value::Vector {
                    origin: VectorOrigin::Numbers,
                    components,
                }
            }
            RowExists { .. } => {
                Value::Bool(matches!(&*value.value, Value::Record(_)) || self.exists(&value)?)
            }
            _ => return Err(Failure::invalid_plan()),
        };
        self.immutable_result(result)
    }

    /// Reads both inputs before inspecting either one. Deep comparisons
    /// observe children left to right, including their work and labels.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn binary(
        &mut self,
        frame: &Frame<'_>,
        op: &Operation,
        left: ValueId,
        right: ValueId,
    ) -> Step<Value> {
        use Operation::*;
        let (left, right) = (self.arg_ref(frame, left)?, self.arg_ref(frame, right)?);
        if matches!(op, BlobEq { .. }) {
            let (Value::Blob(_), Value::Blob(_)) = (&*left.value, &*right.value) else {
                return Err(Failure::invalid_value());
            };
            return Ok(Value::Bool(left.value.same_key(&right.value)));
        }
        if matches!(op, BoolEq { .. } | EnumEq { .. }) {
            // A comparison with a value that is not available has no answer. In
            // a view it ends only its own expression (VIEW-79).
            if left.reason().or(right.reason()).is_some() {
                return Err(if self.isolated {
                    Failure::unavailable()
                } else {
                    Failure::invalid_value()
                });
            }
            return Ok(Value::Bool(left.value == right.value));
        }
        if matches!(op, RefEq { .. } | Distance { .. }) {
            let left = self.freeze(left.into_owned(), 0)?;
            let right = self.freeze(right.into_owned(), 0)?;
            self.inspect(&left, false)?;
            self.inspect(&right, false)?;
            if let Distance { metric, .. } = op {
                let left = self.vector(&left.value)?;
                let right = self.vector(&right.value)?;
                let distance =
                    vector::distance(&left, &right, numeric::metric(metric), &mut self.fuel)
                        .map_err(numeric::fault)?;
                return Ok(distance.map_or(Value::Undefined, numeric::number));
            }
            return Ok(Value::Bool(
                match (Self::reference(&left)?, Self::reference(&right)?) {
                    (
                        Reference::Field {
                            row: a, field: fa, ..
                        },
                        Reference::Field {
                            row: b, field: fb, ..
                        },
                    ) => a == b && fa == fb,
                    (
                        Reference::Pattern {
                            use_id: a,
                            bindings: ba,
                        },
                        Reference::Pattern {
                            use_id: b,
                            bindings: bb,
                        },
                    ) => {
                        // A site number alone names a pattern only in its own plan.
                        let (Some(a), Some(b)) = (self.pattern(*a), self.pattern(*b)) else {
                            return Err(if self.isolated {
                                Failure::unavailable()
                            } else {
                                Failure::invalid_value()
                            });
                        };
                        a == b && ba == bb
                    }
                    _ => left.value == right.value,
                },
            ));
        }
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
        let (a, b, fuel) = (left.value.as_ref(), right.value.as_ref(), &mut self.fuel);
        match op {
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
            _ => return Err(Failure::invalid_plan()),
        }
        .map_err(Into::into)
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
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
            Not { value }
            | NumberNegate { value }
            | IntNegate { value }
            | DecimalNegate { value }
            | Convert { value, .. }
            | OptionalIsSome { value }
            | OptionalGet { value }
            | UnionTag { value }
            | UnionGet { union: value, .. }
            | LabelMeets { value, .. }
            | ContextNumber { value }
            | BlobType { value }
            | BlobSize { value }
            | ReasonIs { value, .. }
            | ToVector { numbers: value }
            | RowExists { row: value } => return self.unary(frame, &instruction.operation, *value),
            BoolEq { left, right }
            | EnumEq { left, right }
            | BlobEq { left, right }
            | RefEq { left, right }
            | Distance { left, right, .. }
            | NumberArithmetic { left, right, .. }
            | IntArithmetic { left, right, .. }
            | DecimalArithmetic { left, right, .. }
            | NumberCompare { left, right, .. }
            | IntCompare { left, right, .. }
            | DecimalCompare { left, right, .. } => {
                self.binary(frame, &instruction.operation, *left, *right)?
            }
            Library { op, arguments, .. }
                if matches!(
                    *op,
                    LibraryOpId::SPACE_MEMBERS | LibraryOpId::VIEWER_MEMBERS
                ) =>
            {
                let mut args = arguments.iter();
                if *op == LibraryOpId::VIEWER_MEMBERS {
                    self.arg(frame, *args.next().ok_or_else(Failure::invalid_plan)?)?;
                }
                let reference = args.next().map(|id| self.arg(frame, *id)).transpose()?;
                match self.environment.world.space_members(
                    self.environment.session,
                    reference.as_ref().map(|d| d.value.as_ref()),
                    self.labels,
                ) {
                    Ok(list) => {
                        match reference.as_ref().and_then(Datum::instance) {
                            Some(instance) => {
                                self.overlay.reads.read_member(instance, true);
                                self.use_label(&list.label)?;
                            }
                            None => {
                                self.overlay.reads.people = true;
                                self.use_read_label(&list.label)?;
                            }
                        }
                        let ty = instruction.result.ok_or_else(Failure::invalid_plan)?;
                        let TypeDef::Array { element } = self.plan.types[ty.0 as usize] else {
                            return Err(Failure::invalid_plan());
                        };
                        let members = list.for_plan(self.plan, element);
                        if members.len() > commonfabric_core_oplib::collections::MAX_ELEMENTS {
                            return Err(Failure::limit());
                        }
                        self.charge(members.len() as u64)?;
                        self.allocate(
                            members.len()
                                * size_of::<(commonfabric_core_ir::identity::Id, Datum)>(),
                        )?;
                        Value::Array(members.map(|(_, row)| row).collect())
                    }
                    Err(_) if self.handler.is_some() => return Err(Failure::read_refused()),
                    Err(_) if self.environment.partial => return Err(Failure::unavailable()),
                    Err(reason) => Value::Reason(reason),
                }
            }
            Library {
                op,
                arguments,
                regex,
            } => {
                if *op == LibraryOpId::UNAVAILABLE
                    && let [value] = arguments.as_slice()
                    && let slot = frame.slot(*value)?
                    && matches!(*self.peek(slot)?.value, Value::Reason(_))
                {
                    if self.environment.partial {
                        return Err(Failure::unavailable());
                    }
                    self.datum(slot)?;
                    self.branch_on()?;
                    self.charge(1)?;
                    return self.immutable_result(Value::Bool(true));
                }
                if let Some(from) = BootstrapLibraryOp::elements_from(op.0) {
                    return self.choose_elements(frame, *op, from, arguments);
                }
                #[cfg(not(target_arch = "wasm32"))]
                let before = self.fuel.remaining();
                let (arguments, unspent) = match self.inspected_args(frame, *op, arguments) {
                    Err(Failure(kind))
                        if *op == LibraryOpId::UNAVAILABLE
                            && !self.environment.partial
                            && matches!(*kind, FailureKind::Unavailable) =>
                    {
                        self.branch_on()?;
                        return self.immutable_result(Value::Bool(true));
                    }
                    arguments => arguments?,
                };
                if *op == LibraryOpId::UNAVAILABLE {
                    return self.immutable_result(Value::Bool(false));
                }
                if let Some((kind, receiver, field)) = op.member_parts() {
                    let TypeDef::Reference {
                        kind: RefKind::Instance { interface },
                    } = self.plan.types[receiver.0 as usize]
                    else {
                        return Err(Failure::invalid_plan());
                    };
                    let handle = Self::handle(&arguments[0])?;
                    let world = self.environment.world;
                    if matches!(kind, LibraryOpId::MEMBER_QUERY | LibraryOpId::MEMBER_WINDOW) {
                        #[cfg(target_arch = "wasm32")]
                        return Err(Failure::read_refused());
                        #[cfg(not(target_arch = "wasm32"))]
                        {
                            use crate::eval::member::Member;
                            let member = if kind == LibraryOpId::MEMBER_WINDOW {
                                world
                                    .withheld
                                    .read_member(&(handle, interface, Some(field)));
                                Member::Window(field)
                            } else {
                                world.withheld.read_instance(&handle);
                                Member::Method(ExportQueryId(field.0))
                            };
                            let source = world
                                .member_queries
                                .get(&(handle, interface))
                                .and_then(|sources| sources.get(&member));
                            let contract = self
                                .plan
                                .interface
                                .requires
                                .get(&interface)
                                .ok_or_else(Failure::invalid_plan)?;
                            let budget = self.fuel.remaining();
                            let mut remaining = budget;
                            let result = if let Some(Ok(source)) = source {
                                let result = source.call(
                                    self.environment,
                                    contract,
                                    member,
                                    &arguments[1..],
                                    self.labels,
                                    &mut remaining,
                                );
                                world.withheld.record(source.withheld_read());
                                // A failed read can have any label.
                                let plain = result.as_ref().is_ok_and(|answer| answer.plain);
                                self.overlay.reads.read_member(handle, plain);
                                result.map(|answer| (answer.value, answer.bytes))
                            } else {
                                let window = kind == LibraryOpId::MEMBER_WINDOW;
                                let slot = (handle, interface, Some(field));
                                // A query can have the number of a field.
                                let plain = window && world.plain_members.contains(&slot);
                                self.overlay.reads.read_member(handle, plain);
                                let array = world.member_values.get(&slot).filter(|_| window);
                                let Some(array) = array else {
                                    // An instance without values has no queries either.
                                    // Another one names each query that it lacks.
                                    let slot = (handle, interface, window.then_some(field));
                                    let name = if window {
                                        contract.outputs.get(&field).map(|o| &o.name)
                                    } else {
                                        let query = contract.queries.get(&ExportQueryId(field.0));
                                        query.map(|q| &q.name)
                                    };
                                    let status = match source {
                                        Some(Err(status)) => Some(status),
                                        _ => world.member_unavailable.get(&slot),
                                    };
                                    return self
                                        .missing_member(status, name.map(|name| &name.current));
                                };
                                crate::eval::member::window(
                                    array,
                                    &arguments[1..],
                                    self.labels,
                                    &mut remaining,
                                )
                            };
                            self.charge(budget - remaining)?;
                            let (value, bytes) = match result {
                                Ok(answer) => answer,
                                Err(failed) => {
                                    // A run cannot go on without a label.
                                    let label = failed
                                        .label
                                        .map_err(|_| Failure(Box::new(FailureKind::Policy)))?;
                                    if let Some(label) = label {
                                        self.use_label(&label)?;
                                    }
                                    return Err(match failed.refusal {
                                        crate::Refusal::Limit => Failure::limit(),
                                        _ => Failure::read_refused(),
                                    });
                                }
                            };
                            self.use_label(&value.label)?;
                            if let Err(error) = self.allocate(bytes) {
                                // The size depends on the nested values too.
                                // The answer to a compiled query has their
                                // labels already.
                                let label = value.joined_label(self.labels)?;
                                self.use_label(&label)?;
                                return Err(error);
                            }
                            self.whole(&value)?;
                            return self.select(&value);
                        }
                    }
                    if matches!(
                        kind,
                        LibraryOpId::MEMBER_UNAVAILABLE
                            | LibraryOpId::MEMBER_SYNCING
                            | LibraryOpId::VIEW_UNAVAILABLE
                    ) {
                        let member = (
                            handle,
                            interface,
                            (kind != LibraryOpId::VIEW_UNAVAILABLE).then_some(field),
                        );
                        world.withheld.read_member(&member);
                        let Some(status) = world.member_unavailable.get(&member) else {
                            self.overlay.reads.missing_input = true;
                            return Err(Failure::read_refused());
                        };
                        let answer = match *status.value {
                            Value::Bool(missing) => missing && kind != LibraryOpId::MEMBER_SYNCING,
                            Value::Reason(UnavailableReason::Syncing) => true,
                            Value::Reason(_) => kind != LibraryOpId::MEMBER_SYNCING,
                            _ => return Err(Failure::invalid_value()),
                        };
                        let plain = world.plain_members.contains(&member);
                        self.overlay.reads.read_member(handle, plain);
                        self.use_label(&status.label)?;
                        let answer = Datum::new(Value::Bool(answer), status.label.clone());
                        return self.select(&answer);
                    }
                    let slot = (
                        handle,
                        interface,
                        (kind != LibraryOpId::MEMBER_VIEW).then_some(field),
                    );
                    world.withheld.read_member(&slot);
                    let plain = world.plain_members.contains(&slot);
                    self.overlay.reads.read_member(handle, plain);
                    let Some(mut value) = world.member_values.get(&slot).cloned() else {
                        let contract = self.plan.interface.requires.get(&interface);
                        let output = contract.and_then(|c| c.outputs.get(&field));
                        return self.missing_member(
                            world.member_unavailable.get(&slot),
                            output.map(|output| &output.name.current),
                        );
                    };
                    self.use_label(&value.label)?;
                    self.whole(&value)?;
                    if kind != LibraryOpId::MEMBER_VIEW {
                        let output = &self
                            .plan
                            .interface
                            .requires
                            .get(&interface)
                            .ok_or_else(Failure::invalid_plan)?
                            .outputs[&field];
                        self.check_integrity(output.ty.requires_integrity, &value.label)?;
                    }
                    if kind == LibraryOpId::MEMBER_VALUE || kind == LibraryOpId::MEMBER_VIEW {
                        value.label = self.passed(&value.label)?;
                        return Ok(Some(Slot::immutable(value)));
                    }
                    // RULING-PENDING(LABEL-95) Keep the projected source's label on ranges.
                    let link = world
                        .member_text
                        .get(&(handle, interface, field))
                        .cloned()
                        .ok_or_else(Failure::invalid_value)?;
                    self.use_label(&link.label)?;
                    let mut args = arguments;
                    args[0] = link;
                    return self.text_operation(
                        if kind == LibraryOpId::MEMBER_VERSION {
                            LibraryOpId::TEXT_VERSION
                        } else {
                            LibraryOpId::TEXT_RANGE
                        },
                        &args,
                    );
                }
                if op.is_text_field() {
                    return self.text_operation(*op, &arguments);
                }
                if op.is_json() {
                    let ([value], Some(shape)) = (arguments.as_slice(), regex) else {
                        return Err(Failure::invalid_plan());
                    };
                    let label = self.operation_label()?;
                    let value = crate::eval::library::json(
                        self.plan,
                        *op,
                        value,
                        *shape,
                        &label,
                        &mut self.fuel,
                    )?;
                    let result = self.library_result(value)?;
                    if let (1.., Some(result)) = (unspent, &result) {
                        let array = result.mutable.as_ref().map(|cell| cell.borrow());
                        let value = array.as_ref().map_or(&result.datum, |array| &array.datum);
                        self.input.pass_on(unspent, value);
                    }
                    return Ok(result);
                }
                let regex = regex
                    .map(|id| {
                        self.plan
                            .constants
                            .get(id.0 as usize)
                            .ok_or(RunFault::InvalidPlan)
                    })
                    .transpose()?;
                let value = crate::eval::library::run(
                    *op,
                    &arguments,
                    regex,
                    &self.operation_label()?,
                    &mut self.fuel,
                )?;
                // A few bytes of a message give many values.
                #[cfg(not(target_arch = "wasm32"))]
                if op.0 == BootstrapLibraryOp::ParseMail as u32 {
                    // A short parse can leave part of the event's allowance
                    // unused. It cannot pay for the next operation (CORE-111).
                    let unused = self.fuel.remaining().saturating_sub(before);
                    if unused > 0 {
                        self.fuel = super::Fuel::new(before);
                        self.input.used -= unused;
                    }
                    self.allocate_children(&value)?;
                }
                let mut result = self.library_result(value)?;
                if BootstrapLibraryOp::keeps_writer(op.0)
                    && let (Some(result), [text]) = (&mut result, arguments.as_slice())
                {
                    let label = &mut result.datum.label;
                    *label = self.labels.with_writer(label, &text.label)?;
                }
                return Ok(result);
            }
            RecordGet { record, field } => {
                return self.project(frame, *record, FieldId(*field));
            }
            RowSeek {
                relation,
                index,
                values,
                first,
            } => {
                let args = self.frozen_args(frame, values)?;
                return self.seek_rows(*relation, *index, args, *first).map(Some);
            }
            RowScan { relation } => return self.scan_references(*relation).map(Some),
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
                self.use_read_label(&link.label)?;
                let unavailable = self
                    .environment
                    .world
                    .references
                    .get(key)
                    .and_then(|read| read.get(self.environment.session).err());
                if unavailable.is_some() && self.handler.is_some() {
                    return Err(Failure::read_refused());
                }
                // A handler in the browser does not run without the row, since the
                // server can have it. A row can also lack the field, and a view
                // then goes on without it.
                let known = self.handler.is_none() || !self.environment.world.partial;
                let unavailable = match unavailable {
                    None => match self.read_field(key, *field, &link) {
                        // A delivered row holds the reason in place of the value.
                        Ok(value) => match *value.value {
                            Value::Reason(reason) => Some(reason),
                            _ => None,
                        },
                        Err(failure) if known && failure.is_removed_row() => {
                            Some(UnavailableReason::Error)
                        }
                        Err(failure) if self.isolated => Some(failure.reason().ok_or(failure)?),
                        Err(failure) => return Err(failure),
                    },
                    unavailable => unavailable,
                };
                Value::Bool(unavailable.is_some_and(|r| reason.is_none_or(|wanted| wanted == r)))
            }
            MyRole { viewer, reference } => {
                if self.handler.is_some() {
                    return Err(Failure::invalid_plan());
                }
                let _ = self.arg(frame, *viewer)?;
                let reference = reference.map(|id| self.arg(frame, id)).transpose()?;
                let (role, label) = self.environment.world.my_role(
                    self.environment.session,
                    reference.as_ref().map(|d| d.value.as_ref()),
                    self.labels,
                )?;
                self.operand(&label)?;
                match role {
                    Some(role) => crate::runtime::membership::role_value(role),
                    None if self.environment.partial => return Err(Failure::unavailable()),
                    None => Value::Reason(UnavailableReason::Refused),
                }
            }
            PrincipalOf { values, kind } => {
                let fields = self.args(frame, values)?;
                let observed = self.operation_label()?;
                let (subject, label) = self.labels.principal_of(
                    self.environment.session.clearance(),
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
                    instruction.result.map(|id| &self.plan.types[id.0 as usize]),
                    Some(TypeDef::Optional { .. })
                ) {
                    // A membership probe observes the requested collection even for
                    // a reference owned by another relation of the same row type.
                    if key.relation != *relation {
                        let label = self.row_existence(&crate::RowKey {
                            relation: *relation,
                            id: key.id,
                        })?;
                        self.use_read_label(&label)?;
                        Value::Undefined
                    } else if self.exists(&link)? {
                        Value::Some(link)
                    } else {
                        Value::Undefined
                    }
                } else {
                    if key.relation != *relation {
                        return Err(Failure::invalid_value());
                    }
                    self.existence(key, &link)?;
                    return self.select(&link);
                }
            }
            RowMoveAfter { row, previous } => {
                let (link, anchor) = self.pair(frame, *row, *previous)?;
                let key = Self::row_key(&link)?;
                let before = Self::row_key(&anchor)?;
                if key.relation != before.relation {
                    return Err(Failure::invalid_value());
                }
                self.existence(key, &link)?;
                self.existence(before, &anchor)?;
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
                return self.project(frame, *row, *field);
            }
            RecordNew { fields } => self.literal_fields(frame, instruction.result, fields, None)?,
            RecordWith { record, fields } => {
                self.literal_fields(frame, instruction.result, fields, Some(*record))?
            }
            OptionalNone => Value::Undefined,
            OptionalSome { value } | UnionNew { value, .. } => {
                let payload = self.members(|vm| vm.part(frame, *value))?;
                match instruction.operation {
                    UnionNew { tag, .. } => Value::Union { tag, payload },
                    _ => Value::Some(payload),
                }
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
            FieldGet { reference } => {
                let link = self.arg(frame, *reference)?;
                let Reference::Field { row, field, .. } = Self::reference(&link)? else {
                    return Err(Failure::invalid_value());
                };
                return Ok(Some(Slot::immutable(self.read_field(row, *field, &link)?)));
            }
            RowCreate {
                relation,
                site,
                record,
            } => {
                let record = self.arg(frame, *record)?;
                self.create_row(frame, *relation, *site, record)?
            }
            RowSet {
                row: reference,
                value,
                ..
            }
            | FieldSet { reference, value } => {
                let (destination, payload) = self.pair(frame, *reference, *value)?;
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
                        return Err(Failure::invalid_value());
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
                return self
                    .relational(|| Read::QueryRef(reference, arguments, cardinality.clone()));
            }
            TextSearch { query, arguments } | Nearest { query, arguments } => {
                let arguments = self.frozen_args(frame, arguments)?;
                return self.relational(|| {
                    if matches!(instruction.operation, TextSearch { .. }) {
                        Read::TextSearch(*query, arguments)
                    } else {
                        Read::Nearest(*query, arguments)
                    }
                });
            }
            CollectionRead { collection } => {
                let collection = self.arg(frame, *collection)?;
                return self.relational(|| Read::Collection(collection));
            }
            CollectionPointRead {
                collection,
                reference,
            } => {
                let (collection, reference) = self.pair(frame, *collection, *reference)?;
                return self.relational(|| Read::CollectionPoint(collection, reference));
            }
            OutputRead {
                output,
                cardinality,
            } => {
                let output = self.arg(frame, *output)?;
                return self.relational(|| Read::Output(output, cardinality.clone()));
            }
            CollectionAppend { collection, value }
            | CollectionInsert {
                collection, value, ..
            } => {
                let collection = self.arg(frame, *collection)?;
                let value = self.payload(frame, *value)?;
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
                ..
            }
            | CollectionRemove {
                collection,
                occurrence,
            } => {
                let (collection, occurrence) = self.pair(frame, *collection, *occurrence)?;
                let before = match instruction.operation {
                    CollectionMove { before, .. } => {
                        before.map(|value| self.arg(frame, value)).transpose()?
                    }
                    _ => None,
                };
                self.branch_on()?;
                let handle = Self::handle(&collection)?;
                let edit = if matches!(instruction.operation, CollectionMove { .. }) {
                    CollectionEdit::Move {
                        collection,
                        occurrence,
                        before,
                    }
                } else {
                    CollectionEdit::Remove {
                        collection,
                        occurrence,
                    }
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
                    .ok_or_else(Failure::invalid_plan)?;
                Value::Reference(Reference::Pattern {
                    use_id: *sub_plan,
                    bindings: PlanTable::new(),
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
                        bindings: PlanTable::new(),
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
            RequireIntegrity { value, meets } => {
                let meets = self.branch_arg(frame, *meets)?;
                if *meets.value != Value::Bool(true) {
                    return Err(Failure::read_refused());
                }
                let value = self.arg(frame, *value)?;
                return Ok(Some(Slot::immutable(self.with_branch(value)?)));
            }
            SearchRanks { keys, target, spec } => {
                let keys = self.frozen_arg(frame, *keys)?;
                let target = self.arg(frame, *target)?;
                return self.search_ranks(&keys, &target, spec).map(Some);
            }
            ReasonOf { .. } => return Err(Failure::invalid_plan()),
            Space { .. } | Send { .. } | SendVerb { .. } | SendMember { .. } | Enqueue { .. } => {
                return self.publish_message(frame, &instruction.operation);
            }
            Context { value } => {
                if self.plan.functions[frame.function.0 as usize].kind != FunctionKind::Handler {
                    return Err(Failure::invalid_plan());
                }
                self.overlay.reads.time |= *value == ContextValue::Time;
                if *value == ContextValue::Random {
                    self.random()?
                } else {
                    let datum = self
                        .environment
                        .world
                        .context
                        .get(value)
                        .ok_or_else(Failure::policy_unavailable)?
                        .clone();
                    if *value == ContextValue::Owner {
                        self.use_read_label(&datum.label)?;
                    } else {
                        self.use_label(&datum.label)?;
                    }
                    (*datum.value).clone()
                }
            }
            LocalGet { local } => {
                let locals = frame.locals()?.borrow();
                let source = locals[local.0 as usize]
                    .as_ref()
                    .ok_or_else(Failure::invalid_plan)?;
                return self.transfer(source).map(Some);
            }
            LocalSet { local, value } => {
                let slot = self.transfer(frame.slot(*value)?)?;
                frame.locals()?.borrow_mut()[local.0 as usize] = Some(slot);
                return Ok(None);
            }
            Issue {
                rule,
                event,
                key,
                owner,
            } => {
                use commonfabric_core_ir::identity::Id;
                let event = self.frozen_arg(frame, *event)?;
                let ty = frame.block.value_type(*key);
                let ty = ty.ok_or_else(Failure::invalid_plan)?;
                let key = self.frozen_arg(frame, *key)?;
                // The marker depends on the whole key, so the event and the
                // answer have the label of everything in it (LABEL-117).
                let inside = key.joined_label(self.labels)?;
                self.operand(&inside)?;
                let owner = if let Some(slot) = owner {
                    let row = self.arg(frame, *slot)?;
                    let Value::Reference(Reference::Row(key)) = &*row.value else {
                        return Err(Failure::invalid_value());
                    };
                    Some(key.id)
                } else {
                    None
                };
                let world = self.environment.world;
                let instance = world.issue_instance.unwrap_or(Id::from_bytes([0; 32]));
                let RulePrincipal::Writer { site, scope, .. } = self.plan.rules[rule].principal
                else {
                    return Err(Failure::invalid_plan());
                };
                let environment = self.environment;
                let user = environment.session.principal_key();
                let user = (scope == Scope::PerUser).then_some(user);
                let name = |key: &Key<'_>| crate::RowKey {
                    relation: RelationId(rule.0),
                    id: marker(environment.identity, instance, site, owner, user, key),
                };
                let find = |row: &crate::RowKey| {
                    let rows = world.rows.get(row);
                    rows.filter(|_| environment.in_scope(row))
                };
                let types = &self.plan.types;
                let author = Key::of_author(types, ty, &key.value);
                let mut row = crate::RowKey {
                    relation: RelationId(rule.0),
                    id: crate::issues::held(*rule, owner.unwrap_or(instance)),
                };
                if !world.rows.contains_key(&row) {
                    row = name(&author.map_err(|_| Failure::invalid_value())?);
                }
                let mut state = find(&row);
                if state.is_none() {
                    // A marker stored by position still suppresses delivery.
                    // Sending the event twice could send a second message.
                    let place = Key::by_place(types, ty, &key.value);
                    let place = place.map_err(|_| Failure::invalid_value())?;
                    if let Some(key) = place {
                        let alternate = name(&key);
                        if let Some(prior) = find(&alternate) {
                            state = Some(prior);
                            row = alternate;
                        }
                    }
                }
                let mut out = state.and_then(|state| state.fields.get(&FieldId(11)).cloned());
                let mut state = state.map(|state| &state.existence);
                // A viewer reads a state that they may not know of as if nothing
                // was sent. A result that they may not read withholds only the
                // expression that shows it (VIEW-79). A page gets neither. The
                // same holds for a session that may read less than its person.
                #[cfg(not(target_arch = "wasm32"))]
                match world.unread_states.get(&row) {
                    Some(true) => out = None,
                    Some(false) => state = None,
                    None => {}
                }
                if cfg!(not(target_arch = "wasm32")) && self.isolated {
                    let viewer = self.environment.session.clearance();
                    if let Some(existence) = state
                        && !self.labels.can_access_id(viewer, existence)?
                    {
                        state = None;
                    }
                    if let Some(output) = &out
                        && !crate::cfc::readable(output, viewer, self.labels)?
                    {
                        out = None;
                    }
                }
                if let Some(existence) = state {
                    self.use_read_label(existence)?;
                    if let Some(out) = out {
                        self.use_read_label(&out.label)?;
                        return Ok(Some(Slot::immutable(self.with_branch(out)?)));
                    }
                    if !self.environment.unread_as_pending {
                        if let Some(needed) = self.environment.needed_unread {
                            needed.set(true);
                        }
                        return Err(Failure::unavailable());
                    }
                } else if self.environment.partial {
                    // When painting a list of the tab, a missing state cannot
                    // tell us that a call is pending. Keep the server's answer.
                    return Err(Failure::unavailable());
                } else if let Some(pending) = &world.issues
                    && pending.rule == *rule
                    && !matches!(&*event.value, Value::Undefined)
                {
                    let mut event = match &*event.value {
                        Value::Some(inner) => inner.clone(),
                        _ => event,
                    };
                    event.label = self.passed(&event.label)?;
                    pending
                        .events
                        .borrow_mut()
                        .entry(row.id)
                        .or_insert((owner, event));
                }
                Value::Record([(1, Datum::new(Value::Bool(true), self.operation_label()?))].into())
            }
            Request {
                rule,
                arguments,
                owner,
            } => self.request(frame, *rule, arguments, *owner, calls)?,
            Embedding { sink, text } => self.embedding(frame, sink, *text, None)?,
            Copy { value } => {
                let datum = self.branch_arg(frame, *value)?.into_owned();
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
                return Err(Failure::invalid_plan());
            }
        };
        self.immutable_result(value)
    }

    /// Reads the reason carried by the root argument or its authenticated host guard.
    pub(super) fn reason_of(
        &mut self,
        root: &Frame<'_>,
        input: ParameterId,
        calls: usize,
    ) -> Step<Slot> {
        let argument = self.datum(root.slot(ValueId(input.0))?)?;
        if self.environment.partial {
            self.available(argument.clone())?;
        }
        let reason = if matches!(*argument.value, Value::Reason(_)) {
            Some(argument)
        } else if self.plan.functions[root.function.0 as usize].kind == FunctionKind::Handler
            || (self.legacy_reasons && calls == self.environment.depth)
        {
            self.environment.world.reasons.get(&input).cloned()
        } else {
            None
        };
        let value = if let Some(reason) = reason {
            self.use_read_label(&reason.label)?;
            (*reason.value).clone()
        } else {
            Value::Undefined
        };
        self.result(value, false)
    }

    fn relational(&mut self, request: impl FnOnce() -> Read) -> Step<Option<Slot>> {
        Ok(Some(Slot::immutable(self.read(request)?)))
    }

    fn embedding(
        &mut self,
        frame: &Frame<'_>,
        sink: &str,
        text: ValueId,
        site: Option<RuleId>,
    ) -> Step<Value> {
        #[cfg(target_arch = "wasm32")]
        let _ = site;
        let mut input = self.arg(frame, text)?;
        let binding = self
            .environment
            .world
            .embedding(sink)
            .filter(|binding| binding.dimension > 0);
        input.label = self.operation_label()?;
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(rule) = site {
            if self.environment.world.requests.is_none() {
                return Err(Failure::policy_unavailable());
            }
            // The request host checks each possible sender with their own facts.
            self.branch_on()?;
            return self.embedding_response(rule, input, binding);
        }
        let binding = binding.ok_or_else(Failure::policy_unavailable)?;
        let asking = self.environment.session.clearance();
        let sent = self
            .labels
            .may_send(asking, &input.label, binding.recipient)?;
        let response = if sent == Access::Allowed {
            let read = Read::Embedding {
                sink: sink.to_owned(),
                model: binding.model,
                dimension: binding.dimension,
                text: input,
            };
            let mut response = self.read(|| read)?;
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
        let mut fields = PlanTable::new();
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
            _ => return Err(Failure::invalid_value()),
        };
        fields.insert(1, Datum::new(Value::Bool(pending), label));
        Ok(Value::Record(fields))
    }

    /// Joins the response to a labeled text through the same demand rows as a
    /// typed request. The service supplies only the vector's components.
    #[cfg(not(target_arch = "wasm32"))]
    fn embedding_response(
        &mut self,
        rule: RuleId,
        input: Datum,
        binding: Option<&crate::runtime::EmbeddingBinding>,
    ) -> Step<Value> {
        use crate::requests::Reply;
        let Value::Text(text) = &*input.value else {
            return Err(Failure::invalid_value());
        };
        let mut label = input.label;
        let reply = if let Some(binding) = binding {
            // The answer policy governs even the pending bit. The request
            // itself still carries the label of the text sent to the service.
            self.use_read_label(&binding.response)?;
            let request = crate::outbox::native::Request::embedding(
                text,
                label.clone(),
                binding.model,
                binding.dimension,
            );
            let response =
                self.stored_response(rule, request, &mut label, vec![], None, Some(text.clone()))?;
            label = self.operation_label()?;
            response
        } else {
            Reply::Settled(Err("MissingService".into()))
        };
        let mut fields = PlanTable::new();
        fields.insert(
            1,
            Datum::new(Value::Bool(matches!(reply, Reply::Pending)), label.clone()),
        );
        match reply {
            Reply::Settled(Ok(value)) => {
                fields.insert(2, Datum::new(value, label));
            }
            Reply::Settled(Err(message)) => {
                fields.insert(0, Datum::new(Value::Text(message.as_str().into()), label));
            }
            Reply::Pending | Reply::Idle => {}
        }
        Ok(Value::Record(fields))
    }

    #[cfg(target_arch = "wasm32")]
    fn request(
        &mut self,
        _frame: &Frame<'_>,
        _rule: RuleId,
        _arguments: &[ValueId],
        _owner: Option<ValueId>,
        _calls: usize,
    ) -> Step<Value> {
        Err(Failure::policy_unavailable())
    }

    /// Computes a request from the rule's own query, then reads the stored
    /// response under its key. The caller supplies only rows, never a payload.
    #[cfg(not(target_arch = "wasm32"))]
    fn request(
        &mut self,
        frame: &Frame<'_>,
        rule: RuleId,
        arguments: &[ValueId],
        owner: Option<ValueId>,
        calls: usize,
    ) -> Step<Value> {
        use crate::{
            outbox::native::{self, Request},
            requests::Reply,
        };
        if let Some(sink) = self.plan.embedding_sink(rule) {
            return self.embedding(frame, sink, arguments[0], Some(rule));
        }
        let output = self.plan.reply(rule).ok_or_else(Failure::invalid_plan)?;
        let owner = match owner {
            Some(slot) => {
                let row = self.arg(frame, slot)?;
                let Value::Reference(Reference::Row(key)) = &*row.value else {
                    return Err(Failure::invalid_value());
                };
                Some(key.id)
            }
            None => None,
        };
        let arguments = self.frozen_args(frame, arguments)?;
        let selected = try_map(&arguments, |row| match &*row.value {
            Value::Reference(Reference::Row(key)) => Ok(key.clone()),
            _ => Err(Failure::invalid_value()),
        })?;
        let rows = self.query(
            self.plan.rules[&rule].query,
            arguments,
            &Cardinality::Many,
            calls,
        )?;
        let Value::Array(rows) = &*rows.value else {
            return Err(Failure::invalid_value());
        };
        let [row] = rows.as_slice() else {
            return Err(Failure::invalid_value());
        };
        let Value::Record(fields) = &*row.value else {
            return Err(Failure::invalid_value());
        };
        let payload = fields.get(&0).ok_or_else(Failure::invalid_value)?;
        let disclosure =
            native::disclosure(row, self.labels).ok_or_else(Failure::policy_unavailable)?;
        self.operand(&disclosure)?;
        // A prompt that could not be computed is not sent (VIEW-80).
        if row.has_failure() {
            return Err(Failure::unavailable());
        }
        let mut label = self.operation_label()?;
        let reply = if Request::idle(payload) {
            Reply::Idle
        } else if let Some(mut request) =
            Request::encode(payload, self.labels, Some((self.plan, rule)))
        {
            request.label = label.clone();
            self.stored_response(rule, request, &mut label, selected, owner, None)?
        } else {
            Reply::Settled(Err("Destination".into()))
        };
        Ok(reply.record(self.plan, output, &label))
    }

    /// Names the pattern of a reference, which is part of the reference's content
    /// (DATA-72). A browser has no name for a reference of another source.
    fn pattern(&self, number: SubPlanUseId) -> Option<PatternName> {
        if let Some(own) = self.plan.sub_plans.get(&number) {
            return Some(match own.target {
                SubPlanTarget::Plan { hash } => PatternName::Source(self.plan.header.lineage, hash),
                SubPlanTarget::Reference { .. } => PatternName::Local(number),
            });
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.varies();
            let &(lineage, hash) = self.environment.world.patterns.get(&number)?;
            Some(PatternName::Source(lineage, hash))
        }
        #[cfg(target_arch = "wasm32")]
        {
            None
        }
    }

    /// Reads only the response of this site, request, label class and freshness
    /// interval. A missing response records demand with the host.
    #[cfg(not(target_arch = "wasm32"))]
    fn stored_response(
        &mut self,
        rule: RuleId,
        request: crate::outbox::native::Request,
        label: &mut commonfabric_core_kernel::TimedLabel,
        selected: Vec<crate::RowKey>,
        owner: Option<commonfabric_core_ir::identity::Id>,
        embedding: Option<Text>,
    ) -> Step<crate::requests::Reply> {
        use crate::{
            outbox::derived::request_fuel,
            requests::{Asked, Reply},
        };
        use commonfabric_core_ir::identity::Id;
        let Some(host) = &self.environment.world.requests else {
            return Err(Failure::policy_unavailable());
        };
        self.charge((request.bytes.len() + request.key.len()) as u64)?;
        Ok(match host.key(rule, &request, self.labels) {
            Err(error) => Reply::Settled(Err(error.into())),
            Ok(key) => {
                let asked = Asked {
                    rule,
                    fuel: request_fuel(&request.bytes),
                    response: Id::from_bytes(key.row_id(self.environment.identity)),
                    key,
                    rows: selected,
                    owner,
                    label: label.clone(),
                    embedding,
                };
                let stored = crate::RowKey {
                    relation: RelationId(rule.0),
                    id: asked.response,
                };
                if self.trace_reads {
                    self.overlay.reads.rows.insert(stored.clone());
                }
                if let Some(issues) = &self.environment.world.issues {
                    issues.responses.borrow_mut().insert(stored.id);
                }
                let rows = &self.environment.world.rows;
                let current = rows.get(&stored);
                let answer = current.or_else(|| {
                    let sink = host.previous_sink(rule)?;
                    let previous = key.with_sink(sink, &request.key, &request.bytes);
                    let stored = crate::RowKey {
                        relation: RelationId(rule.0),
                        id: Id::from_bytes(previous.row_id(self.environment.identity)),
                    };
                    if self.trace_reads {
                        self.overlay.reads.rows.insert(stored.clone());
                    }
                    if let Some(issues) = &self.environment.world.issues {
                        issues.responses.borrow_mut().insert(stored.id);
                    }
                    rows.get(&stored)
                });
                let reply = if let Some(row) = answer {
                    self.operand(&row.existence)?;
                    for field in row.fields.values() {
                        self.operand(&field.label)?;
                    }
                    *label = self.operation_label()?;
                    if !self
                        .labels
                        .can_access_id(self.environment.session.clearance(), label)?
                    {
                        return Err(Failure::read_refused());
                    }
                    let reply = request
                        .reply(row, label)
                        .ok_or_else(Failure::invalid_value)?;
                    Some(reply)
                } else {
                    None
                };
                // Only settled answers survive a change of destination.
                if let Some(reply) = reply
                    && (current.is_some() || !matches!(reply, Reply::Pending))
                {
                    if !matches!(reply, Reply::Settled(Ok(_))) {
                        host.unsettled(asked, matches!(reply, Reply::Pending));
                    }
                    reply
                } else {
                    match host.absent(asked, self.environment.world, self.labels) {
                        Ok(()) => Reply::Pending,
                        Err(error) => Reply::Settled(Err(error.into_owned())),
                    }
                }
            }
        })
    }

    /// The reference keeps the label of what the argument holds now, even
    /// when the array it points to changes before the instance is made.
    fn inspect_binding(&mut self, value: &Datum) -> Step<()> {
        if value.has_aliases() {
            let snapshot = self.freeze(value.clone(), 0)?;
            self.inspect(&snapshot, false)
        } else {
            self.inspect(value, false)
        }
    }

    /// Adds arguments to a pattern. With `freeze`, a later change of an array no
    /// longer reaches them.
    fn pattern_bind(
        &mut self,
        frame: &Frame<'_>,
        reference: &Datum,
        additions: &PlanTable<InputId, ValueId>,
        freeze: bool,
    ) -> Step<Value> {
        let Reference::Pattern { use_id, bindings } = Self::reference(reference)? else {
            return Err(Failure::invalid_value());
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
                return Err(Failure::invalid_value());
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
        bindings: &PlanTable<InputId, ValueId>,
    ) -> Step<Option<Slot>> {
        let site = self
            .plan
            .sub_plans
            .get(&use_id)
            .ok_or_else(Failure::invalid_plan)?
            .site;
        // An array can have changed since it went into an argument. The new
        // instance gets what is there now, and its label.
        let reference = self.freeze(reference.clone(), 0)?;
        let mut target = self.pattern_bind(frame, &reference, bindings, true)?;
        let mut captured = PlanTable::new();
        if let Some(captures) = self.plan.interface.verb_captures.get(&use_id) {
            let Value::Reference(Reference::Pattern { bindings, .. }) = &mut target else {
                return Err(Failure::invalid_value());
            };
            for (input, capture) in captures {
                let row = bindings.get_mut(input).ok_or_else(Failure::invalid_value)?;
                self.existence(Self::row_key(row)?, row)?;
                let handle = self.created_id(site)?;
                captured.insert(handle, (capture.clone(), row.clone()));
                *row = Datum::new(
                    Value::Reference(Reference::Handle(handle)),
                    self.operation_label()?,
                );
            }
        }
        // An argument can have as many levels as a value can, and the instance
        // adds one.
        self.allocate_value(&target)?;
        let label = self.operation_label()?;
        let target = Datum::new(target, label);
        let id = self.created_id(site)?;
        let id = if self.plan.sub_plans[&use_id].mode == SubPlanMode::NewSpace {
            #[cfg(target_arch = "wasm32")]
            return Err(Failure::unavailable());
            #[cfg(not(target_arch = "wasm32"))]
            self.environment
                .world
                .new_space
                .as_ref()
                .and_then(|allocate| allocate(use_id, id))
                .ok_or(Failure::unavailable())?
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
        self.overlay
            .staged
            .last_mut()
            .ok_or_else(Failure::invalid_plan)?
            .bound_verbs = captured;
        Ok(Some(Slot::immutable(instance)))
    }

    /// Ranks authorized keys using the exact text or vector search library.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn search_ranks(&mut self, keys: &Datum, target: &Datum, spec: &SearchSpec) -> Step<Slot> {
        self.inspect(keys, false)?;
        self.inspect(target, false)?;
        self.branch_on()?;
        let Value::Array(keys) = &*keys.value else {
            return Err(Failure::invalid_value());
        };
        let label = self.operation_label()?;
        let record = |position: usize, rank, spans| {
            let mut fields = PlanTable::from([
                (0, Datum::new(Value::Int(position as i64), label.clone())),
                (
                    1,
                    Datum::new(Value::Number(Number::new(rank)), label.clone()),
                ),
            ]);
            if let Some(spans) = spans {
                fields.insert(2, Datum::new(Value::Array(spans), label.clone()));
            }
            Datum::new(Value::Record(fields), label.clone())
        };
        let mut ranks = Vec::new();
        match spec {
            SearchSpec::Text {
                weights,
                any,
                prefix,
            } => {
                let Value::Text(query) = &*target.value else {
                    return Err(Failure::invalid_value());
                };
                self.allocate(keys.len().saturating_mul(32))?;
                // Charge and validate every field even when the host supplies
                // search results and no local scan consumes the documents.
                let mut documents = search::scan_buffer(keys.len());
                for key in keys {
                    let Value::Array(fields) = &*key.value else {
                        return Err(Failure::invalid_value());
                    };
                    self.charge(fields.len() as u64)?;
                    self.allocate(fields.len().saturating_mul(32))?;
                    let mut document = search::scan_buffer(fields.len());
                    for field in fields {
                        let Value::Text(text) = &*field.value else {
                            return Err(Failure::invalid_value());
                        };
                        if search::LOCAL_SCAN {
                            document.push(text.clone());
                        }
                    }
                    if search::LOCAL_SCAN {
                        documents.push(document);
                    }
                }
                let options = search::Options {
                    weights: weights
                        .as_ref()
                        .filter(|_| search::LOCAL_SCAN)
                        .map(|weights| {
                            crate::map_vec(weights, |weight| f64::from_bits(weight.bits()))
                        }),
                    any: *any,
                    prefix: *prefix,
                };
                let hits = search::search_text(&documents, query, &options, &mut self.fuel)
                    .map_err(numeric::fault)?;
                for hit in hits {
                    self.allocate(512usize.saturating_mul(1 + hit.spans.len()))?;
                    let spans = crate::map_vec(hit.spans, |span| {
                        let mut fields = PlanTable::new();
                        for (id, value) in
                            [span.field, span.start, span.end].into_iter().enumerate()
                        {
                            fields.insert(
                                id as u32,
                                Datum::new(Value::Number(Number::new(value as f64)), label.clone()),
                            );
                        }
                        Datum::new(Value::Record(fields), label.clone())
                    });
                    ranks.push(record(hit.position, hit.score, Some(spans)));
                }
            }
            SearchSpec::Vector { metric } => {
                let target = available_vector(target);
                if let Some(target) = target {
                    let target = self.vector(target)?;
                    let metric = numeric::metric(metric);
                    let target = vector::Prepared::new(&target, metric, &mut self.fuel)
                        .map_err(numeric::fault)?;
                    let mut matches = Vec::new();
                    for (position, key) in keys.iter().enumerate() {
                        let Some(key) = available_vector(key) else {
                            continue;
                        };
                        let row = self.vector(key)?;
                        if let Some(distance) = target
                            .distance(
                                row.source(),
                                row.components().iter().copied(),
                                &mut self.fuel,
                            )
                            .map_err(numeric::fault)?
                        {
                            self.allocate(32)?;
                            matches.push((position, distance));
                        }
                    }
                    let comparisons =
                        matches.len() as u64 * u64::from(matches.len().next_power_of_two().ilog2());
                    self.charge(comparisons)?;
                    stable_sort_by(&mut matches, |a, b| a.1.total_cmp(&b.1));
                    for (position, distance) in matches {
                        self.allocate(512)?;
                        ranks.push(record(position, distance, None));
                    }
                }
            }
        }
        self.result(Value::Array(ranks), false)
    }

    fn vector(&mut self, value: &Value) -> Step<vector::Vector> {
        let Value::Vector { origin, components } = value else {
            return Err(Failure::invalid_value());
        };
        Ok(numeric::vector(origin, components, &mut self.fuel).map_err(numeric::fault)?)
    }
}

/// Views a direct or optional vector as a search key.
fn available_vector(value: &Datum) -> Option<&Value> {
    match &*value.value {
        Value::Undefined => None,
        Value::Some(value) => Some(&value.value),
        value => Some(value),
    }
}
