//! Partial evaluation of a predicate under the assumption that every
//! parameter probe misses. A row whose execution can differ is a candidate.

use super::*;
use commonfabric_core_oplib::profile::BootstrapLibraryOp;
use std::hash::{Hash, Hasher};

const LESS: LibraryOpId = LibraryOpId(BootstrapLibraryOp::StringLess as u32);
const GREATER: LibraryOpId = LibraryOpId(BootstrapLibraryOp::StringGreater as u32);

/// An equality operand independent of the scanned row.
#[derive(Clone, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum Input {
    Argument(usize),
    Literal(ConstantId),
    Arithmetic(usize, Rc<(Input, Input)>),
}

impl Input {
    /// Uses the machine's numeric semantics for the probe. Representative
    /// execution charges the original instructions and observes their labels.
    pub(super) fn value(
        &self,
        e: &Evaluator<'_>,
        function: FunctionId,
        args: &[Datum],
        labels: &LabelDictionary,
    ) -> Option<Rc<Value>> {
        match self {
            Self::Argument(i) => {
                let value = &args.get(*i)?.value;
                Some(match &**value {
                    Value::Some(inner) => inner.value.clone(),
                    _ => value.clone(),
                })
            }
            Self::Literal(id) => Some(e.constant(*id, labels).ok()?.value),
            Self::Arithmetic(pc, operands) => {
                let op = match &e.plan().functions[function.0 as usize].body.instructions[*pc]
                    .operation
                {
                    Operation::NumberArithmetic { op, .. }
                    | Operation::IntArithmetic { op, .. } => op,
                    _ => return None,
                };
                let left = operands.0.value(e, function, args, labels)?;
                let right = operands.1.value(e, function, args, labels)?;
                crate::runtime::numeric::arithmetic(op, &left, &right, &mut Fuel::new(u64::MAX))
                    .ok()
                    .map(Rc::new)
            }
        }
    }
}

#[derive(Eq, PartialEq)]
pub(super) enum Scalar {
    Int(i64),
    Number(u64),
    Bool(bool),
    Enum(u32),
    Row(RowKey),
    Text(Shared),
    Principal(Shared),
}

/// The text of a row's value or of an argument, compared by its content.
pub(super) struct Shared(Rc<Value>);

impl Shared {
    fn text(&self) -> &Text {
        let (Value::Text(text) | Value::Principal(text)) = &*self.0 else {
            unreachable!("only a text or a principal is shared");
        };
        text
    }
}

impl Eq for Shared {}

impl PartialEq for Shared {
    fn eq(&self, other: &Self) -> bool {
        self.text() == other.text()
    }
}

/// Equal values have equal hashes. Those of different kinds can share one.
impl Hash for Scalar {
    fn hash<H: Hasher>(&self, state: &mut H) {
        match self {
            Self::Int(n) => n.hash(state),
            Self::Number(n) => n.hash(state),
            Self::Bool(b) => b.hash(state),
            Self::Enum(n) => n.hash(state),
            Self::Row(key) => hash_row(key, state),
            Self::Text(text) | Self::Principal(text) => text.text().index_key().hash(state),
        }
    }
}

/// A row that a predicate reads through a reference, as a key of postings.
#[derive(Clone, Copy)]
pub(super) struct Target<'a>(pub &'a RowKey);

impl Hash for Target<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        hash_row(self.0, state);
    }
}

fn hash_row(key: &RowKey, state: &mut impl Hasher) {
    key.relation.0.hash(state);
    key.id.hash(state);
}

impl Scalar {
    pub(super) fn new(value: &Rc<Value>) -> Option<Self> {
        Some(match &**value {
            Value::Number(n) => Self::Number(if f64::from_bits(n.bits()) == 0.0 {
                0
            } else {
                n.bits()
            }),
            Value::Int(n) => Self::Int(*n),
            Value::Bool(b) => Self::Bool(*b),
            Value::Enum(n) => Self::Enum(*n),
            Value::Reference(Reference::Row(key)) => Self::Row(key.clone()),
            Value::Text(_) => Self::Text(Shared(value.clone())),
            Value::Principal(_) => Self::Principal(Shared(value.clone())),
            _ => return None,
        })
    }

