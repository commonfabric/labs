//! Classifies text inputs copied verbatim by the browser core's views::overlay.
//! This runs at build time. Unknown uses require a server refresh.

use commonfabric_core_compiler::PlanLock;
use commonfabric_core_ir::plan::*;
use commonfabric_core_verify::VerifiedPlan;
use std::collections::BTreeSet;

/// A copied draft can occur in the displayed value and in nested event records.
/// Reject any use in a computation, including a branch or loop argument.
fn copies(body: &Block, input: ValueId) -> bool {
    use Operation::*;
    let mut copied = BTreeSet::from([input]);
    for (index, step) in body.instructions.iter().enumerate() {
        // overlay indexes results by instruction position.
        if step.result.is_none() {
            return false;
        }
        let reads = |v: &ValueId| copied.contains(v);
        let copy = match &step.operation {
            RecordNew { fields } => fields.iter().any(|f| reads(&f.value)),
            ArrayNew { elements } => elements.iter().any(reads),
            Constant { .. } | OptionalNone => false,
            ArrayLen { array } if !reads(array) => false,
            ArraySlice { array, start, end }
                if !reads(array) && !reads(start) && !end.as_ref().is_some_and(reads) =>
            {
                false
            }
            ArraySort {
                array, captures, ..
            } if !reads(array) && !captures.iter().any(reads) => false,
            Loop { initial, .. } if !initial.iter().any(reads) => false,
            RowResolve { row, .. } | RowGet { row, .. } if !reads(row) => false,
            RecordGet { record, .. } if !reads(record) => false,
            OptionalIsSome { value }
            | OptionalGet { value }
            | Convert { value, .. }
            | Not { value }
                if !reads(value) =>
            {
                false
            }
            NumberCompare { left, right, .. } | RefEq { left, right } | EnumEq { left, right }
                if !reads(left) && !reads(right) =>
            {
                false
            }
            Library { arguments, .. } | Call { arguments, .. } if !arguments.iter().any(reads) => {
                false
            }
            If { condition, yes, no }
                if !reads(condition) && !yes.arguments.iter().chain(&no.arguments).any(reads) =>
            {
                false
            }
            _ => return false,
        };
        if copy {
            copied.insert(ValueId((body.parameters.len() + index) as u32));
        }
    }
    matches!(body.exit, Exit::Return { value: Some(id) } if copied.contains(&id))
}

/// Require a single direct argument of the final projection. Earlier operators
/// must leave the input alone, including filters, ordering and window bounds.
fn projected(plan: &ExecutablePlan, query: &QueryDef, parameter: ParameterId) -> bool {
    let independent = |arg: &QueryArgument| match arg {
        QueryArgument::Parameter { id } => *id != parameter,
        QueryArgument::Constant { .. } => true,
        _ => false,
    };
    let Some((output, prefix)) = query.nodes.split_last() else {
        return false;
    };
    if query.output.node.0 as usize != prefix.len()
        || !query.guards.is_empty()
        || !prefix.iter().all(|node| match &node.operator {
            Operator::Scan { .. } => true,
            Operator::Project { arguments, .. } => arguments.iter().all(independent),
            Operator::Window { spec, .. } => {
                independent(&spec.count) && spec.offset.as_ref().is_none_or(independent)
            }
            _ => false,
        })
    {
        return false;
    }
    let (sources, args, function) = match &output.operator {
        Operator::ApplyWithArguments {
            sources,
            arguments,
            function,
            ..
        }
        | Operator::Project {
            sources,
            arguments,
            function,
            filter: false,
            ..
        } => (sources, arguments, function),
        _ => return false,
    };
    let mut uses = args.iter().enumerate().filter(|(_, arg)| !independent(arg));
    let Some((at, QueryArgument::Parameter { .. })) = uses.next() else {
        return false;
    };
    let body = &plan.functions[function.0 as usize].body;
    if matches!(output.operator, Operator::ApplyWithArguments { .. }) {
        let Exit::Return { value: Some(root) } = body.exit else {
            return false;
        };
        let Some(index) = (root.0 as usize).checked_sub(body.parameters.len()) else {
            return false;
        };
        if !matches!(body.instructions.get(index).map(|s| &s.operation),
            Some(Operation::ArrayNew{elements}) if elements.len()==1)
        {
            return false;
        }
    }
    uses.next().is_none() && copies(body, ValueId((sources.len() + at) as u32))
}

/// Pair each verified editor's write binding with its read binding in the lock.
pub fn local_editors(verified: &VerifiedPlan, lock: &PlanLock) -> Vec<(u32, u32)> {
    let plan = verified.executable();
    let mut fields = vec![];
    if !plan.sub_plans.is_empty()
        || plan.views.values().any(|view| {
            view.inputs
                .iter()
                .any(|input| matches!(input, ViewInput::View { .. }))
        })
    {
        return fields;
    }
    for (scope, relation) in &lock.relations.active {
        let Some(root) = scope.strip_suffix("/PerSession") else {
            continue;
        };
        for (column, field) in &lock.fields[relation].active {
            let key = format!("{root}.{column}");
            let (Some(&read), Some(&write)) = (
                lock.exports.active.get(&format!("input:{key}")),
                lock.exports.active.get(&format!("state:{key}")),
            ) else {
                continue;
            };
            if !plan
                .templates
                .iter()
                .flat_map(|(template, t)| t.holes.keys().map(move |hole| (*template, *hole)))
                .any(|(template, hole)| {
                    verified
                        .text_editor(template, hole)
                        .is_some_and(|e| e.input.0 == write && e.field.0 == *field)
                })
            {
                continue;
            }
            let mut uses = plan
                .queries
                .values()
                .flat_map(|q| q.parameters.iter().map(move |p| (q, p)))
                .filter(|(_, p)| matches!(p.source,ParameterSource::Input{input} if input.0==read));
            if uses.clone().next().is_some() && uses.all(|(q, p)| projected(plan, q, p.id)) {
                fields.push((*relation, *field));
            }
        }
    }
    fields
}
