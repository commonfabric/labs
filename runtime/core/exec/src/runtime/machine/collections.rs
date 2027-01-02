//! Typed collection instructions and run-local mutation.

use commonfabric_core_ir::plan::*;
use commonfabric_core_kernel::Observed;
use commonfabric_core_oplib::{
    collections::{self, Data, MAX_ELEMENTS, MOVED_ELEMENTS},
    profile::BootstrapLibraryOp,
    text::relative_index,
    value::ScalarValue,
};

use super::super::value::{CollectionIndex, LocalCollection, ScalarKey, ScanRows};
use super::{Datum, Failure, Frame, Machine, RunFault, Slot, Step, Value};
use crate::{
    eval::library,
    runtime::numeric::{as_number, index, number},
};
use std::{borrow::Cow, rc::Rc};

impl Machine<'_, '_, '_> {
    pub(super) fn observe_scan(&mut self, slot: &Slot, local: &LocalCollection) -> Step<()> {
        let label = Self::join(self.labels, &slot.datum.label, &local.datum.label)?;
        self.operand(&label)?;
        self.branch_on()
    }

    /// Handles row sequences without constructing an array for the full source.
    fn scan_operation(
        &mut self,
        frame: &Frame<'_>,
        instruction: &Instruction,
        slot: &Slot,
        local: &LocalCollection,
        rows: &ScanRows,
    ) -> Step<Option<Slot>> {
        use Operation::*;
        self.observe_scan(slot, local)?;
        let rows = match (rows, &instruction.operation) {
            (ScanRows::Keys(rows), _) => rows,
            (ScanRows::Count(count), ArrayLen { .. }) => {
                self.charge(1)?;
                return self.immutable_result(self.size(instruction.result, *count));
            }
            (ScanRows::Count(_), _) => return Err(Failure::invalid_value()),
        };
        let item = |(key, label): &(crate::RowKey, commonfabric_core_kernel::TimedLabel)| {
            Datum::new(
                Value::Reference(crate::Reference::Row(key.clone())),
                label.clone(),
            )
        };
        match instruction.operation {
            ArrayLen { .. } => {
                self.charge(1)?;
                self.immutable_result(self.size(instruction.result, rows.len()))
            }
            ArrayGet {
                index,
                ref out_of_range,
                ..
            } => {
                self.charge(1)?;
                match self.array_position(frame, index, rows.len())? {
                    Some(i) => {
                        let (key, label) = &rows[i];
                        self.operand(label)?;
                        let mut slot = self
                            .result(Value::Reference(crate::Reference::Row(key.clone())), false)?;
                        slot.datum.label = self.passed(label)?;
                        slot.scan_item = true;
                        Ok(Some(slot))
                    }
                    None if *out_of_range == OutOfRange::Absent => {
                        self.immutable_result(Value::Undefined)
                    }
                    None => Err(RunFault::Range.into()),
                }
            }
            ArraySlice { start, end, .. } => {
                self.charge(rows.len() as u64)?;
                let range = self.array_limits(frame, rows.len(), start, end)?;
                if range.len() > MAX_ELEMENTS {
                    return Err(Failure::elements());
                }
                self.allocate(range.len() * 128)?;
                self.array_result(rows[range].iter().map(item).collect())
            }
            // A scan stands for more rows than an array value may hold.
            _ => Err(Failure::elements()),
        }
    }

    fn mutate(&mut self, slot: &Slot, value: Value) -> Step<()> {
        let cell = slot.mutable.as_ref().ok_or_else(Failure::invalid_value)?;
        self.allocate_value(&value)?;
        let datum = Datum::new(value, self.operation_label()?);
        *cell.borrow_mut() = LocalCollection::new(datum);
        Ok(())
    }

    /// Reserves the input-dependent work of a collection instruction.
    fn collection<'a>(
        &mut self,
        frame: &'a Frame<'_>,
        id: ValueId,
        scan: bool,
    ) -> Step<(&'a Slot, Cow<'a, Datum>)> {
        let slot = frame.slot(id)?;
        let datum = self.arg_ref(frame, id)?;
        self.branch_on()?;
        let len = match &*datum.value {
            Value::Array(values) | Value::Set(values) => values.len(),
            Value::Map(entries) => entries.len(),
            _ => return Err(Failure::invalid_value()),
        };
        if len > MAX_ELEMENTS {
            return Err(Failure::elements());
        }
        self.charge(if scan { len as u64 } else { 1 })?;
        Ok((slot, datum))
    }

    fn elements(&mut self, len: usize) -> Step<()> {
        if len > MAX_ELEMENTS {
            return Err(Failure::elements());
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

    /// Publishes a new mutable array with the current operation label.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn array_result(&mut self, items: Vec<Datum>) -> Step<Option<Slot>> {
        self.result(Value::Array(items), true).map(Some)
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(super) fn array(
        &mut self,
        frame: &Frame<'_>,
        instruction: &Instruction,
        calls: usize,
    ) -> Step<Option<Slot>> {
        use Operation::*;
        if let ArrayLen { array } | ArrayGet { array, .. } | ArraySlice { array, .. } =
            instruction.operation
            && let slot = frame.slot(array)?
            && let Some(cell) = &slot.mutable
            && let local = cell.borrow()
            && let Some(rows) = &local.rows
        {
            return self.scan_operation(frame, instruction, slot, &local, rows);
        }
        if let ArrayPush { array, value } = instruction.operation
            && let slot = frame.slot(array)?
            && let Some(cell) = &slot.mutable
            && frame.slot(value)?.scan_item
            && cell.borrow().capacity >= MAX_ELEMENTS
            && (cell.borrow().rows.is_some()
                || matches!(&*cell.borrow().datum.value, Value::Array(items) if items.len() == MAX_ELEMENTS))
        {
            self.observe_scan(slot, &cell.borrow())?;
            self.charge(1)?;
            let value = self.added(|vm| vm.arg(frame, value))?;
            let mut local = cell.borrow_mut();
            let key = |item: &Datum| {
                if item.query_cursor().is_some() {
                    return Err(Failure::limit());
                }
                let Value::Reference(crate::Reference::Row(key)) = &*item.value else {
                    return Err(Failure::limit());
                };
                Ok((key.clone(), item.label.clone()))
            };
            let entry = key(&value)?;
            if local.rows.is_none() {
                let Value::Array(items) = &*local.datum.value else {
                    return Err(Failure::invalid_value());
                };
                self.charge(items.len() as u64)?;
                self.allocate(items.len() * 128)?;
                let keys = items.iter().map(key).collect::<Step<Vec<_>>>()?;
                local.rows = Some(ScanRows::Keys(Rc::new(keys)));
                local.datum = Datum::new(Value::Undefined, self.operation_label()?);
            }
            self.allocate(128)?;
            local.datum.label = self.operation_label()?;
            let Some(ScanRows::Keys(rows)) = &mut local.rows else {
                return Err(Failure::invalid_value());
            };
            let rows = Rc::get_mut(rows).ok_or_else(Failure::invalid_value)?;
            rows.push(entry);
            return self.immutable_result(self.size(instruction.result, rows.len()));
        }
        let value = match &instruction.operation {
            ArrayLen { array } => {
                let value = self.branch_arg(frame, *array)?;
                if let Value::Reason(reason) = *value.value {
                    return self.immutable_result(Value::Reason(reason));
                }
                let len = array_length(&value.value)?;
                self.charge(1)?;
                self.size(instruction.result, len)
            }
            ArrayNew { elements } => {
                self.elements(elements.len())?;
                let elements = self.members(|vm| vm.parts(frame, elements))?;
                return self.array_result(elements);
            }
            ArrayConcat { arrays } => {
                let mut joined = Vec::new();
                for array in arrays {
                    let (_, datum) = self.collection(frame, *array, true)?;
                    let Value::Array(items) = &*datum.value else {
                        return Err(Failure::invalid_value());
                    };
                    self.elements(joined.len().saturating_add(items.len()))?;
                    joined.extend_from_slice(items);
                }
                return self.array_result(joined);
            }
            operation => {
                let array = match operation {
                    ArrayGet { array, .. }
                    | ArrayPush { array, .. }
                    | ArraySet { array, .. }
                    | ArraySlice { array, .. }
                    | ArrayPop { array }
                    | ArrayShift { array }
                    | ArraySplice { array, .. }
                    | ArrayReverse { array }
                    | ArrayFill { array, .. }
                    | ArraySort { array, .. } => *array,
                    _ => return Err(Failure::invalid_plan()),
                };
                let (slot, datum) = self.collection(
                    frame,
                    array,
                    !matches!(
                        operation,
                        ArrayGet { .. }
                            | ArrayPush { .. }
                            | ArraySet { .. }
                            | ArrayPop { .. }
                            | ArrayShift { .. }
                    ),
                )?;
                let Value::Array(items) = &*datum.value else {
                    return Err(Failure::invalid_value());
                };
                match operation {
                    ArrayGet {
                        index: position,
                        out_of_range,
                        ..
                    } => match self.array_position(frame, *position, items.len())? {
                        Some(i) => return self.select(&items[i]),
                        None if *out_of_range == OutOfRange::Absent => Value::Undefined,
                        None => return Err(RunFault::Range.into()),
                    },
                    ArrayPush { value, .. } | ArraySet { value, .. } => {
                        // An index equal to the length appends the value.
                        let position = match operation {
                            ArraySet { index, .. } => self
                                .array_position(frame, *index, items.len() + 1)?
                                .ok_or(RunFault::Range)?,
                            _ => items.len(),
                        };
                        let value = self.added(|vm| vm.part(frame, *value))?;
                        let length = items.len().max(position + 1);
                        drop(datum);
                        let cell = slot.mutable.as_ref().ok_or_else(Failure::invalid_value)?;
                        let mut local = cell.borrow_mut();
                        self.reserve_update(&mut local, length, &value)?;
                        local.append_child(&value);
                        let Value::Array(items) = Rc::make_mut(&mut local.datum.value) else {
                            unreachable!()
                        };
                        match items.get_mut(position) {
                            Some(item) => *item = value,
                            None => items.push(value),
                        }
                        drop(local);
                        if matches!(operation, ArraySet { .. }) {
                            return Ok(Some(slot.clone()));
                        }
                        self.size(instruction.result, length)
                    }
                    ArraySlice { start, end, .. } => {
                        let limits = self.array_limits(frame, items.len(), *start, *end)?;
                        return self.array_result(items[limits].to_vec());
                    }
                    ArrayPop { .. } | ArrayShift { .. } => {
                        let cell = slot.mutable.as_ref().ok_or_else(Failure::invalid_value)?;
                        // What stays in the array does not depend on the removed element.
                        let label = self.operation_label()?;
                        let first = matches!(operation, ArrayShift { .. }) && !items.is_empty();
                        let removed = if first { items.first() } else { items.last() };
                        let removed = match removed {
                            Some(item) => self.select(item)?,
                            None => self.immutable_result(Value::Undefined)?,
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
                        let (start, delete) = self.pair(frame, *start, *delete)?;
                        self.branch_on()?;
                        let start = relative_index(index(&start.value)?, items.len());
                        let delete =
                            (index(&delete.value)?.trunc() as usize).min(items.len() - start);
                        self.elements(items.len() - delete + insert.len())?;
                        let insert = self.added(|vm| vm.parts(frame, insert))?;
                        let end = start + delete;
                        let mut updated = Vec::with_capacity(items.len() - delete + insert.len());
                        updated.extend_from_slice(&items[..start]);
                        updated.extend(insert);
                        updated.extend_from_slice(&items[end..]);
                        let removed = items[start..end].to_vec();
                        self.replace_array(slot, updated)?;
                        return self.array_result(removed);
                    }
                    ArrayReverse { .. } => {
                        let mut reversed = items.clone();
                        reversed.reverse();
                        self.replace_array(slot, reversed)?;
                        return Ok(Some(slot.clone()));
                    }
                    ArrayFill {
                        value, start, end, ..
                    } => {
                        let limits = self.array_limits(frame, items.len(), *start, *end)?;
                        let value = self.added(|vm| vm.part(frame, *value))?;
                        let mut items = items.clone();
                        items[limits].fill(value);
                        self.replace_array(slot, items)?;
                        return Ok(Some(slot.clone()));
                    }
                    ArraySort {
                        compare, captures, ..
                    } => {
                        let captures = self.branch_arguments(frame, captures, None)?;
                        let items = self.sort(items, *compare, &captures, calls)?;
                        self.replace_array(slot, items)?;
                        return Ok(Some(slot.clone()));
                    }
                    _ => return Err(Failure::invalid_plan()),
                }
            }
        };
        self.immutable_result(value)
    }

    /// Runs a library operation that only chooses and orders elements. It gets
    /// numbers in place of the elements, so that each keeps its own label
    /// (LABEL-116). `from` is the first argument that holds elements after the
    /// array itself. A sort reads all elements, so their labels count for the
    /// order.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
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
                        self.inspect(&value, false)?;
                        library::to_data(&value)?
                    } else {
                        let places = first..elements.len();
                        Data::Array(places.map(|i| Data::number(i as f64)).collect())
                    }
                }
                _ if i == 0 => return Err(Failure::invalid_value()),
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
            collections::UNDEFINED => self.immutable_result(Value::Undefined),
            Data::Array(places) => {
                let items = places.iter().map(|place| element(place).cloned());
                let items = items
                    .collect::<Option<Vec<_>>>()
                    .ok_or(RunFault::InvalidValue)?;
                self.array_result(items)
            }
            place => {
                let chosen = element(&place).ok_or(RunFault::InvalidValue)?;
                self.select(chosen)
            }
        }
    }

    /// Observes the index even when an absent read is allowed.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn array_position(
        &mut self,
        frame: &Frame<'_>,
        id: ValueId,
        len: usize,
    ) -> Step<Option<usize>> {
        let position = self.branch_arg(frame, id)?;
        Ok(array_index(index(&position.value)?).filter(|&p| p < len))
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn replace_array(&mut self, slot: &Slot, items: Vec<Datum>) -> Step<()> {
        self.mutate(slot, Value::Array(items))
    }

    fn array_limits(
        &mut self,
        frame: &Frame<'_>,
        len: usize,
        start: ValueId,
        end: Option<ValueId>,
    ) -> Step<std::ops::Range<usize>> {
        // Without an end, the start is read twice.
        let (start, limit) = self.pair(frame, start, end.unwrap_or(start))?;
        let start = relative_index(index(&start.value)?, len);
        let end = match end {
            Some(_) => relative_index(index(&limit.value)?, len),
            None => len,
        };
        self.branch_on()?;
        Ok(start..end.max(start))
    }

    /// A stable merge sort runs the plan comparator on the same fuel and branch label.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn sort(
        &mut self,
        items: &[Datum],
        compare: FunctionId,
        captures: &[Slot],
        calls: usize,
    ) -> Step<Vec<Datum>> {
        let order = crate::merge_order(
            self,
            items.len(),
            |vm, len| vm.charge(len as u64),
            |vm, i, j| {
                let (a, b) = (&items[i], &items[j]);
                vm.operand(&a.label)?;
                vm.operand(&b.label)?;
                vm.branch_on()?;
                Ok(match (&*a.value, &*b.value) {
                    (_, Value::Undefined) => false,
                    (Value::Undefined, _) => true,
                    _ => {
                        vm.charge(1)?;
                        let mut args = vm.spare_slots.pop().unwrap_or_default();
                        args.push(Slot::of(a.clone()));
                        args.push(Slot::of(b.clone()));
                        args.extend_from_slice(captures);
                        let result = vm.nested_call(compare, args, calls, Observed::default())?;
                        vm.operand(&result.label)?;
                        vm.branch_on()?;
                        as_number(&result.value)? > 0.0
                    }
                })
            },
        )?;
        Ok(crate::map_vec(order, |i| items[i].clone()))
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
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
                    let (key, value) = self.entry(frame, pair.key, pair.value)?;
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
            _ => return Err(Failure::invalid_plan()),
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
        let (probe, value) = match (probe, op) {
            (Some(key), MapSet { value, .. }) => {
                let (key, value) = self.entry(frame, key, *value)?;
                (Some(key), Some(value))
            }
            (Some(key), _) => (Some(self.arg(frame, key)?), None),
            (None, _) => (None, None),
        };
        if matches!(op, MapSet { .. } | SetAdd { .. }) {
            drop(current);
            self.put(slot, probe.ok_or_else(Failure::invalid_plan)?, value)?;
            return Ok(Some(slot.clone()));
        }
        let data = current.value.as_ref();
        let len = match data {
            Value::Set(items) => items.len(),
            Value::Map(items) => items.len(),
            _ => return Err(Failure::invalid_value()),
        };
        let index = match &probe {
            Some(key) => self.position(slot, data, key, len)?,
            None => None,
        };
        let result = match (op, data) {
            (SetSize { .. } | MapSize { .. }, _) => self.size(instruction.result, len),
            (SetHas { .. } | MapHas { .. }, _) => Value::Bool(index.is_some()),
            (MapGet { .. }, Value::Map(entries)) => match index {
                Some(i) => return self.select(&entries[i].1),
                None => Value::Undefined,
            },
            (SetValues { .. }, Value::Set(values)) => {
                return self.array_result(values.clone());
            }
            (MapEntries { .. }, Value::Map(entries)) => {
                let label = self.operation_label()?;
                let mut pairs = Vec::with_capacity(entries.len());
                for (key, value) in entries {
                    let pair = Value::Record([(0, key.clone()), (1, value.clone())].into());
                    pairs.push(Datum::new(pair, label.clone()));
                }
                return self.array_result(pairs);
            }
            (MapClear { .. } | SetClear { .. }, _) => {
                let empty = if matches!(op, MapClear { .. }) {
                    Value::Map(vec![])
                } else {
                    Value::Set(vec![])
                };
                self.mutate(slot, empty)?;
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
                        _ => return Err(Failure::invalid_plan()),
                    }
                    self.mutate(slot, modified)?;
                }
                Value::Bool(index.is_some())
            }
            _ => return Err(Failure::invalid_plan()),
        };
        self.immutable_result(result)
    }

    fn put(&mut self, slot: &Slot, key: Datum, value: Option<Datum>) -> Step<()> {
        let current = self.datum(slot)?;
        let len = match current.value.as_ref() {
            Value::Map(entries) => entries.len(),
            Value::Set(entries) => entries.len(),
            _ => return Err(Failure::invalid_value()),
        };
        let index = self.position(slot, &current.value, &key, len)?;
        if value.is_none() && index.is_some() {
            return Ok(());
        }
        // The caller's operand keeps the sign of its zero.
        let key = key.without_negative_zero();
        drop(current);
        let cell = slot.mutable.as_ref().ok_or_else(Failure::invalid_value)?;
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
                return Err(Failure::value_depth());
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
                        if let Some(cache) = cache {
                            cache.remove(&entries[i].1);
                        }
                        entries[i].1 = value;
                    }
                    None => entries.push((key, value)),
                },
                (Value::Set(entries), None) => entries.push(key),
                _ => return Err(Failure::invalid_plan()),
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
            return Err(Failure::elements());
        }
        if !child.fits_child() {
            return self.too_deep(child);
        }
        let (old, width) = match &*local.datum.value {
            Value::Array(v) | Value::Set(v) => (v.len(), 64),
            Value::Map(v) => (v.len(), 128),
            _ => return Err(Failure::invalid_value()),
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
        let key = ScalarKey::new(&key.value).ok_or_else(Failure::invalid_value)?;
        remember_first(index, key, position);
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
        self.inspect(needle, false)?;
        if let Some(cell) = &slot.mutable {
            let mut local = cell.borrow_mut();
            if let Some(key) = ScalarKey::new(&needle.value) {
                if local.index.is_none() {
                    self.allocate(1536)?;
                    self.charge(len as u64)?;
                    let mut index = Box::<CollectionIndex>::default();
                    for child in data.children() {
                        if !child.fits_child() {
                            return Err(Failure::value_depth());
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
                        Value::Set(items) => &items[i],
                        Value::Map(items) => &items[i].0,
                        _ => unreachable!(),
                    };
                    self.inspect(candidate, false)?;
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
            self.inspect(value, false)?;
            self.branch_on()?;
            if value.value.same_key(&needle.value) {
                return Ok(Some(index));
            }
        }
        Ok(None)
    }
}

/// Byte buffers have a byte budget independent of the collection element limit.
fn array_length(value: &Value) -> Step<usize> {
    match value {
        Value::Bytes(bytes) => Ok(bytes.0.len()),
        Value::Array(items) if items.len() <= MAX_ELEMENTS => Ok(items.len()),
        Value::Array(_) => Err(Failure::elements()),
        _ => Err(Failure::invalid_value()),
    }
}

fn array_index(value: f64) -> Option<usize> {
    (value.is_finite() && value >= 0.0 && value.fract() == 0.0).then_some(value as usize)
}

commonfabric_core_oplib::select_build! {
    browser {
        fn remember_first(index: &mut CollectionIndex, key: ScalarKey, position: usize) {
            index.scanned = position + 1;
            if !index.positions.contains_key(&key) {
                index.positions.insert(key, position);
            }
        }
    }
    full {
        fn remember_first(index: &mut CollectionIndex, key: ScalarKey, position: usize) {
            index.scanned = position + 1;
            index.positions.entry(key).or_insert(position);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_length_counts_bytes_independently_of_the_array_element_limit() {
        for len in [0, 3, MAX_ELEMENTS + 1] {
            let value = Value::Bytes(Bytes(vec![255; len]));
            assert_eq!(array_length(&value).ok(), Some(len));
        }
        assert!(array_length(&Value::Opaque(Bytes(vec![1]))).is_err());
    }

    #[test]
    fn indexing_past_duplicate_keys_preserves_the_first_match() {
        let mut index = CollectionIndex::default();
        for (position, key) in [1, 2, 1, 3].into_iter().enumerate() {
            remember_first(&mut index, ScalarKey::Int(key), position);
        }
        assert_eq!(index.positions[&ScalarKey::Int(1)], 0);
        assert_eq!(index.positions[&ScalarKey::Int(3)], 3);
        assert_eq!(index.scanned, 4);
    }
}