    /// The bytes that one inspection of the value charges for.
    fn width(&self) -> usize {
        match self {
            Self::Text(text) | Self::Principal(text) => text.text().index_key().len(),
            _ => 0,
        }
    }
}

/// Which optional arguments of a call are absent.
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct Absent {
    known: u32,
    absent: u32,
}

impl Absent {
    /// Reads the parameters alone. The value of a computed argument is not
    /// known before the call.
    pub(super) fn new(arguments: &[QueryArgument], params: &Params<'_>) -> Self {
        let mut result = Self {
            known: 0,
            absent: 0,
        };
        for (i, argument) in arguments.iter().enumerate().take(32) {
            if let QueryArgument::Parameter { id } = argument
                && let Some((_, value)) = params.get(id)
            {
                result.known |= 1 << i;
                result.absent |= u32::from(*value.value == Value::Undefined) << i;
            }
        }
        result
    }

    fn get(self, argument: usize) -> Option<bool> {
        let bit = 1_u32.checked_shl(argument.try_into().ok()?)?;
        (self.known & bit != 0).then_some(self.absent & bit != 0)
    }
}

#[derive(Clone)]
enum Symbol<'a> {
    Input(Input),
    Row(RowKey),
    Field(&'a Rc<Value>),
    Absent,
    Test(bool),
    /// Whether the first text is less than the second, or greater.
    Order(LibraryOpId, Rc<(Symbol<'a>, Symbol<'a>)>),
    /// A set with one member.
    Set(Rc<Symbol<'a>>),
}

/// Equal traces execute the same operations with the same operand labels on a
/// miss, and at the same cost apart from the width of the compared texts.
/// Values used only by a hit stay opaque.
#[derive(Default, Eq, PartialEq)]
pub(super) struct Trace {
    labels: Vec<Option<TimedLabel>>,
    branches: Vec<bool>,
    relations: Vec<RelationId>,
    sources: Vec<(RowKey, FieldId)>,
}

impl Trace {
    pub(super) fn heap_bytes(&self) -> usize {
        self.labels.capacity() * size_of::<Option<TimedLabel>>()
            + self.branches.capacity() * size_of::<bool>()
            + self.relations.capacity() * size_of::<RelationId>()
            + self.sources.capacity() * size_of::<(RowKey, FieldId)>()
    }

    /// Rechecks the current viewer before probing. Identity-dependent
    /// representation evidence needs the per-row machine's witness table.
    pub(super) fn check(&self, e: &Evaluator<'_>, labels: &mut LabelDictionary) -> Option<()> {
        for label in self.labels.iter().flatten() {
            if !labels.can_access_id(e.session.clearance(), label).ok()?
                || labels.resolve(label).ok()?.integrity().iter().any(|a| {
                    matches!(
                        a,
                        commonfabric_core_kernel::IntegrityAtom::RepresentsPrincipal { .. }
                    )
                })
            {
                return None;
            }
        }
        Some(())
    }
}

#[derive(Default)]
pub(super) struct Miss {
    pub keys: Vec<(Input, Scalar)>,
    pub targets: Vec<RowKey>,
    /// The predicate holds although every probe misses, or its outcome is not
    /// known here. Such a row is always tested.
    pub kept: bool,
    /// The outcome is not known because of an operation outside every branch.
    /// Every row runs that operation, so the filter gets no index, even if
    /// only this row's value is out of its reach.
    pub hopeless: bool,
    /// What the predicate charges for the length of the row's texts.
    pub width: u32,
}

/// Reuse temporary buffers across a scan. Only distinct traces, keys and
/// reverse dependencies survive classification.
#[derive(Default)]
pub(super) struct Scratch<'a> {
    slots: Vec<Symbol<'a>>,
    locals: Vec<Option<Symbol<'a>>>,
    pub miss: Miss,
    pub trace: Trace,
}

