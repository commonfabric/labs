//! Looks a row up in a list whose rows a query has already read once.
//!
//! `list.indexOf(row)` is a loop over the list. A page that numbers its rows
//! runs it for every row, so the work would grow with the square of the length.
//! The functions of one query evaluation share the positions of each list that
//! they search. A search has the result and the label of the loop.

use super::*;
use crate::runtime::{Reference, value::ScalarKey};
use commonfabric_core_oplib::profile::BootstrapLibraryOp;

/// How many lists stay indexed. A list that comes back later is read again.
const MAX_LISTS: usize = 8;

/// The state that the function runs of one query evaluation share.
#[derive(Clone, Default)]
pub(crate) struct Positions(Rc<RefCell<Known>>);

#[derive(Default)]
struct Known {
    /// What each loop searches for, or none if it does something else. The plan
    /// outlives the evaluation, so the address names the instruction.
    loops: HashMap<*const Instruction, Option<Search>>,
    /// Keeping the list alive prevents reuse of its address.
    lists: Vec<(Rc<Value>, Rc<List>)>,
}

/// A loop that compares each element of a list with one row. The numbers are
/// positions among the inputs of the loop.
#[derive(Clone, Copy)]
struct Search {
    list: usize,
    length: usize,
    cursor: usize,
    row: usize,
    found: Outcome,
}

#[derive(Clone, Copy)]
enum Outcome {
    /// The loop ends at the first match.
    Leaves,
    /// The loop collects the answers, and the operations after it only choose
    /// the first or the last match.
    Position { last: bool },
}

struct List {
    first: PlanTable<ScalarKey, usize>,
    last: PlanTable<ScalarKey, usize>,
    /// The joined label of the elements read so far, at each number of elements
    /// where it changes.
    labels: Vec<(usize, TimedLabel)>,
    /// Whether every element is a row or an instance.
    rows: bool,
}

/// How a loop goes on.
pub(super) enum Searched {
    /// As it is written.
    Runs,
    /// With these inputs, which leave out the elements before the match.
    Resumes(Vec<Slot>),
    /// The results of the loop and of the operations that use it are published.
    Done,
}

/// The value that each instruction of a block defines.
fn results(block: &Block) -> Vec<ValueId> {
    let mut next = block.parameters.len() as u32;
    crate::map_vec(&block.instructions, |step| {
        let id = ValueId(next);
        next += u32::from(step.result.is_some());
        id
    })
}

fn literal(plan: &ExecutablePlan, step: &Instruction, literal: &Literal) -> bool {
    matches!(step.operation, Operation::Constant { constant }
        if matches!(plan.constants.get(constant.0 as usize),
            Some(Constant::Value { value, .. }) if value == literal))
}

/// Whether a block goes on after the instruction that contains it.
fn passes(arm: &Arm) -> bool {
    arm.body.instructions.is_empty() && arm.body.exit == Exit::Yield { value: None }
}

