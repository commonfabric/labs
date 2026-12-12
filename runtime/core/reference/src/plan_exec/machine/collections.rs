//! Typed collection instructions and run-local mutation.

use commonfabric_core_ir::plan::*;
use commonfabric_core_oplib::{collections::MAX_ELEMENTS, text::relative_index};

use super::{Datum, Frame, Machine, RunFault, Slot, Step, Value};
use crate::plan_exec::numeric::{as_number, index, number};

impl Machine<'_, '_, '_> {
    fn mutate(&mut self, slot: &Slot, value: Value) -> Step<()> {
        let cell = slot.mutable.as_ref().ok_or(RunFault::InvalidValue)?;
        self.allocate_value(&value)?;
        let datum = Datum::new(value, self.operation_label()?);
        *cell.borrow_mut() = datum;
        Ok(())
    }

    /// Reserves the input-dependent work of a collection instruction.
    fn collection(&mut self, frame: &Frame<'_>, id: ValueId) -> Step<(Slot, Datum)> {
        let slot = frame.slot(id)?;
        let datum = self.datum(&slot)?;
        self.branch_on()?;
        let len = match &*datum.value {
            Value::Array(values) | Value::Set(values) => values.len(),
            Value::Map(entries) => entries.len(),
            _ => return Err(RunFault::InvalidValue.into()),
        };
        self.elements(len)?;
        Ok((slot, datum))
    }

    fn elements(&mut self, len: usize) -> Step<()> {
        if len > MAX_ELEMENTS {
            return Err(RunFault::ResourceLimit.into());
        }
        self.charge(len as u64)
    }

    fn size(&self, ty: Option<TypeId>, len: usize) -> Value {
        if ty.and_then(|ty| self.plan.types.get(ty.0 as usize)) == Some(&TypeDef::Int) {
            Value::Int(len as i64)
        } else {
            number(len as f64)
        }
    }

    pub(super) fn array(
        &mut self,
        frame: &Frame<'_>,
        instruction: &Instruction,
        calls: usize,
    ) -> Step<Option<Slot>> {
        use Operation::*;
        let value = match &instruction.operation {
            ArrayNew { elements } => {
                self.elements(elements.len())?;
                let shape = self.operands.clone();
                let elements = self.args(frame, elements)?;
                self.operands = shape;
                return self.result(Value::Array(elements), true).map(Some);
            }
            ArrayConcat { arrays } => {
                let mut joined = Vec::new();
                for array in arrays {
                    let (_, datum) = self.collection(frame, *array)?;
                    let Value::Array(items) = &*datum.value else {
                        return Err(RunFault::InvalidValue.into());
                    };
                    self.elements(joined.len().saturating_add(items.len()))?;
                    joined.extend(items.iter().cloned());
                }
                return self.result(Value::Array(joined), true).map(Some);
            }
            operation => {
                let array = match operation {
                    ArrayLen { array }
                    | ArrayGet { array, .. }
                    | ArrayPush { array, .. }
                    | ArraySet { array, .. }
                    | ArraySlice { array, .. }
                    | ArrayPop { array }
                    | ArrayShift { array }
                    | ArraySplice { array, .. }
                    | ArrayReverse { array }
                    | ArrayFill { array, .. }
                    | ArraySort { array, .. } => *array,
                    _ => return Err(RunFault::InvalidPlan.into()),
                };
                let (slot, datum) = self.collection(frame, array)?;
                let Value::Array(items) = &*datum.value else {
                    return Err(RunFault::InvalidValue.into());
                };
                match operation {
                    ArrayLen { .. } => self.size(instruction.result, items.len()),
                    ArrayGet {
                        index: position,
                        out_of_range,
                        ..
                    } => {
                        let position = self.arg(frame, *position)?;
                        self.branch_on()?;
                        match array_index(index(&position.value)?)
                            .and_then(|position| items.get(position))
                        {
                            Some(item) => {
                                return self.select(item.clone());
                            }
                            None if *out_of_range == OutOfRange::Absent => Value::Undefined,
                            None => return Err(RunFault::Range.into()),
                        }
                    }
                    ArrayPush { value, .. } => {
                        let value = self.arg(frame, *value)?;
                        self.elements(items.len().saturating_add(1))?;
                        let mut items = items.clone();
                        items.push(value);
                        let length = items.len();
                        self.mutate(&slot, Value::Array(items))?;
                        self.size(instruction.result, length)
                    }
                    ArraySet {
                        index: position,
                        value,
                        ..
                    } => {
                        let position = self.arg(frame, *position)?;
                        self.branch_on()?;
                        let position = array_index(index(&position.value)?)
                            .filter(|p| *p < items.len())
                            .ok_or(RunFault::Range)?;
                        let value = self.arg(frame, *value)?;
                        let mut items = items.clone();
                        items[position] = value.clone();
                        self.mutate(&slot, Value::Array(items))?;
                        (*value.value).clone()
                    }
                    ArraySlice { start, end, .. } => {
                        let limits = self.array_limits(frame, items.len(), *start, *end)?;
                        return self
                            .result(Value::Array(items[limits].to_vec()), true)
                            .map(Some);
                    }
                    ArrayPop { .. } | ArrayShift { .. } => {
                        let mut items = items.clone();
                        let removed = if matches!(operation, ArrayPop { .. }) {
                            items.pop()
                        } else if items.is_empty() {
                            None
                        } else {
                            Some(items.remove(0))
                        };
                        self.mutate(&slot, Value::Array(items))?;
                        if let Some(removed) = removed {
                            return self.select(removed);
                        } else {
                            Value::Undefined
                        }
                    }
                    ArraySplice {
                        start,
                        delete,
                        insert,
                        ..
                    } => {
                        let start = self.arg(frame, *start)?;
                        let delete = self.arg(frame, *delete)?;
                        self.branch_on()?;
                        let start = relative_index(index(&start.value)?, items.len());
                        let delete =
                            (index(&delete.value)?.trunc() as usize).min(items.len() - start);
                        self.elements(items.len() - delete + insert.len())?;
                        let insert = self.args(frame, insert)?;
                        let mut items = items.clone();
                        let removed = items.splice(start..start + delete, insert).collect();
                        self.mutate(&slot, Value::Array(items))?;
                        return self.result(Value::Array(removed), true).map(Some);
                    }
                    ArrayReverse { .. } => {
                        self.mutate(&slot, Value::Array(items.iter().rev().cloned().collect()))?;
                        return Ok(Some(slot));
                    }
                    ArrayFill {
                        value, start, end, ..
                    } => {
                        let limits = self.array_limits(frame, items.len(), *start, *end)?;
                        let value = self.arg(frame, *value)?;
                        let mut items = items.clone();
                        items[limits].fill(value);
                        self.mutate(&slot, Value::Array(items))?;
                        return Ok(Some(slot));
                    }
                    ArraySort {
                        compare, captures, ..
                    } => {
                        let captures = self.branch_arguments(frame, captures)?;
                        let items = self.sort(items, *compare, &captures, calls, |item| item)?;
                        self.mutate(&slot, Value::Array(items))?;
                        return Ok(Some(slot));
                    }
                    _ => return Err(RunFault::InvalidPlan.into()),
                }
            }
        };
        self.result(value, false).map(Some)
    }

    fn array_limits(
        &mut self,
        frame: &Frame<'_>,
        len: usize,
        start: ValueId,
        end: Option<ValueId>,
    ) -> Step<std::ops::Range<usize>> {
        let start = relative_index(index(&self.arg(frame, start)?.value)?, len);
        let end = match end {
            Some(end) => relative_index(index(&self.arg(frame, end)?.value)?, len),
            None => len,
        };
        self.branch_on()?;
        Ok(start..end.max(start))
    }

    /// A stable merge sort runs the plan comparator on the same fuel and branch label.
    pub(super) fn sort<T: Clone>(
        &mut self,
        items: &[T],
        compare: FunctionId,
        captures: &[Slot],
        calls: usize,
        datum: impl Fn(&T) -> &Datum,
    ) -> Step<Vec<T>> {
        let mut sorted = items.to_vec();
        let mut width = 1;
        while width < sorted.len() {
            self.charge(sorted.len() as u64)?;
            let mut merged = Vec::with_capacity(sorted.len());
            for pair in sorted.chunks(width * 2) {
                let split = width.min(pair.len());
                let mut left = pair[..split].iter().peekable();
                let mut right = pair[split..].iter().peekable();
                while let (Some(a), Some(b)) = (left.peek(), right.peek()) {
                    let (a, b) = (datum(a), datum(b));
                    self.operand(&a.label)?;
                    self.operand(&b.label)?;
                    self.branch_on()?;
                    let after = match (&*a.value, &*b.value) {
                        (Value::Undefined, Value::Undefined) => false,
                        (Value::Undefined, _) => true,
                        (_, Value::Undefined) => false,
                        _ => {
                            self.charge(1)?;
                            let mut args = captures.to_vec();
                            args.extend([
                                Slot::selected((*a).clone()),
                                Slot::selected((*b).clone()),
                            ]);
                            let result = self.evaluate(compare, args, calls)?;
                            self.operand(&result.label)?;
                            self.branch_on()?;
                            as_number(&result.value)? > 0.0
                        }
                    };
                    merged.extend(if after { right.next() } else { left.next() }.cloned());
                }
                merged.extend(left.cloned());
                merged.extend(right.cloned());
            }
            sorted = merged;
            width *= 2;
        }
        Ok(sorted)
    }

    pub(super) fn keyed(
        &mut self,
        frame: &Frame<'_>,
        instruction: &Instruction,
    ) -> Step<Option<Slot>> {
        use Operation::*;
        let value = match &instruction.operation {
            MapNew { entries } => {
                self.elements(entries.len())?;
                let mut output = Vec::new();
                for entry in entries {
                    let key = self.arg(frame, entry.key)?;
                    let value = self.arg(frame, entry.value)?;
                    if let Some(position) = self.find_key(&output, &key)? {
                        output[position].1 = value;
                    } else {
                        output.push((key, value));
                    }
                }
                return self.result(Value::Map(output), true).map(Some);
            }
            SetNew { values } => {
                self.elements(values.len())?;
                let mut output = Vec::new();
                for value in self.args(frame, values)? {
                    if self.find_value(&output, &value)?.is_none() {
                        output.push(value);
                    }
                }
                return self.result(Value::Set(output), true).map(Some);
            }
            MapGet { map, .. }
            | MapSet { map, .. }
            | MapHas { map, .. }
            | MapDelete { map, .. }
            | MapSize { map }
            | MapEntries { map }
            | MapClear { map } => {
                let (slot, datum) = self.collection(frame, *map)?;
                let Value::Map(entries) = &*datum.value else {
                    return Err(RunFault::InvalidValue.into());
                };
                let operand = match &instruction.operation {
                    MapGet { key, .. }
                    | MapSet { key, .. }
                    | MapHas { key, .. }
                    | MapDelete { key, .. } => Some(self.arg(frame, *key)?),
                    _ => None,
                };
                let position = match &operand {
                    Some(key) => self.find_key(entries, key)?,
                    None => None,
                };
                match &instruction.operation {
                    MapGet { .. } => {
                        if let Some(index) = position {
                            let value = &entries[index].1;
                            return self.select(value.clone());
                        } else {
                            Value::Undefined
                        }
                    }
                    MapHas { .. } => Value::Bool(position.is_some()),
                    MapSize { .. } => self.size(instruction.result, entries.len()),
                    MapEntries { .. } => {
                        let label = self.operation_label()?;
                        let output = entries
                            .iter()
                            .map(|(key, value)| {
                                Datum::new(
                                    Value::Array(vec![key.clone(), value.clone()]),
                                    label.clone(),
                                )
                            })
                            .collect();
                        return self.result(Value::Array(output), true).map(Some);
                    }
                    MapSet { value, .. } => {
                        let value = self.arg(frame, *value)?;
                        let mut entries = entries.clone();
                        if let Some(position) = position {
                            entries[position].1 = value;
                        } else {
                            self.elements(entries.len() + 1)?;
                            entries.push((operand.ok_or(RunFault::InvalidPlan)?, value));
                        }
                        self.mutate(&slot, Value::Map(entries))?;
                        return Ok(Some(slot));
                    }
                    MapDelete { .. } => {
                        if let Some(index) = position {
                            let mut entries = entries.clone();
                            entries.remove(index);
                            self.mutate(&slot, Value::Map(entries))?;
                        }
                        Value::Bool(position.is_some())
                    }
                    MapClear { .. } => {
                        self.mutate(&slot, Value::Map(Vec::new()))?;
                        Value::Undefined
                    }
                    _ => return Err(RunFault::InvalidPlan.into()),
                }
            }
            SetAdd { set, .. }
            | SetHas { set, .. }
            | SetDelete { set, .. }
            | SetSize { set }
            | SetValues { set }
            | SetClear { set } => {
                let (slot, datum) = self.collection(frame, *set)?;
                let Value::Set(items) = &*datum.value else {
                    return Err(RunFault::InvalidValue.into());
                };
                let argument = match &instruction.operation {
                    SetAdd { value, .. } | SetHas { value, .. } | SetDelete { value, .. } => {
                        Some(self.arg(frame, *value)?)
                    }
                    _ => None,
                };
                let position = match &argument {
                    Some(value) => self.find_value(items, value)?,
                    None => None,
                };
                match &instruction.operation {
                    SetHas { .. } => Value::Bool(position.is_some()),
                    SetSize { .. } => self.size(instruction.result, items.len()),
                    SetValues { .. } => {
                        return self.result(Value::Array(items.clone()), true).map(Some);
                    }
                    SetAdd { .. } => {
                        if position.is_none() {
                            self.elements(items.len() + 1)?;
                            let mut items = items.clone();
                            items.push(argument.ok_or(RunFault::InvalidPlan)?);
                            self.mutate(&slot, Value::Set(items))?;
                        }
                        return Ok(Some(slot));
                    }
                    SetDelete { .. } => {
                        if let Some(index) = position {
                            let mut items = items.clone();
                            items.remove(index);
                            self.mutate(&slot, Value::Set(items))?;
                        }
                        Value::Bool(position.is_some())
                    }
                    SetClear { .. } => {
                        self.mutate(&slot, Value::Set(Vec::new()))?;
                        Value::Undefined
                    }
                    _ => return Err(RunFault::InvalidPlan.into()),
                }
            }
            _ => return Err(RunFault::InvalidPlan.into()),
        };
        self.result(value, false).map(Some)
    }

    fn find_key(&mut self, entries: &[(Datum, Datum)], needle: &Datum) -> Step<Option<usize>> {
        self.find(entries.iter().map(|(key, _)| key), needle)
    }

    fn find_value(&mut self, values: &[Datum], needle: &Datum) -> Step<Option<usize>> {
        self.find(values.iter(), needle)
    }

    fn find<'a>(
        &mut self,
        values: impl Iterator<Item = &'a Datum>,
        needle: &Datum,
    ) -> Step<Option<usize>> {
        self.inspect(needle, true)?;
        for (index, value) in values.enumerate() {
            self.inspect(value, true)?;
            self.branch_on()?;
            if value.value.same_key(&needle.value) {
                return Ok(Some(index));
            }
        }
        Ok(None)
    }
}

fn array_index(value: f64) -> Option<usize> {
    (value.is_finite() && value >= 0.0 && value.fract() == 0.0).then_some(value as usize)
}
