//! Reuses a leading filter over a fixed source within one Project operator.

use super::*;

/// How many results are saved. A row with a further control label runs the
/// filter again.
const MAX_ENTRIES: usize = 8;

/// The caller holds the source arrays, arguments, session and world fixed.
/// Only the last parameter (the projected row) changes between executions,
/// and with it the control label. One result is saved for each such label.
#[derive(Clone, Default)]
pub(crate) struct Projection(Rc<RefCell<Vec<Filter>>>);

struct Filter {
    entry: TimedLabel,
    branch: Option<TimedLabel>,
    observed: Option<TimedLabel>,
    spent: u64,
    allocated: usize,
    slots: [Slot; 4],
    items: Vec<Datum>,
    label: TimedLabel,
    capacity: usize,
}

// Allow only local filtering and snapshot reads. In particular, no calls,
// locals, dynamic inputs, or other mutations can influence the next row.
fn filter_body(block: &Block) -> bool {
    use Operation::*;
    block.instructions.iter().all(|i| match &i.operation {
        If { yes, no, .. } => filter_body(&yes.body) && filter_body(&no.body),
        IntCompare { .. }
        | ArrayGet { .. }
        | RowResolve { .. }
        | RowGet { .. }
        | RecordGet { .. }
        | ContextNumber { .. }
        | NumberCompare { .. }
        | RefEq { .. }
        | EnumEq { .. }
        | ArrayPush { .. }
        | Constant { .. }
        | IntArithmetic { .. } => true,
        _ => false,
    })
}

impl Projection {
    pub(crate) fn for_block(block: &Block) -> Option<Self> {
        use Operation::*;
        let [new, len, zero, filter, ..] = block.instructions.as_slice() else {
            return None;
        };
        let row = ValueId(block.parameters.len().checked_sub(1)? as u32);
        // Nested blocks have explicit arguments. Excluding the row from
        // the loop inputs also excludes it from both arms of every test.
        if let (ArrayNew { elements }, ArrayLen { array }, Constant { .. }, Loop { initial, body }) = (
            &new.operation,
            &len.operation,
            &zero.operation,
            &filter.operation,
        ) && elements.is_empty()
            && array.0 < row.0
            && !initial.contains(&row)
            && filter_body(body)
        {
            Some(Self::default())
        } else {
            None
        }
    }

    pub(super) fn resume(&self, vm: &mut Machine<'_, '_, '_>, root: &mut Frame<'_>) -> Step<()> {
        let entries = self.0.borrow();
        // A new control label or a short fuel budget must execute normally
        // so even the first fault has exactly the observations it would have had.
        let saved = entries
            .iter()
            .find(|saved| vm.branch.as_ref() == Some(&saved.entry));
        let Some(saved) = saved.filter(|saved| vm.fuel.remaining() >= saved.spent) else {
            return Ok(());
        };
        vm.charge(saved.spent)?;
        vm.allocated = saved.allocated;
        vm.branch.clone_from(&saved.branch);
        vm.fuel_label.clone_from(&saved.observed);
        let mut local = LocalCollection::new(Datum::new(
            Value::Array(saved.items.clone()),
            saved.label.clone(),
        ));
        local.capacity = saved.capacity;
        let cell = Rc::new(RefCell::new(local));
        vm.collections.push(cell.clone());
        let [mut seed, len, zero, mut result] = saved.slots.clone();
        seed.mutable = Some(cell.clone());
        result.mutable = Some(cell);
        root.slots.extend([seed, len, zero, result]);
        root.next = 4;
        Ok(())
    }

    pub(super) fn save(
        &self,
        vm: &Machine<'_, '_, '_>,
        root: &Frame<'_>,
        entry: TimedLabel,
        fuel: u64,
    ) {
        let mut entries = self.0.borrow_mut();
        if entries.len() == MAX_ENTRIES || entries.iter().any(|saved| saved.entry == entry) {
            return;
        }
        let [seed, len, zero, result] = &root.slots[root.block.parameters.len()..] else {
            return;
        };
        let (Some(a), Some(b)) = (&seed.mutable, &result.mutable) else {
            return;
        };
        if !Rc::ptr_eq(a, b)
            || !vm.represented_rows.is_empty()
            || !vm.overlay.text_values.is_empty()
        {
            return;
        }
        let local = a.borrow();
        let Value::Array(items) = &*local.datum.value else {
            return;
        };
        if local.datum.has_aliases() {
            return;
        }
        // Copy the items, never the live cell. An extra strong reference to
        // the array would change copy-on-write fuel on a later push.
        entries.push(Filter {
            entry,
            branch: vm.branch.clone(),
            observed: vm.fuel_label.clone(),
            spent: fuel - vm.fuel.remaining(),
            allocated: vm.allocated,
            slots: [
                Slot::immutable(seed.datum.clone()),
                len.clone(),
                zero.clone(),
                Slot::immutable(result.datum.clone()),
            ],
            items: items.clone(),
            label: local.datum.label.clone(),
            capacity: local.capacity,
        });
    }
}
