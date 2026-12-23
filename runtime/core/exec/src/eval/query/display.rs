//! Isolates unreadable inputs before a display projection runs.
//! Reading them in the function would put their labels on its fuel observation
//! and refuse even the independent children of a link.

use super::*;

impl Evaluator<'_> {
    /// Only the display path may omit a destination. Ordinary reads, queries
    /// called by handlers and queries selecting rows retain their full checks.
    pub fn read_display(
        &self,
        view: ViewId,
        display: &Clearance,
        args: &[Datum],
        labels: &mut LabelDictionary,
        budget: u64,
        counts: &mut EvalCounters,
    ) -> Result<QueryOutput, Refusal> {
        let query = self.plan.views.get(&view).ok_or(Refusal::Missing)?.query;
        evaluate(
            &Evaluator {
                slice_view: Some(query),
                ..self.as_view()
            },
            (query, args, Some((view, display))),
            labels.public(),
            labels,
            budget,
            counts,
            None,
        )
    }
}

#[derive(Default)]
pub(super) struct Mask {
    pub reads: Option<Rc<crate::runtime::DisplayReads>>,
    pub scans: Vec<usize>,
    pub fields: Vec<u32>,
}

impl Read<'_, '_> {
    // Omit a scan or replace a parameter only if
    // all its uses end at display destinations in one fixed record. Neither
    // the number nor the order of records may depend on an omitted input.
    pub(super) fn mask_display(
        &mut self,
        view: ViewId,
        display: &Clearance,
        query: &QueryDef,
        params: &mut [(ParameterId, (&Parameter, Datum))],
    ) -> Result<Mask, Refusal> {
        let plan = self.evaluator.plan();
        let holes = plan
            .templates
            .values()
            .filter(|t| t.view == view)
            .flat_map(|t| t.holes.values())
            .filter(|h| {
                matches!(
                    h.sink,
                    SinkClass::InsideLink | SinkClass::OutsideLink | SinkClass::Title
                )
            })
            .map(|h| h.field.0)
            .collect::<std::collections::BTreeSet<_>>();
        let mut mask = Mask::default();
        let end = query.output.node.0 as usize;
        if holes.is_empty() {
            return Ok(mask);
        }
        if let Operator::Map {
            function,
            sub_key: None,
            ..
        }
        | Operator::Project {
            function,
            filter: false,
            ..
        } = query.nodes[end].operator
        {
            let body = &plan.functions[function.0 as usize].body;
            self.charge(body.instructions.len())?;
            // Shared values keep their normal checks, and so must meet the
            // same restrictions as the function that uses them.
            if let Operator::Project { arguments, .. } = &query.nodes[end].operator
                && let Some(shared) = QueryArgument::shared_function(arguments)
            {
                let body = &plan.functions[shared.0 as usize].body;
                self.charge(body.instructions.len())?;
                if display_reads(body, &Default::default()).is_none() {
                    return Ok(mask);
                }
            }
            mask.reads = display_reads(body, &holes).map(|slots| {
                Rc::new(crate::runtime::DisplayReads {
                    slots,
                    display: display.clone(),
                })
            });
            return Ok(mask);
        }
        if !query.nodes[..end]
            .iter()
            .all(|n| matches!(n.operator, Operator::Scan { .. }))
        {
            return Ok(mask);
        }
        let (sources, arguments, function) = match &query.nodes[end].operator {
            Operator::ApplyWithArguments {
                sources,
                arguments,
                function,
                ..
            } => (sources, arguments.as_slice(), function),
            Operator::Apply { sources, function } => (sources, &[][..], function),
            _ => return Ok(mask),
        };
        let clearance = self.evaluator.session.clearance();
        let mut hidden = Vec::new();
        for source in sources {
            let index = source.node.0 as usize;
            let Operator::Scan { relation } = query.nodes[index].operator else {
                return Err(Refusal::InvalidInput);
            };
            let label = cfc::membership(self.evaluator.world, relation, self.labels)?;
            let denied = !self
                .labels
                .can_access_id(clearance, &label)
                .map_err(|_| Refusal::Refused)?
                || !self
                    .labels
                    .can_access_id(display, &label)
                    .map_err(|_| Refusal::Refused)?;
            if denied {
                mask.scans.push(index);
            }
            hidden.push(denied);
        }
        let mut denied = std::collections::BTreeSet::new();
        for (id, (param, datum)) in params {
            if !cfc::readable(datum, clearance, self.labels).map_err(|_| Refusal::Refused)?
                || !cfc::readable(datum, display, self.labels).map_err(|_| Refusal::Refused)?
            {
                denied.insert(*id);
                // These placeholders stay within the function. The checked
                // projection erases every affected field before windowing.
                *datum = Datum::new(
                    match plan.types[param.ty.0 as usize] {
                        TypeDef::String => Value::Text("".into()),
                        TypeDef::Number => Value::Number(Number::new(0.0)),
                        TypeDef::Bool => Value::Bool(false),
                        TypeDef::Optional { .. } => Value::Undefined,
                        TypeDef::Reference {
                            kind: RefKind::Instance { .. },
                        } => Value::Reference(Reference::Handle(Id::from_bytes([0; 32]))),
                        TypeDef::Reference {
                            kind: RefKind::RowRef { row_type },
                        } => {
                            let (&relation, _) = plan
                                .relations
                                .iter()
                                .find(|(_, def)| def.row_type == row_type)
                                .ok_or(Refusal::InvalidInput)?;
                            Value::Reference(Reference::Row(RowKey {
                                relation,
                                id: Id::from_bytes([0; 32]),
                            }))
                        }
                        _ => return Err(Refusal::Refused),
                    },
                    self.labels.public(),
                );
            }
        }
        if denied.is_empty() && mask.scans.is_empty() {
            return Ok(mask);
        }
        for arg in arguments {
            hidden.push(match arg {
                QueryArgument::Parameter { id } => denied.contains(id),
                QueryArgument::Constant { .. } => false,
                _ => return Err(Refusal::Refused),
            });
        }
        let body = &plan.functions[function.0 as usize].body;
        self.charge(body.instructions.len())?;
        mask.fields = masked_fields(body, hidden)?;
        if mask.fields.iter().any(|id| !holes.contains(id)) {
            return Err(Refusal::Refused);
        }
        Ok(mask)
    }
}