struct Walk<'a, 'k> {
    plan: &'a ExecutablePlan,
    world: &'a crate::World,
    source: (&'k RowKey, &'a crate::Row),
    locals: &'k mut [Option<Symbol<'a>>],
    miss: &'k mut Miss,
    trace: &'k mut Trace,
    arithmetic: usize,
    parameterized: bool,
    absent: Absent,
}

impl<'a> Walk<'a, '_> {
    fn test(&self, value: &Symbol<'_>) -> Option<bool> {
        match value {
            Symbol::Test(b) => Some(*b),
            Symbol::Field(value) => match &***value {
                Value::Bool(b) => Some(*b),
                _ => None,
            },
            Symbol::Input(Input::Literal(id)) => match &self.plan.constants[id.0 as usize] {
                Constant::Value {
                    value: Literal::Bool { value },
                    ..
                } => Some(*value),
                _ => None,
            },
            _ => None,
        }
    }

    fn row(value: &Symbol<'_>) -> Option<RowKey> {
        match value {
            Symbol::Row(key) => Some(key.clone()),
            Symbol::Field(value) => match &***value {
                Value::Reference(Reference::Row(key)) => Some(key.clone()),
                _ => None,
            },
            _ => None,
        }
    }

    /// Charges for the length of a value that belongs to the row.
    fn inspect(&mut self, value: &Symbol<'_>) -> Option<()> {
        match value {
            Symbol::Field(value) => self.charge(Scalar::new(value)?.width()),
            _ => Some(()),
        }
    }

    /// Adds what a miss charges for the length of a row's text. A longer text
    /// could bring one call near its bound on allocated bytes.
    fn charge(&mut self, width: usize) -> Option<()> {
        const MAX_WIDTH: usize = 262_144;
        let width = self.miss.width as usize + width;
        self.miss.width = u32::try_from(width).ok().filter(|_| width <= MAX_WIDTH)?;
        Some(())
    }

    /// The two texts of an equality, which holds if neither text is less than
    /// the other.
    fn texts<'s>(
        less: &'s Symbol<'a>,
        greater: &'s Symbol<'a>,
    ) -> Option<(&'s Symbol<'a>, &'s Symbol<'a>)> {
        let (Symbol::Order(less, a), Symbol::Order(greater, b)) = (less, greater) else {
            return None;
        };
        let same = |a: &Symbol<'_>, b: &Symbol<'_>| match (a, b) {
            (Symbol::Field(a), Symbol::Field(b)) => Rc::ptr_eq(a, b),
            (Symbol::Input(a), Symbol::Input(b)) => a == b,
            _ => false,
        };
        (less != greater && same(&a.0, &b.0) && same(&a.1, &b.1)).then_some((&a.0, &a.1))
    }

    /// The operand that every row shares and the one that belongs to the row.
    fn sides(pair: (&Symbol<'_>, &Symbol<'_>)) -> Option<(Input, Scalar)> {
        match pair {
            (Symbol::Input(needle), Symbol::Field(field))
            | (Symbol::Field(field), Symbol::Input(needle)) => {
                Some((needle.clone(), Scalar::new(field)?))
            }
            _ => None,
        }
    }

    /// The outcome of an equality if the probe misses. An equality with a
    /// literal is decided here where another equality has a parameter, so
    /// that a constant guard partitions the misses without making every row
    /// that passes it a candidate.
    fn equality(&mut self, needle: Input, field: Scalar) -> Option<Symbol<'a>> {
        if self.parameterized
            && let Input::Literal(id) = needle
        {
            let Constant::Value { value, .. } = &self.plan.constants[id.0 as usize] else {
                return None;
            };
            let equal = match (&field, value) {
                (Scalar::Int(a), Literal::Int { value: b }) => a == b,
                // Sets and equalities treat NaN in different ways.
                (Scalar::Number(a), Literal::Number { value: b })
                    if !f64::from_bits(*a).is_nan() =>
                {
                    f64::from_bits(*a) == f64::from_bits(b.bits())
                }
                (Scalar::Bool(a), Literal::Bool { value: b }) => a == b,
                (Scalar::Enum(a), Literal::Enum { tag: b }) => a == b,
                (Scalar::Text(a), Literal::String { value: b }) => a.text() == b,
                _ => return None,
            };
            return Some(Symbol::Test(equal));
        }
        self.miss.keys.push((needle, field));
        Some(Symbol::Test(false))
    }

    fn read(&mut self, key: &RowKey) -> Option<Option<&'a crate::Row>> {
        if self.plan.relations.get(&key.relation)?.scope != Scope::PerSpace
            || self.world.omitted.contains_key(key)
        {
            return None;
        }
        let row = if key == self.source.0 {
            Some(self.source.1)
        } else {
            self.miss.targets.push(key.clone());
            self.world.target(key)
        };
        if row.is_none() && self.world.partial && !self.world.tombstones.contains_key(key) {
            return None;
        }
        self.trace.relations.push(key.relation);
        self.trace.labels.push(row.map(|r| r.existence.clone()));
        self.trace
            .labels
            .push(self.world.tombstones.get(key).cloned());
        Some(row)
    }

    fn arm(&mut self, arm: &Arm, slots: &[Symbol<'a>]) -> Option<Symbol<'a>> {
        let mut args = arm
            .arguments
            .iter()
            .map(|v| slots.get(v.0 as usize).cloned())
            .collect::<Option<_>>()?;
        self.block(&arm.body, &mut args, false)
    }

    fn block(
        &mut self,
        block: &Block,
        slots: &mut Vec<Symbol<'a>>,
        root: bool,
    ) -> Option<Symbol<'a>> {
        use Operation::*;
        for (pc, step) in block.instructions.iter().enumerate() {
            if root {
                self.miss.hopeless = !matches!(step.operation, If { .. } | Block { .. });
            }
            let get = |v: ValueId| slots.get(v.0 as usize);
            let result = match &step.operation {
                Constant { constant } => Symbol::Input(Input::Literal(*constant)),
                IntArithmetic { left, right, .. } | NumberArithmetic { left, right, .. }
                    if root =>
                {
                    let (Symbol::Input(a), Symbol::Input(b)) = (get(*left)?, get(*right)?) else {
                        return None;
                    };
                    // Bound expansion when the expression shares subtrees.
                    self.arithmetic += 1;
                    if self.arithmetic > 8 {
                        return None;
                    }
                    Symbol::Input(Input::Arithmetic(pc, Rc::new((a.clone(), b.clone()))))
                }
                LocalGet { local } => self.locals.get(local.0 as usize)?.clone()?,
                LocalSet { local, value } if step.result.is_none() => {
                    *self.locals.get_mut(local.0 as usize)? = Some(get(*value)?.clone());
                    continue;
                }
                Copy { value } => match get(*value)? {
                    // A copied set inspects its member again on the first lookup.
                    Symbol::Set(_) => return None,
                    // A copy of a text costs its length once more.
                    Symbol::Field(v) if Scalar::new(v).is_none_or(|v| v.width() != 0) => {
                        return None;
                    }
                    v => v.clone(),
                },
                RowResolve { row, relation } => {
                    let key = Self::row(get(*row)?)?;
                    if *relation != key.relation {
                        return None;
                    }
                    if self.read(&key)?.is_some() {
                        Symbol::Row(key)
                    } else if matches!(
                        self.plan.types[step.result?.0 as usize],
                        TypeDef::Optional { .. }
                    ) {
                        Symbol::Absent
                    } else {
                        return None;
                    }
                }
                RowGet {
                    row,
                    field: FieldId(field),
                }
                | RecordGet { record: row, field } => {
                    let key = Self::row(get(*row)?)?;
                    let data = self.read(&key)??;
                    let stored = data.fields.get(&FieldId(*field));
                    if let Some(address) = self.world.positions.get(&(key, FieldId(*field))) {
                        self.trace.sources.push(address.clone());
                        let source = self.read(&address.0)??.fields.get(&address.1)?;
                        self.trace.labels.push(Some(source.label.clone()));
                    }
                    self.trace.labels.push(stored.map(|v| v.label.clone()));
                    match stored.map(|v| &v.value) {
                        Some(v) if **v != Value::Undefined => Symbol::Field(v),
                        _ => Symbol::Absent,
                    }
                }
                OptionalIsSome { value } => match get(*value)? {
                    Symbol::Absent => Symbol::Test(false),
                    Symbol::Field(v) => Symbol::Test(***v != Value::Undefined),
                    Symbol::Row(_) => Symbol::Test(true),
                    Symbol::Input(Input::Argument(i)) => Symbol::Test(!self.absent.get(*i)?),
                    _ => return None,
                },
                OptionalGet { value } => match get(*value)? {
                    Symbol::Row(key) => Symbol::Row(key.clone()),
                    Symbol::Field(v) => {
                        if let Value::Some(inner) = &***v {
                            self.trace.branches.push(true);
                            self.trace.labels.push(Some(inner.label.clone()));
                            Symbol::Field(&inner.value)
                        } else {
                            Scalar::new(v)?;
                            self.trace.branches.push(false);
                            Symbol::Field(v)
                        }
                    }
                    Symbol::Input(Input::Argument(i)) if !self.absent.get(*i)? => {
                        Symbol::Input(Input::Argument(*i))
                    }
                    _ => return None,
                },
                Not { value } => Symbol::Test(!self.test(get(*value)?)?),
                Library {
                    op,
                    arguments,
                    regex: None,
                } if [LESS, GREATER].contains(op) => {
                    let [left, right] = arguments.as_slice() else {
                        return None;
                    };
                    let operands = Rc::new((get(*left)?.clone(), get(*right)?.clone()));
                    for side in [&operands.0, &operands.1] {
                        if let Symbol::Field(value) = side {
                            // The argument costs its length. The comparison
                            // costs it again, and at least one.
                            let width = Scalar::new(value)?.width();
                            self.charge(width + width.max(1))?;
                        }
                    }
                    Symbol::Order(*op, operands)
                }
                SetNew { values } => {
                    let [value] = values.as_slice() else {
                        return None;
                    };
                    let value = get(*value)?.clone();
                    self.inspect(&value)?;
                    Symbol::Set(Rc::new(value))
                }
                SetHas { set, value } => {
                    let Symbol::Set(member) = get(*set)? else {
                        return None;
                    };
                    // The set has inspected its member already.
                    let (member, value) = (member.clone(), get(*value)?);
                    self.inspect(value)?;
                    let (needle, field) = Self::sides((&member, value))?;
                    self.equality(needle, field)?
                }
                NumberCompare {
                    op: Comparison::Equal,
                    left,
                    right,
                }
                | IntCompare {
                    op: Comparison::Equal,
                    left,
                    right,
                }
                | BoolEq { left, right }
                | EnumEq { left, right }
                | RefEq { left, right } => {
                    let (left, right) = (get(*left)?, get(*right)?);
                    let texts = Self::texts(left, right);
                    let (needle, field) = Self::sides(texts.unwrap_or((left, right)))?;
                    if texts.is_none()
                        && !matches!(
                            (&step.operation, &field),
                            (NumberCompare { .. }, Scalar::Number(_))
                                | (IntCompare { .. }, Scalar::Int(_))
                                | (BoolEq { .. }, Scalar::Bool(_))
                                | (EnumEq { .. }, Scalar::Enum(_))
                                | (RefEq { .. }, Scalar::Row(_))
                        )
                    {
                        return None;
                    }
                    self.equality(needle, field)?
                }
                If { condition, yes, no } => {
                    let take = self.test(get(*condition)?)?;
                    self.trace.branches.push(take);
                    self.arm(if take { yes } else { no }, slots)?
                }
                Block { arm } => self.arm(arm, slots)?,
                _ => return None,
            };
            if step.result.is_some() {
                slots.push(result);
            }
        }
        match (&block.exit, root) {
            (Exit::Return { value: Some(v) }, true) | (Exit::Yield { value: Some(v) }, false) => {
                slots.get(v.0 as usize).cloned()
            }
            _ => None,
        }
    }
}

