//! The filters that an index key can answer.

use super::*;

/// A test that holds for one contiguous range of a column.
#[derive(Clone, Debug, PartialEq)]
pub struct Test {
    pub field: FieldId,
    pub value: Operand,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Operand {
    /// The value of `argument`, or of a member of the record that it holds.
    Argument {
        argument: QueryArgument,
        member: Option<u32>,
    },
    /// A negated zero literal shares the key of positive zero.
    NegatedZero,
    Flag(bool),
    Absent,
}

/// A conjunction of tests, and of conditions that are the same for all rows.
/// A row that passes the filter is in the range of the tests. The evaluator
/// runs the whole filter on the rows of that range.
#[derive(Clone, Debug, Default)]
pub struct Filter {
    /// In the order in which the filter runs them.
    pub tests: Vec<Test>,
    /// How many of `tests` run before the first condition. A row in the range
    /// reaches these also when a condition does not hold.
    pub unconditional: usize,
    pub conditional: bool,
}

const MAX_TESTS: usize = 4;
const MAX_DEPTH: usize = 12;

#[derive(Clone, PartialEq)]
enum Term {
    Row,
    Resolved,
    Column(FieldId),
    /// Whether an optional column has a value.
    Presence(FieldId),
    /// An optional column in a branch where it has a value, and that value.
    Present(FieldId),
    Content(FieldId),
    /// The same for all rows. The operand names it if a test can compare it.
    Fixed(Option<Operand>),
    /// One of the two comparisons that make an equality of texts.
    Order(u32, Box<[Term; 2]>),
    All(Vec<Step>),
    Never,
}

#[derive(Clone, PartialEq)]
enum Step {
    Condition,
    Test(Test),
}

impl Filter {
    /// Recognizes the filter that `function` computes. A step of another form
    /// refuses the whole filter, because behind a window it could discard a
    /// row after the index has stopped.
    pub(super) fn new(
        plan: &ExecutablePlan,
        relation: RelationId,
        function: FunctionId,
        arguments: &[QueryArgument],
    ) -> Option<Self> {
        let function = plan.functions.get(function.0 as usize)?;
        let body = &function.body;
        // A shared value is only calculated once a row reaches the projection.
        if body.parameters.len() != arguments.len() + 1
            || QueryArgument::shared_function(arguments).is_some()
        {
            return None;
        }
        let argument = |argument: &QueryArgument| {
            Term::Fixed(Some(Operand::Argument {
                argument: argument.clone(),
                member: None,
            }))
        };
        let mut parameters: Vec<_> = arguments.iter().map(argument).collect();
        parameters.push(Term::Row);
        let reader = Reader {
            plan,
            relation,
            def: plan.relations.get(&relation)?,
        };
        let steps = reader.steps(reader.block(body, parameters, 0)?)?;
        let mut filter = Self::default();
        for step in steps {
            filter.push(step);
        }
        // Even an unused field read can contribute a label. Every field
        // observed by the predicate must contribute to index visibility.
        let covered = function.effects.reads.fields.iter().all(|read| {
            read.relation == relation && filter.tests.iter().any(|t| t.field == read.field)
        });
        // A computed argument may inspect this list. It can be recognized
        // as a bound (the host must resolve it), never as a fixed condition.
        let fixed = !filter.conditional
            || arguments.iter().all(|argument| {
                matches!(
                    argument,
                    QueryArgument::Parameter { .. } | QueryArgument::Constant { .. }
                )
            });
        (covered && fixed && filter.valid()).then_some(filter)
    }

    /// Adds the steps of a filter that runs on the rows of this one.
    pub(super) fn and(mut self, next: Self) -> Option<Self> {
        if !self.conditional {
            self.unconditional += next.unconditional;
        }
        self.conditional |= next.conditional;
        self.tests.extend(next.tests);
        self.valid().then_some(self)
    }

    fn push(&mut self, step: Step) {
        match step {
            Step::Condition => self.conditional = true,
            Step::Test(test) => {
                self.unconditional += usize::from(!self.conditional);
                self.tests.push(test);
            }
        }
    }

    // An index has each column once.
    fn valid(&self) -> bool {
        let fields: std::collections::BTreeSet<_> = self.tests.iter().map(|t| t.field).collect();
        fields.len() == self.tests.len() && fields.len() <= MAX_TESTS
    }
}

struct Reader<'a> {
    plan: &'a ExecutablePlan,
    relation: RelationId,
    def: &'a RelationDef,
}