// Follow only pure scalar expressions into the final single-record literal.
// An unsupported instruction or another result shape fails closed.
fn masked_fields(body: &Block, mut hidden: Vec<bool>) -> Result<Vec<u32>, Refusal> {
    use Operation::*;
    if hidden.len() != body.parameters.len() {
        return Err(Refusal::InvalidInput);
    }
    let [prefix @ .., record, array] = body.instructions.as_slice() else {
        return Err(Refusal::Refused);
    };
    for instr in prefix {
        let denied = |id: &ValueId| hidden.get(id.0 as usize).copied().unwrap_or(true);
        let affected = match &instr.operation {
            Constant { .. } | OptionalNone | Null => false,
            Library { arguments, .. } => arguments.iter().any(denied),
            If { condition, yes, no } => {
                denied(condition) || yes.arguments.iter().chain(&no.arguments).any(denied)
            }
            NumberCompare { left, right, .. }
            | NumberArithmetic { left, right, .. }
            | ArrayGet {
                array: left,
                index: right,
                ..
            } => denied(left) || denied(right),
            OptionalSome { value }
            | OptionalGet { value }
            | OptionalIsSome { value }
            | Convert { value, .. }
            | ArrayLen { array: value }
            | Not { value } => denied(value),
            _ => return Err(Refusal::Refused),
        };
        if instr.result.is_none() {
            return Err(Refusal::Refused);
        }
        hidden.push(affected);
    }
    if let RecordNew { fields } = &record.operation
        && let ArrayNew { elements } = &array.operation
        && elements.as_slice() == [ValueId(hidden.len() as u32)]
        && matches!(body.exit, Exit::Return { value: Some(v) } if v.0 as usize == hidden.len()+1)
    {
        return Ok(fields
            .iter()
            .filter(|e| hidden[e.value.0 as usize])
            .map(|e| e.field)
            .collect());
    }
    Err(Refusal::Refused)
}

// Only terminal RowGet instructions feeding the returned record directly may
// omit a read. A second use in any computation keeps the normal read checks.
fn display_reads(body: &Block, holes: &std::collections::BTreeSet<u32>) -> Option<Vec<bool>> {
    use Operation::*;
    let (record, prefix) = body.instructions.split_last()?;
    let RecordNew { fields } = &record.operation else {
        return None;
    };
    let base = body.parameters.len();
    if !matches!(body.exit, Exit::Return{value:Some(id)} if id.0 as usize == base + prefix.len()) {
        return None;
    }
    let mut omit = vec![false; base + prefix.len()];
    for entry in fields {
        omit[entry.value.0 as usize] = holes.contains(&entry.field);
    }
    for entry in fields {
        if !holes.contains(&entry.field) {
            omit[entry.value.0 as usize] = false;
        }
    }
    for instruction in prefix {
        instruction.result?;
        let mut used = |v: &ValueId| omit[v.0 as usize] = false;
        match &instruction.operation {
            RowGet { row, .. } | RowResolve { row, .. } => used(row),
            Constant { .. } | OptionalNone | Null => {}
            Library { arguments, .. } => arguments.iter().for_each(used),
            OptionalSome { value }
            | OptionalGet { value }
            | OptionalIsSome { value }
            | Convert { value, .. }
            | Not { value } => used(value),
            NumberCompare { left, right, .. } | NumberArithmetic { left, right, .. } => {
                used(left);
                used(right);
            }
            _ => return None,
        }
    }
    Some(omit)
}
