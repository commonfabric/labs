//! Elements of arrays, and changes of local arrays in place.

use super::*;
use commonfabric_core_oplib::{collections::MAX_ELEMENTS, profile::BootstrapLibraryOp as Op};
use function::Projection::Element;
use iteration::ComparatorArray;

/// Whether the array method `name` changes its receiver.
pub(super) fn changes_array(name: &str) -> bool {
    matches!(
        name,
        "push" | "pop" | "shift" | "unshift" | "splice" | "sort" | "reverse" | "fill"
    )
}

/// Whether `op` assigns only if the present value calls for it.
pub(super) fn is_logical(op: &str) -> bool {
    matches!(op, "??=" | "||=" | "&&=")
}

impl<'a> Lower<'a, '_> {
    /// Refuses to change an array that other code can also see.
    fn owned(&self, f: &Frame, array: &Value, change: &str) -> Result<()> {
        if array.allocations.all_local {
            return Ok(());
        }
        Err(f.fail(&format!(
            "`{change}` can change only an array that this function made, and this one comes \
             from elsewhere. To change a list of the state, name it: `s.rows.push(row)` in the handler \
             or in a function declared in the handler, and `s.tags = [...s.tags, tag]` for a list \
             of plain values, also one in a row. To change a copy only, start with `const copy = xs.slice()`"
        )))
    }

    /// Reads the element at `index`, or `undefined` where the array has none.
    pub(super) fn element_at(
        &mut self,
        f: &mut Frame,
        mut array: Value,
        index: Value,
    ) -> Result<Value> {
        let TypeDef::Array { element } = self.plan.types[array.ty.0 as usize] else {
            return Err(f.fail("expected an indexed array"));
        };
        array.trace.extend(index.trace);
        let allocations = f.project(&array.allocations, Element);
        let item = f
            .push(
                self.ty(TypeDef::Optional { value: element }),
                Operation::ArrayGet {
                    array: array.id,
                    index: index.id,
                    out_of_range: OutOfRange::Absent,
                },
                array.trace,
            )
            .with_allocations(allocations);
        self.flat_element(f, item, element)
    }

    /// An array read adds an absence layer even for optional elements.
    /// TypeScript gives a missing element and an `undefined` one the same type.
    fn flat_element(&mut self, f: &mut Frame, item: Value, element: TypeId) -> Result<Value> {
        match self.plan.types[element.0 as usize] {
            TypeDef::Optional { .. } => self.map_optional(f, item, |_, _, value| Ok(value)),
            _ => Ok(item),
        }
    }

    /// A new array with the elements of `array` from the position `start`.
    pub(super) fn copied(&mut self, f: &mut Frame, array: Value, start: usize) -> Value {
        let elements = f.project(&array.allocations, Element);
        let start = Literal::Int {
            value: start as i64,
        };
        let start = self.literal(f, TypeDef::Int, start);
        let slice = Operation::ArraySlice {
            array: array.id,
            start: start.id,
            end: None,
        };
        let copy = f.push(array.ty, slice, array.trace);
        f.store(&copy.allocations, Element, &elements);
        copy
    }

    /// Lowers `list[i] = value`, and `??=`, `||=` and `&&=` in its place. The
    /// checker refuses `+=` and `++`, because the element can be absent.
    pub(super) fn element_assignment(
        &mut self,
        f: &mut Frame,
        m: &'a ComputedMemberExpression<'a>,
        op: &str,
        value: &'a Expression<'a>,
    ) -> Result<()> {
        let mut array = self.expr(f, &m.object)?;
        let TypeDef::Array { element } = self.plan.types[array.ty.0 as usize] else {
            return Err(f.fail("expected an array"));
        };
        self.owned(f, &array, "list[i] = value")?;
        let index = self.method_operand(f, &m.expression)?;
        if op == "=" {
            return self.set_element(f, array, index, value, element);
        }
        f.refresh(&mut array);
        let old = self.element_at(f, array.clone(), index.clone())?;
        self.assign_if(f, old, op, |this, inner| {
            this.set_element(inner, array, index, value, element)
        })
    }

    fn set_element(
        &mut self,
        f: &mut Frame,
        mut array: Value,
        index: Value,
        value: &'a Expression<'a>,
        element: TypeId,
    ) -> Result<()> {
        let mut value = self.expected(f, value, element)?;
        f.refresh(&mut array);
        f.refresh(&mut value);
        f.store(&array.allocations, Element, &value.allocations);
        array.trace.extend(index.trace);
        array.trace.extend(value.trace);
        f.collection_write(&mut array, self.graph.budget)?;
        let set = Operation::ArraySet {
            array: array.id,
            index: index.id,
            value: value.id,
        };
        f.push(array.ty, set, array.trace);
        Ok(())
    }

    /// Lowers a method that changes a local array in place.
    pub(super) fn change_array(
        &mut self,
        f: &mut Frame,
        c: &'a CallExpression<'a>,
        receiver: &Ty,
        name: &str,
        mut array: Value,
    ) -> Result<Value> {
        let TypeDef::Array { element } = self.plan.types[array.ty.0 as usize] else {
            return Err(f.fail("expected an array"));
        };
        self.owned(f, &array, name)?;
        let args: Vec<_> = c.arguments.iter().collect();
        if name == "sort" {
            let args: Vec<_> = args.iter().filter_map(|a| a.as_expression()).collect();
            let sorted = self.sorted(f, receiver, array.clone(), &args)?;
            f.refresh(&mut array);
            array.trace.extend(sorted.trace.iter().cloned());
            f.collection_write(&mut array, self.graph.budget)?;
            let target = array.clone();
            let result =
                self.iterate_indexed(f, sorted, Some(array), |_, inner, item, index| {
                    inner.push(
                        target.ty,
                        Operation::ArraySet {
                            array: target.id,
                            index,
                            value: item.id,
                        },
                        item.trace.clone(),
                    );
                    Ok(item.trace)
                })?;
            return result.ok_or_else(|| f.fail("missing sorted array"));
        }
        // The positions that `splice` and `fill` take. All other arguments are
        // elements.
        let positions = match name {
            "splice" => 0..2,
            "fill" => 1..3,
            _ => 0..0,
        };
        let mut bounds = vec![];
        let mut values = vec![];
        for (i, arg) in args.into_iter().enumerate() {
            match arg {
                Argument::SpreadElement(spread) => {
                    let items = self.expr(f, &spread.argument)?;
                    let items = self.iterated(f, items)?;
                    let items = self.collection_snapshot(f, items);
                    // The call reads the whole list before it changes the array.
                    let items = self.copied(f, items, 0);
                    let ty = self.graph.checked(&f.file, spread.argument.span())?.item();
                    values.push((items, Some(ty)));
                }
                arg => {
                    let arg = arg.to_expression();
                    if positions.contains(&i) {
                        bounds.push(self.method_operand(f, arg)?);
                    } else {
                        values.push((self.expected(f, arg, element)?, None));
                    }
                }
            }
        }
        f.refresh(&mut array);
        for bound in &bounds {
            array.trace.extend(bound.trace.iter().cloned());
        }
        for (value, _) in &mut values {
            f.refresh(value);
        }
        if name == "push" {
            for (value, list) in values {
                let trace = match list {
                    Some(ty) => self.append_items(f, &array, value, ty.as_ref())?,
                    None => self.append(f, &array, value),
                };
                array.trace.extend(trace);
            }
            f.collection_write(&mut array, self.graph.budget)?;
            return Ok(self.array_length(f, array));
        }
        let removed = f.project(&array.allocations, Element);
        for (value, _) in &values {
            f.store(&array.allocations, Element, &value.allocations);
            array.trace.extend(value.trace.iter().cloned());
        }
        f.collection_write(&mut array, self.graph.budget)?;
        let inserts =
            matches!(c.arguments.get(1), Some(Argument::NumericLiteral(n)) if n.value == 0.0);
        if matches!(name, "pop" | "shift") || name == "splice" && !inserts {
            f.array_removal(&array);
        }
        let id = array.id;
        let insert = values.iter().map(|(value, _)| value.id).collect();
        let bound = |i: usize| bounds.get(i).map(|v| v.id);
        let zero = self.literal(f, TypeDef::Int, Literal::Int { value: 0 }).id;
        let op = match name {
            "pop" | "shift" => {
                let op = if name == "pop" {
                    Operation::ArrayPop { array: id }
                } else {
                    Operation::ArrayShift { array: id }
                };
                let ty = self.ty(TypeDef::Optional { value: element });
                let item = f.push(ty, op, array.trace).with_allocations(removed);
                return self.flat_element(f, item, element);
            }
            "splice" => {
                // Without a count, the call removes everything after `start`.
                let all = MAX_ELEMENTS as i64;
                let all = self
                    .literal(f, TypeDef::Int, Literal::Int { value: all })
                    .id;
                let op = Operation::ArraySplice {
                    array: id,
                    start: bound(0).unwrap_or(zero),
                    delete: bound(1).unwrap_or(all),
                    insert,
                };
                let result = f.push(array.ty, op, array.trace);
                f.store(&result.allocations, Element, &removed);
                return Ok(result);
            }
            "unshift" => {
                let op = Operation::ArraySplice {
                    array: id,
                    start: zero,
                    delete: zero,
                    insert,
                };
                f.push(array.ty, op, array.trace.clone());
                return Ok(self.array_length(f, array));
            }
            "reverse" => Operation::ArrayReverse { array: id },
            "fill" => Operation::ArrayFill {
                array: id,
                value: insert.first().copied().unwrap_or(zero),
                start: bound(0).unwrap_or(zero),
                end: bound(1),
            },
            _ => return Err(f.fail(&format!("unsupported array method {name}"))),
        };
        Ok(f.push(array.ty, op, array.trace)
            .with_allocations(array.allocations))
    }

    /// Evaluates the list that a method or an index reads. The members of a
    /// state field come as handles, or in a view with the fields it uses.
    pub(super) fn read_list(
        &mut self,
        f: &mut Frame,
        source: &'a Expression<'a>,
        handles: bool,
        span: Span,
    ) -> Result<Value> {
        let Some(Binding::Field(name)) = self.binding(f, source) else {
            return self.expr(f, source);
        };
        let Some(slot) = self.state.get(&name) else {
            return self.expr(f, source);
        };
        let input = slot.input;
        let TypeDef::Reference {
            kind: RefKind::Members { interface },
        } = self.plan.types[self.plan.inputs[&input].ty.0 as usize]
        else {
            return self.expr(f, source);
        };
        // The projection has its own stable query ID, so both forms can occur
        // in one pattern.
        let project = f.pure && !handles;
        let query = QueryId(if project {
            slot.writable
                .ok_or_else(|| f.fail("missing member field"))?
                .0
        } else {
            input.0
        });
        if self.plan.inputs[&input].wish.is_some() && !f.ready.contains(&input) {
            return Err(f.fail("handle refusal before reading a wished collection"));
        }
        let element = self.member_query(&f.file, query, input, interface, project)?;
        let trace = self.read(f, &name, span)?.trace;
        Ok(f.push(
            self.ty(TypeDef::Array { element }),
            Operation::Query {
                query,
                arguments: vec![],
                cardinality: Cardinality::Many,
            },
            trace,
        ))
    }

    /// Lowers `toSorted`. The result is a new array.
    pub(super) fn sorted(
        &mut self,
        f: &mut Frame,
        receiver: &Ty,
        array: Value,
        args: &[&'a Expression<'a>],
    ) -> Result<Value> {
        let TypeDef::Array { element } = self.plan.types[array.ty.0 as usize] else {
            return Err(f.fail("expected an array"));
        };
        let [comparator] = args else {
            return self.sorted_by_text(f, receiver, array, element);
        };
        let mut array = self.copied(f, array, 0);
        // A comparator receives values from an array with no binding
        // provenance. Resolve row handles inside the comparator.
        let wrapper = match self.plan.types[element.0 as usize] {
            TypeDef::Reference { .. } => Some(self.layout(&[element])),
            _ => None,
        };
        if let Some(wrapper) = wrapper {
            array = self.map_values(f, array, wrapper, |this, inner, v| {
                Ok(this.value_record(inner, wrapper, &[v]))
            })?;
        }
        let (compare, trace) = self.comparator(
            &f.file.clone(),
            comparator,
            wrapper.unwrap_or(element),
            Some(ComparatorArray {
                caller: f,
                array: &array,
                wrapped: wrapper.map(|_| element),
            }),
        )?;
        array.trace.extend(trace);
        let sorted = f.push(
            array.ty,
            Operation::ArraySort {
                array: array.id,
                compare,
                captures: vec![],
            },
            array.trace,
        );
        if wrapper.is_none() {
            return Ok(sorted.with_allocations(array.allocations));
        }
        self.map_values(f, sorted, element, |_, inner, v| {
            Ok(inner.column(&v, 0, element))
        })
    }

    /// Sorts by the texts of the elements, as JavaScript does without a
    /// comparison function.
    fn sorted_by_text(
        &mut self,
        f: &mut Frame,
        receiver: &Ty,
        mut array: Value,
        element: TypeId,
    ) -> Result<Value> {
        match self.plan.types[element.0 as usize] {
            // The library sorts strings, and an enum's order is that of its
            // strings.
            TypeDef::Enum { .. } => {
                let item = receiver
                    .item()
                    .ok_or_else(|| f.fail("expected an array element"))?;
                let string = self.ty(TypeDef::String);
                let strings =
                    self.map_values(f, array, string, |this, inner, v| this.widen_enum(inner, v))?;
                let sorted = TypeDef::Array { element: string };
                let sorted = self.library(f, Op::ArrayToSorted, sorted, vec![strings]);
                self.map_values(f, sorted, element, |this, inner, v| {
                    this.convert_checked_value(inner, v, element, Some(&item))
                })
            }
            TypeDef::Number | TypeDef::String | TypeDef::Bool | TypeDef::Int | TypeDef::Unit => {
                f.refresh(&mut array);
                let sorted = TypeDef::Array { element };
                Ok(self.library(f, Op::ArrayToSorted, sorted, vec![array]))
            }
            _ => Err(f.fail("provide a sorting comparator")),
        }
    }

    /// Lowers `new Map(entries)`.
    pub(super) fn map_of(
        &mut self,
        f: &mut Frame,
        ty: TypeId,
        (key, value): (TypeId, TypeId),
        entries: &'a Argument<'a>,
    ) -> Result<Value> {
        let map = f.push(ty, Operation::MapNew { entries: vec![] }, Trace::new());
        let entries = entries.to_expression();
        let entries = if let Expression::ArrayExpression(_) = entries.get_inner_expression() {
            let element = self.layout(&[key, value]);
            let entry = self.ty(TypeDef::Array { element });
            self.expected(f, entries, entry)?
        } else {
            self.expr(f, entries)?
        };
        let entries = self.collection_snapshot(f, entries);
        self.iterate(f, entries, Some(map.clone()), |this, inner, entry| {
            let k = this.tuple_field(inner, &entry, 0)?;
            let k = this.convert_value(inner, k, key)?;
            let v = this.tuple_field(inner, &entry, 1)?;
            let v = this.convert_value(inner, v, value)?;
            inner.store(&map.allocations, Element, &v.allocations);
            let mut trace = k.trace;
            trace.extend(v.trace);
            let set = Operation::MapSet {
                map: map.id,
                key: k.id,
                value: v.id,
            };
            inner.push(ty, set, trace.clone());
            Ok(trace)
        })?
        .ok_or_else(|| f.fail("missing map"))
    }

    /// Lowers `Math.min` and `Math.max`, which also take a list as `...list`.
    pub(super) fn extreme(
        &mut self,
        f: &mut Frame,
        op: Op,
        args: &'a [Argument<'a>],
    ) -> Result<Value> {
        let mut values = vec![];
        let mut lists = vec![];
        for arg in args {
            match arg {
                Argument::SpreadElement(spread) => {
                    let list = self.expr(f, &spread.argument)?;
                    let list = self.collection_snapshot(f, list);
                    // A later argument can change the list.
                    lists.push(self.copied(f, list, 0));
                }
                arg => values.push(self.expr(f, arg.to_expression())?),
            }
        }
        let mut result = self.library(f, op, TypeDef::Number, values);
        for list in lists {
            result = self.fold(f, list, result, |this, inner, acc, item| {
                Ok(this.library(inner, op, TypeDef::Number, vec![acc, item]))
            })?;
        }
        Ok(result)
    }
}