impl Reader<'_> {
    fn block(&self, block: &Block, parameters: Vec<Term>, depth: usize) -> Option<Term> {
        if depth > MAX_DEPTH || block.parameters.len() != parameters.len() {
            return None;
        }
        let mut terms = parameters;
        for instruction in &block.instructions {
            instruction.result?;
            let term = self.operation(&instruction.operation, &terms, depth)?;
            terms.push(term);
        }
        // A return in an arm exits the whole predicate. It cannot be
        // combined with any test following the branch.
        let value = match block.exit {
            Exit::Return { value: Some(value) } if depth == 0 => value,
            Exit::Yield { value: Some(value) } if depth != 0 => value,
            _ => return None,
        };
        terms.get(value.0 as usize).cloned()
    }

    fn operation(&self, operation: &Operation, terms: &[Term], depth: usize) -> Option<Term> {
        let term = |id: &ValueId| terms.get(id.0 as usize);
        let fixed = |id: &ValueId| matches!(term(id), Some(Term::Fixed(_)));
        let same = Some(Term::Fixed(None));
        match operation {
            Operation::Constant { constant } => Some(Term::Fixed(Some(Operand::Argument {
                argument: QueryArgument::Constant { id: *constant },
                member: None,
            }))),
            Operation::NumberNegate { value } => {
                let Term::Fixed(Some(Operand::Argument {
                    argument: QueryArgument::Constant { id },
                    member: None,
                })) = term(value)?
                else {
                    return None;
                };
                let Constant::Value {
                    value: Literal::Number { value },
                    ..
                } = self.plan.constants.get(id.0 as usize)?
                else {
                    return None;
                };
                (f64::from_bits(value.bits()) == 0.0)
                    .then_some(Term::Fixed(Some(Operand::NegatedZero)))
            }
            Operation::RowResolve { relation, row }
                if *relation == self.relation && *term(row)? == Term::Row =>
            {
                Some(Term::Resolved)
            }
            Operation::RowGet { row, field } if *term(row)? == Term::Resolved => {
                let field_def = self.def.fields.get(field)?;
                let ty = self.plan.types.get(field_def.ty.ty.0 as usize)?;
                (field_def.nested_path.is_none()
                    && field_def.ty.requires_integrity.is_none()
                    && kind::accepts(ty, kind::ORDERED | kind::PRINCIPAL))
                .then_some(Term::Column(*field))
            }
            Operation::RecordGet { record, field } => match term(record)? {
                Term::Fixed(Some(Operand::Argument {
                    argument,
                    member: None,
                })) => Some(Term::Fixed(Some(Operand::Argument {
                    argument: argument.clone(),
                    member: Some(*field),
                }))),
                Term::Fixed(_) => same,
                _ => None,
            },
            Operation::OptionalIsSome { value } => match term(value)? {
                Term::Column(field) if self.optional(*field) => Some(Term::Presence(*field)),
                Term::Fixed(_) => same,
                _ => None,
            },
            Operation::OptionalGet { value } => match term(value)? {
                Term::Present(field) => Some(Term::Content(*field)),
                _ => None,
            },
            Operation::Not { value } => match term(value)? {
                Term::Presence(field) => Some(test(*field, Operand::Absent)),
                Term::Column(field) if self.flag(*field) => {
                    Some(test(*field, Operand::Flag(false)))
                }
                Term::Fixed(_) => same,
                _ => None,
            },
            Operation::Library {
                op,
                arguments,
                regex: None,
            } if op.0 == BootstrapLibraryOp::StringLess as u32
                || op.0 == BootstrapLibraryOp::StringGreater as u32 =>
            {
                let [left, right] = arguments.as_slice() else {
                    return None;
                };
                if fixed(left) && fixed(right) {
                    return same;
                }
                let sides = [term(left)?.clone(), term(right)?.clone()];
                Some(Term::Order(op.0, sides.into()))
            }
            Operation::BoolEq { left, right } => match (term(left)?, term(right)?) {
                (Term::Order(less, sides), Term::Order(greater, others))
                    if *less == BootstrapLibraryOp::StringLess as u32
                        && *greater == BootstrapLibraryOp::StringGreater as u32
                        && sides == others =>
                {
                    self.equality(&sides[0], &sides[1])
                }
                (left, right) => self.equality(left, right),
            },
            Operation::IntCompare {
                op: Comparison::Equal,
                left,
                right,
            }
            | Operation::NumberCompare {
                op: Comparison::Equal,
                left,
                right,
            }
            | Operation::EnumEq { left, right } => self.equality(term(left)?, term(right)?),
            Operation::IntCompare { left, right, .. }
            | Operation::NumberCompare { left, right, .. }
                if fixed(left) && fixed(right) =>
            {
                same
            }
            Operation::SetNew { values } if values.iter().all(fixed) => same,
            Operation::SetHas { set, value } if fixed(set) && fixed(value) => same,
            Operation::If { condition, yes, no } => self.branch(*condition, yes, no, terms, depth),
            _ => None,
        }
    }

    fn branch(
        &self,
        condition: ValueId,
        yes: &Arm,
        no: &Arm,
        terms: &[Term],
        depth: usize,
    ) -> Option<Term> {
        let test = terms.get(condition.0 as usize)?.clone();
        let arm = |arm: &Arm, seen: &dyn Fn(ValueId, &Term) -> Term| {
            let parameters = arm
                .arguments
                .iter()
                .map(|id| terms.get(id.0 as usize).map(|term| seen(*id, term)))
                .collect::<Option<Vec<_>>>()?;
            self.block(&arm.body, parameters, depth + 1)
        };
        let yes = arm(yes, &|_, term| match (term, &test) {
            (Term::Column(field), Term::Presence(present)) if field == present => {
                Term::Present(*field)
            }
            _ => term.clone(),
        })?;
        // In this arm the condition itself is `false`.
        let no = arm(no, &|id, term| {
            let known = id == condition;
            if known { Term::Never } else { term.clone() }
        })?;
        let never = self.never(&no);
        if matches!(test, Term::Fixed(_))
            && matches!(yes, Term::Fixed(_))
            && (never || matches!(no, Term::Fixed(_)))
        {
            return Some(Term::Fixed(None));
        }
        if !never {
            return None;
        }
        let mut steps = match test {
            Term::Presence(field) => {
                // The test of the value answers whether there is one.
                let steps = self.steps(yes)?;
                let of_value = matches!(
                    steps.first(),
                    Some(Step::Test(Test { field: tested, value: Operand::Argument { .. } | Operand::NegatedZero }))
                        if *tested == field
                );
                return of_value.then_some(Term::All(steps));
            }
            test => self.steps(test)?,
        };
        steps.extend(self.steps(yes)?);
        (steps.iter().filter(|s| matches!(s, Step::Test(_))).count() <= MAX_TESTS)
            .then_some(Term::All(steps))
    }

    /// The steps of a value that decides whether a row stays.
    fn steps(&self, term: Term) -> Option<Vec<Step>> {
        match term {
            Term::All(steps) => Some(steps),
            Term::Fixed(_) => Some(vec![Step::Condition]),
            Term::Column(field) if self.flag(field) => {
                let value = Operand::Flag(true);
                Some(vec![Step::Test(Test { field, value })])
            }
            _ => None,
        }
    }

    fn equality(&self, left: &Term, right: &Term) -> Option<Term> {
        let (column, value) = match (left, right) {
            (Term::Fixed(_), Term::Fixed(_)) => return Some(Term::Fixed(None)),
            (Term::Fixed(Some(value)), column) | (column, Term::Fixed(Some(value))) => {
                (column, value)
            }
            _ => return None,
        };
        let field = match column {
            Term::Column(field) if !self.optional(*field) => *field,
            Term::Content(field) => *field,
            _ => return None,
        };
        Some(test(field, value.clone()))
    }

    fn never(&self, term: &Term) -> bool {
        let Term::Fixed(Some(Operand::Argument {
            argument: QueryArgument::Constant { id },
            member: None,
        })) = term
        else {
            return *term == Term::Never;
        };
        matches!(
            self.plan.constants.get(id.0 as usize),
            Some(Constant::Value {
                value: Literal::Bool { value: false },
                ..
            })
        )
    }

    fn optional(&self, field: FieldId) -> bool {
        self.def.fields[&field].ty.optional
    }

    fn flag(&self, field: FieldId) -> bool {
        let ty = &self.def.fields[&field].ty;
        !ty.optional && matches!(self.plan.types.get(ty.ty.0 as usize), Some(TypeDef::Bool))
    }
}

fn test(field: FieldId, value: Operand) -> Term {
    Term::All(vec![Step::Test(Test { field, value })])
}

/// Whether a function reads which rows a list has, and not only the row that it
/// is given.
pub(super) fn lists_rows(plan: &ExecutablePlan, function: FunctionId) -> Option<bool> {
    let mut functions = vec![function];
    let mut visited = std::collections::BTreeSet::new();
    while let Some(id) = functions.pop() {
        if !visited.insert(id) {
            continue;
        }
        let function = plan.functions.get(id.0 as usize)?;
        functions.extend(function.calls.iter().copied());
        let mut blocks = vec![&function.body];
        while let Some(block) = blocks.pop() {
            for instruction in &block.instructions {
                if matches!(
                    instruction.operation,
                    Operation::RowScan { .. }
                        | Operation::RowProbe { .. }
                        | Operation::RowSeek { .. }
                ) {
                    return Some(true);
                }
                instruction.operation.push_blocks(&mut blocks);
            }
        }
    }
    Some(false)
}
