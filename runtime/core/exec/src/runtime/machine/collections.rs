//! Typed collection instructions and run-local mutation.

use commonfabric_core_ir::plan::*;
use commonfabric_core_oplib::{collections::MAX_ELEMENTS, text::relative_index};

use super::{Datum, Frame, Machine, RunFault, Slot, Step, Value};
use crate::runtime::numeric::{as_number, index, number};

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
                        let items = self.sort(items, *compare, &captures, calls)?;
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
    fn sort(
        &mut self,
        items: &[Datum],
        compare: FunctionId,
        captures: &[Slot],
        calls: usize,
    ) -> Step<Vec<Datum>> {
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
        let op = &instruction.operation;
        let (container, probe) = match op {
            MapNew { entries } => {
                self.elements(entries.len())?;
                let mut table: Vec<(Datum, Datum)> = Vec::with_capacity(entries.len());
                for pair in entries {
                    let k = self.arg(frame, pair.key)?;
                    let v = self.arg(frame, pair.value)?;
                    let prior = self.find(table.iter().map(|p| &p.0), &k)?;
                    match prior {
                        Some(index) => table[index].1 = v,
                        None => table.push((k, v)),
                    }
                }
                return self.result(Value::Map(table), true).map(Some);
            }
            SetNew { values } => {
                self.elements(values.len())?;
                let mut unique = Vec::with_capacity(values.len());
                for item in self.args(frame, values)? {
                    if self.find(unique.iter(), &item)?.is_none() {
                        unique.push(item);
                    }
                }
                return self.result(Value::Set(unique), true).map(Some);
            }
            MapGet { map, key }
            | MapSet { map, key, .. }
            | MapHas { map, key }
            | MapDelete { map, key } => (*map, Some(*key)),
            SetAdd { set, value } | SetHas { set, value } | SetDelete { set, value } => {
                (*set, Some(*value))
            }
            MapSize { map } | MapEntries { map } | MapClear { map } => (*map, None),
            SetSize { set } | SetValues { set } | SetClear { set } => (*set, None),
            _ => return Err(RunFault::InvalidPlan.into()),
        };
        let (slot, current) = self.collection(frame, container)?;
        let probe = probe.map(|id| self.arg(frame, id)).transpose()?;
        let data = current.value.as_ref();
        let (len, index) = match data {
            Value::Set(items) => (
                items.len(),
                match &probe {
                    Some(key) => self.find(items.iter(), key)?,
                    None => None,
                },
            ),
            Value::Map(items) => (
                items.len(),
                match &probe {
                    Some(key) => self.find(items.iter().map(|p| &p.0), key)?,
                    None => None,
                },
            ),
            _ => return Err(RunFault::InvalidValue.into()),
        };
        let result = match (op, data) {
            (SetSize { .. } | MapSize { .. }, _) => self.size(instruction.result, len),
            (SetHas { .. } | MapHas { .. }, _) => Value::Bool(index.is_some()),
            (MapGet { .. }, Value::Map(entries)) => match index {
                Some(i) => return self.select(entries[i].1.clone()),
                None => Value::Undefined,
            },
            (SetValues { .. }, Value::Set(values)) => {
                return self.result(Value::Array(values.clone()), true).map(Some);
            }
            (MapEntries { .. }, Value::Map(entries)) => {
                let label = self.operation_label()?;
                let pairs = entries
                    .iter()
                    .map(|(k, v)| {
                        Datum::new(Value::Array(vec![k.clone(), v.clone()]), label.clone())
                    })
                    .collect();
                return self.result(Value::Array(pairs), true).map(Some);
            }
            (MapClear { .. } | SetClear { .. }, _) => {
                let empty = if matches!(op, MapClear { .. }) {
                    Value::Map(vec![])
                } else {
                    Value::Set(vec![])
                };
                self.mutate(&slot, empty)?;
                Value::Undefined
            }
            (MapDelete { .. } | SetDelete { .. }, _) => {
                if let Some(at) = index {
                    let mut modified = data.clone();
                    match &mut modified {
                        Value::Map(values) => {
                            values.remove(at);
                        }
                        Value::Set(values) => {
                            values.remove(at);
                        }
                        _ => return Err(RunFault::InvalidPlan.into()),
                    }
                    self.mutate(&slot, modified)?;
                }
                Value::Bool(index.is_some())
            }
            (MapSet { value, .. }, Value::Map(entries)) => {
                let v = self.arg(frame, *value)?;
                let mut changed = entries.clone();
                match index {
                    Some(i) => changed[i].1 = v,
                    None => {
                        self.elements(len + 1)?;
                        changed.push((probe.ok_or(RunFault::InvalidPlan)?, v));
                    }
                }
                self.mutate(&slot, Value::Map(changed))?;
                return Ok(Some(slot));
            }
            (SetAdd { .. }, Value::Set(items)) => {
                if index.is_none() {
                    self.elements(len + 1)?;
                    let mut changed = items.clone();
                    changed.push(probe.ok_or(RunFault::InvalidPlan)?);
                    self.mutate(&slot, Value::Set(changed))?;
                }
                return Ok(Some(slot));
            }
            _ => return Err(RunFault::InvalidPlan.into()),
        };
        self.result(result, false).map(Some)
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