pub(super) fn classify<'a>(
    e: &'a Evaluator<'_>,
    f: &Function,
    key: &RowKey,
    data: &'a crate::Row,
    site: Site,
    scratch: &mut Scratch<'a>,
) -> Option<()> {
    scratch.miss.keys.clear();
    scratch.miss.targets.clear();
    scratch.miss.width = 0;
    let trace = &mut scratch.trace;
    trace.labels.clear();
    trace.relations.clear();
    trace.sources.clear();
    trace.branches.clear();
    scratch.locals.clear();
    scratch.locals.resize(f.locals.len(), None);
    let mut walk = Walk {
        trace,
        plan: e.plan(),
        world: e.world,
        source: (key, data),
        locals: &mut scratch.locals,
        miss: &mut scratch.miss,
        arithmetic: 0,
        parameterized: f.body.parameters.len() > 1,
        absent: site.absent,
    };
    let args = &mut scratch.slots;
    args.clear();
    args.extend(
        (0..f.body.parameters.len().checked_sub(1)?).map(|i| Symbol::Input(Input::Argument(i))),
    );
    args.push(Symbol::Row(key.clone()));
    if !site.references {
        let mut fields = PlanTable::new();
        for field in e.plan().relations[&key.relation].fields.keys() {
            let value = data.fields.get(field)?;
            if Scalar::new(&value.value)?.width() != 0 {
                return None;
            }
            walk.trace.labels.push(Some(value.label.clone()));
            fields.insert(field.0, value.clone());
        }
        let record = Datum::new(Value::Record(fields), data.existence.clone());
        crate::eval::types::check(e.plan(), *f.body.parameters.last()?, &record).ok()?;
    }
    let result = walk.block(&f.body, args, true);
    let kept = result.and_then(|result| walk.test(&result));
    walk.miss.hopeless &= kept.is_none();
    walk.miss.kept = kept.unwrap_or(true);
    walk.miss.targets.dedup();
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_one_row_can_reuse_its_class_without_displacing_another_row() {
        let world = crate::World::default();
        let mut index = Index::new(&world, super::super::tests::order(&world, 2));
        let miss = Miss::default();
        for i in 0..2 {
            index.record(i, &miss, &mut Trace::default(), true).unwrap();
        }
        for n in 1..=2 * CLASSES {
            index.retire(&[1]);
            let mut trace = Trace {
                branches: vec![true; n],
                ..Default::default()
            };
            index.record(1, &miss, &mut trace, true).unwrap();
            assert_ne!(index.class[1], TESTED);
            assert_ne!(index.class[0], index.class[1]);
            assert!(
                index.classes[usize::from(index.class[0])]
                    .branches
                    .is_empty()
            );
        }
    }

    #[test]
    fn number_probes_cover_every_machine_equality_including_signed_zero() {
        let values = [f64::NAN, f64::INFINITY, -0., 0., f64::MIN_POSITIVE, -2.];
        for a in values {
            for b in values {
                let left = Value::Number(Number::new(a));
                let right = Value::Number(Number::new(b));
                let equal = crate::runtime::numeric::comparison(
                    &Comparison::Equal,
                    &left,
                    &right,
                    &mut Fuel::new(100),
                )
                .unwrap();
                if equal == Value::Bool(true) {
                    assert!(Scalar::new(&Rc::new(left)) == Scalar::new(&Rc::new(right.clone())));
                }
            }
        }
    }
}