impl Search {
    fn of(plan: &ExecutablePlan, block: &Block, at: usize) -> Option<Self> {
        use Operation::*;
        let step = &block.instructions[at];
        let Loop { initial, body } = &step.operation else {
            return None;
        };
        let [test, end, get, converts @ .., compare, answer, one, add] =
            body.instructions.as_slice()
        else {
            return None;
        };
        let ids = results(body);
        let id = |from_end: usize| ids[ids.len() - from_end];
        let IntCompare {
            op: Comparison::GreaterEqual,
            left: cursor,
            right: length,
        } = test.operation
        else {
            return None;
        };
        let ArrayGet {
            array,
            index,
            out_of_range: OutOfRange::Fault,
        } = get.operation
        else {
            return None;
        };
        let RefEq { left, right } = compare.operation else {
            return None;
        };
        let If { condition, yes, no } = &end.operation else {
            return None;
        };
        let Exit::Branch { target: leave } = &yes.body.exit else {
            return None;
        };
        let row = if left == ids[2] { right } else { left };
        let inputs = body.parameters.len();
        let input = |value: ValueId| {
            let at = value.0 as usize;
            (at < inputs).then_some(at)
        };
        let mut next = crate::map_vec(0..inputs as u32, ValueId);
        *next.get_mut(cursor.0 as usize)? = id(1);
        if index != cursor
            || *condition != ids[0]
            || !yes.body.instructions.is_empty()
            || leave.depth != 1
            || leave.kind != BranchKind::Leave
            || !passes(no)
            || left == right
            || left != ids[2] && right != ids[2]
            || !converts
                .iter()
                .all(|step| matches!(step.operation, Convert { value, .. } if value == cursor))
            || !literal(plan, one, &Literal::Int { value: 1 })
            || add.operation
                != (IntArithmetic {
                    op: Arithmetic::Add,
                    left: cursor,
                    right: id(2),
                })
            || body.exit
                != (Exit::Branch {
                    target: Branch {
                        depth: 0,
                        kind: BranchKind::Continue,
                        arguments: next,
                    },
                })
        {
            return None;
        }
        let found = match &answer.operation {
            If { condition, no, .. } if *condition == id(4) && passes(no) => Outcome::Leaves,
            ArrayPush { array, value } if *value == id(4) => {
                let [left] = leave.arguments.as_slice() else {
                    return None;
                };
                if yes.arguments.get(left.0 as usize) != Some(array) {
                    return None;
                }
                let last = Self::position(plan, block, at, initial[input(*array)?])?;
                Outcome::Position { last }
            }
            _ => return None,
        };
        Some(Self {
            list: input(array)?,
            length: input(length)?,
            cursor: input(cursor)?,
            row: input(row)?,
            found,
        })
    }

    /// Whether the two instructions after the loop ask for the first or the last
    /// match, and nothing else reads the answers.
    fn position(plan: &ExecutablePlan, block: &Block, at: usize, flags: ValueId) -> Option<bool> {
        let ids = results(block);
        let [yes, search, after @ ..] = &block.instructions[at + 1..] else {
            return None;
        };
        let Operation::Library { op, arguments, .. } = &search.operation else {
            return None;
        };
        let last = op.0 == BootstrapLibraryOp::ArrayLastIndexOf as u32;
        let new = ids[..at].iter().position(|id| *id == flags)?;
        if !last && op.0 != BootstrapLibraryOp::ArrayIndexOf as u32
            || *arguments != [ids[at], ids[at + 1]]
            || !literal(plan, yes, &Literal::Bool { value: true })
            || !matches!(&block.instructions[new].operation,
                Operation::ArrayNew { elements } if elements.is_empty())
        {
            return None;
        }
        let rest = Block {
            parameters: Vec::new(),
            result: None,
            instructions: [&block.instructions[..at], after].concat(),
            exit: block.exit.clone(),
        };
        let used = rest.used_values();
        (!used.contains(&flags) && !used.contains(&ids[at])).then_some(last)
    }
}

/// The key of a row or an instance.
fn key(value: &Datum) -> Option<ScalarKey> {
    match &*value.value {
        Value::Reference(Reference::Row(_) | Reference::Handle(_)) if !value.has_aliases() => {
            ScalarKey::new(&value.value)
        }
        _ => None,
    }
}

impl List {
    /// Reads the elements up to the first one that is not a row, and charges for
    /// each of them.
    fn read(machine: &mut Machine<'_, '_, '_>, items: &[Datum]) -> Step<Self> {
        let mut list = Self {
            first: PlanTable::new(),
            last: PlanTable::new(),
            labels: Vec::new(),
            rows: true,
        };
        let mut keys = Vec::with_capacity(items.len());
        let mut joined = Observed::default();
        let mut previous = None;
        for (at, item) in items.iter().enumerate() {
            if let Err(error) = machine.charge(1) {
                // The list is read this far because these elements are rows.
                if !joined.is_empty() {
                    let joined = machine.labels.computed(&joined);
                    machine.observe(&joined)?;
                }
                return Err(error);
            }
            if previous != Some(&item.label) {
                machine.labels.depend(&mut joined, &item.label)?;
                previous = Some(&item.label);
                let joined = machine.labels.computed(&joined);
                if list.labels.last().is_none_or(|(_, label)| *label != joined) {
                    list.labels.push((at + 1, joined));
                }
            }
            let Some(key) = key(item) else {
                list.rows = false;
                return Ok(list);
            };
            keys.push((key, at));
        }
        list.last = crate::table(keys.clone());
        keys.reverse();
        list.first = crate::table(keys);
        Ok(list)
    }

