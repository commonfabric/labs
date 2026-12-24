//! Typed collection instructions and run-local mutation.

use commonfabric_core_ir::plan::*;
use commonfabric_core_oplib::{
    collections::{self, Data, MAX_ELEMENTS, MOVED_ELEMENTS},
    profile::BootstrapLibraryOp,
    text::relative_index,
    value::ScalarValue,
};

use super::super::value::{CollectionIndex, LocalCollection, ScalarKey};
use super::{Datum, Frame, Machine, RunFault, Slot, Step, Value};
use crate::plan_exec::{
    library,
    numeric::{as_number, index, number},
};
use std::rc::Rc;

impl Machine<'_, '_, '_> {
    /// Runs a library operation that only chooses and orders elements. It gets
    /// numbers in place of the elements, so that each keeps its own label
    /// (LABEL-116). `from` is the first argument that holds elements after the
    /// array itself. A sort reads all elements, so their labels count for the
    /// order.
    pub(super) fn choose_elements(
        &mut self,
        frame: &Frame<'_>,
        op: LibraryOpId,
        from: usize,
        arguments: &[ValueId],
    ) -> Step<Option<Slot>> {
        let sorts = op.0 == BootstrapLibraryOp::ArrayToSorted as u32;
        let concats = op.0 == BootstrapLibraryOp::ArrayConcat as u32;
        let mut elements = Vec::new();
        let mut data = Vec::with_capacity(arguments.len());
        for (i, &id) in arguments.iter().enumerate() {
            let shape = self.operands.clone();
            let value = self.frozen_arg(frame, id)?;
            let first = elements.len();
            data.push(match &*value.value {
                Value::Array(items) if i == 0 || concats => {
                    self.charge(items.len() as u64)?;
                    elements.extend_from_slice(items);
                    if sorts {
                        self.branch_on()?;
                        self.inspect(&value, true)?;
                        library::to_data(&value)?
                    } else {
                        let places = first..elements.len();
                        Data::Array(places.map(|i| Data::number(i as f64)).collect())
                    }
                }
                _ if i == 0 => return Err(RunFault::InvalidValue.into()),
                _ if i >= from => {
                    // The label of an element does not say where it goes.
                    self.operands = shape;
                    elements.push(value);
                    Data::number(first as f64)
                }
                _ => library::to_data(&value)?,
            });
        }
        self.branch_on()?;
        let element = |place: &Data| match place {
            Data::Scalar(ScalarValue::Number(place)) => {
                elements.get(f64::from_bits(*place) as usize)
            }
            _ => None,
        };
        match library::choose(op, data, &mut self.fuel)? {
            collections::UNDEFINED => self.result(Value::Undefined, false).map(Some),
            Data::Array(places) => {
                let items = places.iter().map(|place| element(place).cloned());
                let items = items
                    .collect::<Option<Vec<_>>>()
                    .ok_or(RunFault::InvalidValue)?;
                self.result(Value::Array(items), true).map(Some)
            }
            place => {
                let chosen = element(&place).ok_or(RunFault::InvalidValue)?;
                self.select(chosen)
            }
        }
    }

    fn mutate(&mut self, slot: &Slot, value: Value) -> Step<()> {
        let cell = slot.mutable.as_ref().ok_or(RunFault::InvalidValue)?;
        self.allocate_value(&value)?;
        let datum = Datum::new(value, self.operation_label()?);
        *cell.borrow_mut() = LocalCollection::new(datum);
        Ok(())
    }

    /// Reserves the input-dependent work of a collection instruction.
    fn collection(&mut self, frame: &Frame<'_>, id: ValueId, scan: bool) -> Step<(Slot, Datum)> {
        let slot = frame.slot(id)?;
        let datum = self.datum(&slot)?;
        self.branch_on()?;
        let len = match &*datum.value {
            Value::Array(values) | Value::Set(values) => values.len(),
            Value::Map(entries) => entries.len(),
            _ => return Err(RunFault::InvalidValue.into()),
        };
        if len > MAX_ELEMENTS {
            return Err(RunFault::ResourceLimit.into());
        }
        self.charge(if scan { len as u64 } else { 1 })?;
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
                let elements = self.members(|vm| vm.args(frame, elements))?;
                return self.result(Value::Array(elements), true).map(Some);
            }
            ArrayConcat { arrays } => {
                let mut joined = Vec::new();
                for array in arrays {
                    let (_, datum) = self.collection(frame, *array, true)?;
                    let Value::Array(items) = &*datum.value else {
                        return Err(RunFault::InvalidValue.into());
                    };
                    self.elements(joined.len().saturating_add(items.len()))?;
                    joined.extend_from_slice(items);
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
                if let ArrayLen { .. } = operation
                    && let Value::Bytes(bytes) = &*self.arg(frame, array)?.value
                {
                    self.branch_on()?;
                    self.charge(1)?;
                    let length = self.size(instruction.result, bytes.0.len());
                    return self.result(length, false).map(Some);
                }
                let (slot, datum) = self.collection(
                    frame,
                    array,
                    !matches!(
                        operation,
                        ArrayGet { .. }
                            | ArrayLen { .. }
                            | ArrayPush { .. }
                            | ArraySet { .. }
                            | ArrayPop { .. }
                            | ArrayShift { .. }
                    ),
                )?;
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
                                return self.select(item);
                            }
                            None if *out_of_range == OutOfRange::Absent => Value::Undefined,
                            None => return Err(RunFault::Range.into()),
                        }
                    }
                    ArrayPush { value, .. } | ArraySet { value, .. } => {
                        // An index equal to the length appends the value.
                        let position = match operation {
                            ArraySet {
                                index: position, ..
                            } => {
                                let position = self.arg(frame, *position)?;
                                self.branch_on()?;
                                array_index(index(&position.value)?)
                                    .filter(|p| *p <= items.len())
                                    .ok_or(RunFault::Range)?
                            }
                            _ => items.len(),
                        };
                        let value = self.added(|vm| vm.arg(frame, *value))?;
                        let length = items.len().max(position + 1);
                        drop(datum);
                        let cell = slot.mutable.as_ref().ok_or(RunFault::InvalidValue)?;
                        let mut local = cell.borrow_mut();
                        self.reserve_update(&mut local, length, &value)?;
                        // The depth can still count an element that is gone.
                        local.datum.append_child(&value);
                        let Value::Array(items) = Rc::make_mut(&mut local.datum.value) else {
                            unreachable!()
                        };
                        match items.get_mut(position) {
                            Some(item) => *item = value,
                            None => items.push(value),
                        }
                        drop(local);
                        if matches!(operation, ArraySet { .. }) {
                            return Ok(Some(slot));
                        }
                        self.size(instruction.result, length)
                    }
                    ArraySlice { start, end, .. } => {
                        let limits = self.array_limits(frame, items.len(), *start, *end)?;
                        let range = items.get(limits).ok_or(RunFault::InvalidPlan)?;
                        return self.result(Value::Array(range.to_vec()), true).map(Some);
                    }
                    ArrayPop { .. } | ArrayShift { .. } => {
                        let cell = slot.mutable.as_ref().ok_or(RunFault::InvalidValue)?;
                        // What stays in the array does not depend on the removed element.
                        let label = self.operation_label()?;
                        let first = matches!(operation, ArrayShift { .. }) && !items.is_empty();
                        let removed = if first { items.first() } else { items.last() };
                        let removed = match removed {
                            Some(item) => self.select(item)?,
                            None => self.result(Value::Undefined, false).map(Some)?,
                        };
                        let remove = |items: &mut Vec<Datum>| match first {
                            true => drop(items.remove(0)),
                            false => drop(items.pop()),
                        };
                        let length = items.len();
                        if first {
                            self.charge((length / MOVED_ELEMENTS) as u64)?;
                        }
                        drop(datum);
                        let mut local = cell.borrow_mut();
                        self.unshare(&mut local, length)?;
                        local.datum.label = label;
                        let Value::Array(items) = Rc::make_mut(&mut local.datum.value) else {
                            unreachable!()
                        };
                        remove(items);
                        return Ok(removed);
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
                        let insert = self.added(|vm| vm.args(frame, insert))?;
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
                        let value = self.added(|vm| vm.arg(frame, *value))?;
                        let mut items = items.clone();
                        items
                            .get_mut(limits)
                            .ok_or(RunFault::InvalidPlan)?
                            .fill(value);
                        self.mutate(&slot, Value::Array(items))?;
                        return Ok(Some(slot));
                    }
                    ArraySort {
                        compare, captures, ..
                    } => {
                        let captures = self.branch_arguments(frame, captures)?;
                        let items = self.sort(items, *compare, &captures, calls, Datum::clone)?;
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
        datum: impl Fn(&T) -> Datum,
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
                            args.extend([Slot::of(a), Slot::of(b)]);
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
                let slot = self.result(Value::Map(Vec::new()), true)?;
                for pair in entries {
                    let key = self.arg(frame, pair.key)?;
                    let value = self.members(|vm| vm.arg(frame, pair.value))?;
                    self.put(&slot, key, Some(value))?;
                }
                return Ok(Some(slot));
            }
            SetNew { values } => {
                self.elements(values.len())?;
                let slot = self.result(Value::Set(Vec::new()), true)?;
                for item in self.args(frame, values)? {
                    self.put(&slot, item, None)?;
                }
                return Ok(Some(slot));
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
        let (slot, current) = self.collection(
            frame,
            container,
            matches!(
                op,
                MapEntries { .. }
                    | SetValues { .. }
                    | MapDelete { .. }
                    | SetDelete { .. }
                    | MapClear { .. }
                    | SetClear { .. }
            ),
        )?;
        let probe = probe.map(|id| self.arg(frame, id)).transpose()?;
        if matches!(op, MapSet { .. } | SetAdd { .. }) {
            drop(current);
            let value = match op {
                MapSet { value, .. } => Some(self.added(|vm| vm.arg(frame, *value))?),
                _ => None,
            };
            self.put(&slot, probe.ok_or(RunFault::InvalidPlan)?, value)?;
            return Ok(Some(slot));
        }
        let data = current.value.as_ref();
        let len = match data {
            Value::Set(items) => items.len(),
            Value::Map(items) => items.len(),
            _ => return Err(RunFault::InvalidValue.into()),
        };
        let index = match &probe {
            Some(key) => self.position(&slot, data, key, len)?,
            None => None,
        };
        let result = match (op, data) {
            (SetSize { .. } | MapSize { .. }, _) => self.size(instruction.result, len),
            (SetHas { .. } | MapHas { .. }, _) => Value::Bool(index.is_some()),
            (MapGet { .. }, Value::Map(entries)) => match index {
                Some(i) => {
                    return self.select(&entries.get(i).ok_or(RunFault::InvalidPlan)?.1);
                }
                None => Value::Undefined,
            },
            (SetValues { .. }, Value::Set(values)) => {
                return self.result(Value::Array(values.clone()), true).map(Some);
            }
            (MapEntries { .. }, Value::Map(entries)) => {
                let label = self.operation_label()?;
                let mut pairs = Vec::with_capacity(entries.len());
                for (key, value) in entries {
                    let pair = Value::Record([(0, key.clone()), (1, value.clone())].into());
                    pairs.push(Datum::new(pair, label.clone()));
                }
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
            _ => return Err(RunFault::InvalidPlan.into()),
        };
        self.result(result, false).map(Some)
    }

    fn put(&mut self, slot: &Slot, key: Datum, value: Option<Datum>) -> Step<()> {
        let current = self.datum(slot)?;
        let len = match current.value.as_ref() {
            Value::Map(entries) => entries.len(),
            Value::Set(entries) => entries.len(),
            _ => return Err(RunFault::InvalidValue.into()),
        };
        let index = self.position(slot, &current.value, &key, len)?;
        if value.is_none() && index.is_some() {
            return Ok(());
        }
        // The caller's operand keeps the sign of its zero.
        let key = key.without_negative_zero();
        drop(current);
        let cell = slot.mutable.as_ref().ok_or(RunFault::InvalidValue)?;
        {
            let mut local = cell.borrow_mut();
            let size = len + usize::from(index.is_none());
            self.reserve_update(&mut local, size, value.as_ref().unwrap_or(&key))?;
            let LocalCollection {
                datum,
                index: cache,
                ..
            } = &mut *local;
            if !key.fits_child() {
                return Err(RunFault::ResourceLimit.into());
            }
            if let Some(cache) = cache {
                if index.is_none() {
                    self.index_key(cache, &key, len)?;
                    cache.add(&key);
                }
                if let Some(value) = &value {
                    cache.add(value);
                }
            }
            match (Rc::make_mut(&mut datum.value), value) {
                (Value::Map(entries), Some(value)) => match index {
                    Some(i) => {
                        let entry = entries.get_mut(i).ok_or(RunFault::InvalidPlan)?;
                        if let Some(cache) = cache {
                            cache.remove(&entry.1);
                        }
                        entry.1 = value;
                    }
                    None => entries.push((key, value)),
                },
                (Value::Set(entries), None) => entries.push(key),
                _ => return Err(RunFault::InvalidPlan.into()),
            }
            if let Some(cache) = cache {
                cache.apply(datum);
            } else {
                self.charge(size as u64)?;
                datum.refresh_shape();
            }
        }
        Ok(())
    }

    /// Charges the copy that an update makes of a collection that something else
    /// holds too, such as a snapshot.
    fn unshare(&mut self, local: &mut LocalCollection, len: usize) -> Step<()> {
        if Rc::strong_count(&local.datum.value) > 1 {
            self.charge(len as u64)?;
            self.allocate(local.datum.value.allocation_bytes())?;
            local.capacity = len;
        }
        Ok(())
    }

    /// Charges vector growth and any real copy retained by a snapshot.
    fn reserve_update(
        &mut self,
        local: &mut LocalCollection,
        len: usize,
        child: &Datum,
    ) -> Step<()> {
        if len > MAX_ELEMENTS {
            self.branch_on()?;
            return Err(RunFault::ResourceLimit.into());
        }
        if !child.fits_child() {
            self.operand(&child.label)?;
            self.branch_on()?;
            return Err(RunFault::ResourceLimit.into());
        }
        let (old, width) = match &*local.datum.value {
            Value::Array(v) | Value::Set(v) => (v.len(), 64),
            Value::Map(v) => (v.len(), 128),
            _ => return Err(RunFault::InvalidValue.into()),
        };
        self.unshare(local, old)?;
        let datum = &mut local.datum;
        // Use a logical capacity so the allocator cannot affect fuel.
        if len > local.capacity {
            self.charge(old as u64)?;
            let capacity = (local.capacity * 2).clamp(4, MAX_ELEMENTS);
            self.allocate(width * capacity)?;
            match Rc::make_mut(&mut datum.value) {
                Value::Array(v) | Value::Set(v) => v.reserve_exact(capacity - old),
                Value::Map(v) => v.reserve_exact(capacity - old),
                _ => unreachable!(),
            }
            local.capacity = capacity;
        }
        datum.label = self.operation_label()?;
        Ok(())
    }

    fn index_key(&mut self, index: &mut CollectionIndex, key: &Datum, position: usize) -> Step<()> {
        // Covers a B-tree slot at minimum occupancy and variable-length keys.
        self.allocate(192 + key.value.key_allocation_bytes())?;
        let key = ScalarKey::new(&key.value).ok_or(RunFault::InvalidValue)?;
        index.positions.entry(key).or_insert(position);
        index.scanned = position + 1;
        Ok(())
    }

    /// Local mutation joins the key into the container label. On the first
    /// probe of a copied collection, observe its keys before indexing them.
    fn position(
        &mut self,
        slot: &Slot,
        data: &Value,
        needle: &Datum,
        len: usize,
    ) -> Step<Option<usize>> {
        let keys = || -> Box<dyn Iterator<Item = &Datum> + '_> {
            match data {
                Value::Set(items) => Box::new(items.iter()),
                Value::Map(items) => Box::new(items.iter().map(|p| &p.0)),
                _ => unreachable!(),
            }
        };
        self.inspect(needle, true)?;
        if let Some(cell) = &slot.mutable {
            let mut local = cell.borrow_mut();
            if let Some(key) = ScalarKey::new(&needle.value) {
                if local.index.is_none() {
                    self.allocate(1536)?;
                    self.charge(len as u64)?;
                    let mut index = Box::<CollectionIndex>::default();
                    for child in data.children() {
                        if !child.fits_child() {
                            return Err(RunFault::ResourceLimit.into());
                        }
                        index.add(child);
                    }
                    local.index = Some(index);
                }
                let index = local.index.as_mut().expect("initialized above");
                self.charge(u64::from(usize::BITS - len.leading_zeros()))?;
                if let Some(i) = index.positions.get(&key) {
                    return Ok(Some(*i));
                }
                // Only observe the prefix a linear lookup would inspect.
                // Later probes resume at the first unobserved key.
                let start = index.scanned;
                for i in start..len {
                    let candidate = match data {
                        Value::Set(items) => items.get(i).ok_or(RunFault::InvalidPlan)?,
                        Value::Map(items) => &items.get(i).ok_or(RunFault::InvalidPlan)?.0,
                        _ => unreachable!(),
                    };
                    self.inspect(candidate, true)?;
                    if ScalarKey::new(&candidate.value).is_none() {
                        local.index = None;
                        return self.find(keys(), needle);
                    }
                    self.index_key(index, candidate, i)?;
                    if candidate.value.same_key(&needle.value) {
                        return Ok(Some(i));
                    }
                }
                return Ok(None);
            } else {
                local.index = None;
            }
        }
        self.find(keys(), needle)
    }

    fn find<'a>(
        &mut self,
        values: impl Iterator<Item = &'a Datum>,
        needle: &Datum,
    ) -> Step<Option<usize>> {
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
