//! Partial evaluation of a predicate under the assumption that every
//! parameter probe misses. A row whose execution can differ is a candidate.

use super::*;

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
            Self::Argument(i) => Some(args.get(*i)?.value.clone()),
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

#[derive(Clone, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum Scalar {
    Int(i64),
    Number(u64),
    Bool(bool),
    Enum(u32),
    Row(RowKey),
}

impl Scalar {
    pub(super) fn new(value: &Value) -> Option<Self> {
        Some(match value {
            Value::Number(n) => Self::Number(if f64::from_bits(n.bits()) == 0.0 {
                0
            } else {
                n.bits()
            }),
            Value::Int(n) => Self::Int(*n),
            Value::Bool(b) => Self::Bool(*b),
            Value::Enum(n) => Self::Enum(*n),
            Value::Reference(Reference::Row(key)) => Self::Row(key.clone()),
            _ => return None,
        })
    }
}

#[derive(Clone)]
enum Symbol<'a> {
    Input(Input),
    Row(RowKey),
    Field(&'a Value),
    Absent,
    Test(bool),
}

/// Equal traces execute the same operations with the same operand labels
/// and fixed-width costs on a miss. Values used only by a hit stay opaque.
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
}

impl<'a> Walk<'a, '_> {
    fn test(&self, value: &Symbol<'_>) -> Option<bool> {
        match value {
            Symbol::Test(b) | Symbol::Field(Value::Bool(b)) => Some(*b),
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
            Symbol::Row(key) | Symbol::Field(Value::Reference(Reference::Row(key))) => {
                Some(key.clone())
            }
            _ => None,
        }
    }

    fn read(&mut self, key: &RowKey) -> Option<Option<&'a crate::Row>> {
        if self.plan.relations.get(&key.relation)?.scope != Scope::PerSpace
            || self.world.omitted.contains_key(key)
            // The rows can still have one that this reader does not have. A row that
            // names it comes again when that changes.
            || self.world.gone.contains_key(key)
        {
            return None;
        }
        let row = if key == self.source.0 {
            Some(self.source.1)
        } else {
            self.miss.targets.push(key.clone());
            self.world.rows.get(key)
        };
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
                    Symbol::Field(v) if Scalar::new(v).is_none() => return None,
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
                    match stored.map(|v| &*v.value) {
                        None | Some(Value::Undefined) => Symbol::Absent,
                        Some(v) => Symbol::Field(v),
                    }
                }
                OptionalIsSome { value } => match get(*value)? {
                    Symbol::Absent => Symbol::Test(false),
                    Symbol::Field(v) => Symbol::Test(!matches!(v, Value::Undefined)),
                    Symbol::Row(_) => Symbol::Test(true),
                    _ => return None,
                },
                OptionalGet { value } => match get(*value)? {
                    Symbol::Field(Value::Some(inner)) => {
                        self.trace.branches.push(true);
                        self.trace.labels.push(Some(inner.label.clone()));
                        Symbol::Field(&inner.value)
                    }
                    Symbol::Row(key) => Symbol::Row(key.clone()),
                    Symbol::Field(v) if Scalar::new(v).is_some() => {
                        self.trace.branches.push(false);
                        Symbol::Field(v)
                    }
                    _ => return None,
                },
                Not { value } => Symbol::Test(!self.test(get(*value)?)?),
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
                    let (needle, field) = match (get(*left)?, get(*right)?) {
                        (Symbol::Input(i), Symbol::Field(v))
                        | (Symbol::Field(v), Symbol::Input(i)) => (i.clone(), *v),
                        _ => return None,
                    };
                    let scalar = Scalar::new(field)?;
                    if !matches!(
                        (&step.operation, &scalar),
                        (NumberCompare { .. }, Scalar::Number(_))
                            | (IntCompare { .. }, Scalar::Int(_))
                            | (BoolEq { .. }, Scalar::Bool(_))
                            | (EnumEq { .. }, Scalar::Enum(_))
                            | (RefEq { .. }, Scalar::Row(_))
                    ) {
                        return None;
                    }
                    if self.parameterized
                        && let Input::Literal(id) = needle
                    {
                        // A constant guard before a dynamic equality partitions
                        // the misses without making the entire guard a hit.
                        let super::Constant::Value { value, .. } =
                            &self.plan.constants[id.0 as usize]
                        else {
                            return None;
                        };
                        let equal = match (&scalar, value) {
                            (Scalar::Int(a), Literal::Int { value: b }) => a == b,
                            (Scalar::Number(a), Literal::Number { value: b }) => {
                                f64::from_bits(*a) == f64::from_bits(b.bits())
                            }
                            (Scalar::Bool(a), Literal::Bool { value: b }) => a == b,
                            (Scalar::Enum(a), Literal::Enum { tag: b }) => a == b,
                            _ => return None,
                        };
                        Symbol::Test(equal)
                    } else {
                        self.miss.keys.push((needle, scalar));
                        Symbol::Test(false)
                    }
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
    references: bool,
    scratch: &mut Scratch<'a>,
) -> Option<()> {
    scratch.miss.keys.clear();
    scratch.miss.targets.clear();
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
    };
    let args = &mut scratch.slots;
    args.clear();
    args.extend(
        (0..f.body.parameters.len().checked_sub(1)?).map(|i| Symbol::Input(Input::Argument(i))),
    );
    args.push(Symbol::Row(key.clone()));
    if !references {
        let mut fields = PlanTable::new();
        for field in e.plan().relations[&key.relation].fields.keys() {
            let value = data.fields.get(field)?;
            Scalar::new(&value.value)?;
            walk.trace.labels.push(Some(value.label.clone()));
            fields.insert(field.0, value.clone());
        }
        let record = Datum::new(Value::Record(fields), data.existence.clone());
        crate::eval::types::check(e.plan(), *f.body.parameters.last()?, &record).ok()?;
    }
    let result = walk.block(&f.body, args, true)?;
    if walk.test(&result)? {
        return None;
    }
    walk.miss.targets.dedup();
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
                    assert!(Scalar::new(&left) == Scalar::new(&right));
                }
            }
        }
    }
}