    /// The joined label of the first `count` elements.
    fn label(&self, count: usize) -> Option<&TimedLabel> {
        let read = self.labels.partition_point(|(at, _)| *at <= count);
        Some(&self.labels.get(read.checked_sub(1)?)?.1)
    }
}

impl Machine<'_, '_, '_> {
    /// Answers a loop that searches a list for a row. The frame stands after it.
    pub(super) fn search(
        &mut self,
        frame: &mut Frame<'_>,
        instruction: &Instruction,
    ) -> Step<Searched> {
        let Some(positions) = self.positions.clone() else {
            return Ok(Searched::Runs);
        };
        let Operation::Loop { initial, .. } = &instruction.operation else {
            return Ok(Searched::Runs);
        };
        let mut known = positions.0.borrow_mut();
        let search = *known
            .loops
            .entry(std::ptr::from_ref(instruction))
            .or_insert_with(|| Search::of(self.plan, frame.block, frame.next - 1));
        let Some(search) = search else {
            return Ok(Searched::Runs);
        };
        let input = |at: usize| frame.slot(initial[at]).map(|slot| &slot.datum);
        let array = input(search.list)?;
        let (Value::Array(items), Some(row)) = (&*array.value, key(input(search.row)?)) else {
            return Ok(Searched::Runs);
        };
        if array.has_aliases()
            || items.is_empty()
            || *input(search.cursor)?.value != Value::Int(0)
            || *input(search.length)?.value != Value::Int(items.len() as i64)
        {
            return Ok(Searched::Runs);
        }
        // The first search of a list also pays for reading it.
        #[cfg(not(target_arch = "wasm32"))]
        self.varies();
        self.operand(&array.label)?;
        let list = known
            .lists
            .iter()
            .find(|(list, _)| Rc::ptr_eq(list, &array.value))
            .map(|(_, list)| list.clone());
        let list = match list {
            Some(list) => list,
            None => {
                let list = Rc::new(List::read(self, items)?);
                if known.lists.len() == MAX_LISTS {
                    known.lists.remove(0);
                }
                known.lists.push((array.value.clone(), list.clone()));
                list
            }
        };
        if !list.rows {
            // The loop runs, and costs what it costs, because of the element that
            // is not a row. A refusal for the fuel therefore has the label of the
            // elements up to there, also if the loop ends before them.
            if let Some((_, label)) = list.labels.last() {
                self.observe(label)?;
            }
            return Ok(Searched::Runs);
        }
        self.charge(u64::from(usize::BITS - items.len().leading_zeros()))?;
        let first = list.first.get(&row).copied();
        // The number of elements that the loop compares without a match.
        let read = match search.found {
            Outcome::Leaves => first.unwrap_or(items.len()),
            Outcome::Position { .. } => items.len(),
        };
        let Some(label) = list.label(read) else {
            return Ok(Searched::Runs);
        };
        for at in [search.length, search.cursor, search.row] {
            self.operand(&input(at)?.label)?;
        }
        self.operand(label)?;
        self.branch_on()?;
        let label = self.operation_label()?;
        self.observe(&label)?;
        let Outcome::Position { last } = search.found else {
            let mut inputs = self.branch_arguments(frame, initial, None)?;
            inputs[search.cursor] =
                Slot::immutable(Datum::new(Value::Int(read as i64), label.clone()));
            return Ok(Searched::Resumes(inputs));
        };
        // Nothing reads the answers.
        self.publish(
            frame,
            Some(Slot::immutable(Datum::new(Value::Undefined, label))),
        )?;
        frame.next += 1;
        let block = frame.block;
        let yes = self.operation(frame, &block.instructions[frame.next - 1], 0)?;
        self.publish(frame, yes)?;
        frame.next += 1;
        let position = if last {
            list.last.get(&row).copied()
        } else {
            first
        };
        let position = position.map_or(-1., |at| at as f64);
        let position = self.immutable_result(crate::runtime::numeric::number(position))?;
        self.publish(frame, position)?;
        Ok(Searched::Done)
    }
}
