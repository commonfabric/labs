//! Text for a failing case.

use std::{collections::BTreeSet, fmt::Write};

use commonfabric_core_ir::plan::*;

use crate::{case::Case, schema::Schema};

/// Describes a case by its handler, its labels, and what the states differ in.
pub fn case(case: &Case) -> String {
    let mut text = functions(&case.schema);
    let (catalog, left, right) = (&case.pair.catalog, &case.pair.left, &case.pair.right);
    let mut line = |content: String| writeln!(text, "{content}").expect("a string");
    line(format!(
        "fuel {}, exchange rules {:?}",
        case.budget, case.exchange
    ));
    for (index, label) in catalog.labels.iter().enumerate() {
        let hidden = if catalog.hidden[index] {
            " (hidden from the viewer)"
        } else {
            ""
        };
        let label = catalog
            .dictionary
            .resolve(label)
            .expect("an interned label");
        line(format!("label {index}{hidden}: {label:?}"));
    }
    line(format!("actor {:?}", catalog.actor));
    line(format!("viewer {:?}", catalog.viewer));
    line(format!("principal {}", catalog.principal));
    line(format!("existence {:?}", catalog.existence));
    line(format!("existence bounds {:?}", catalog.bounds));
    let fields: Vec<_> = catalog.fields.iter().filter(|(_, l)| **l != 0).collect();
    line(format!("fields that are not public {fields:?}"));
    let ceilings: Vec<_> = catalog
        .ceilings
        .iter()
        .filter(|(_, c)| c.label != 1)
        .collect();
    line(format!("ceilings below the top {ceilings:?}"));
    let mut both = |name: String, left: String, right: String| {
        if left == right {
            line(format!("{name}: {left}"));
        } else {
            line(format!("{name}:\n  left  {left}\n  right {right}"));
        }
    };
    for (index, (left, right)) in left.arguments.iter().zip(&right.arguments).enumerate() {
        both(
            format!("%{index}"),
            format!("{left:?}"),
            format!("{right:?}"),
        );
    }
    both(
        "owner".into(),
        format!("{:?}", left.owner),
        format!("{:?}", right.owner),
    );
    let keys: BTreeSet<_> = left.rows.keys().chain(right.rows.keys()).collect();
    for key in keys {
        both(
            format!("row {key:?}"),
            format!("{:?}", left.rows.get(key)),
            format!("{:?}", right.rows.get(key)),
        );
    }
    both(
        "tombstones".into(),
        format!("{:?}", left.tombstones),
        format!("{:?}", right.tombstones),
    );
    for (read, answer) in &left.answers {
        if case
            .schema
            .uses(|instruction| read.answers(&instruction.operation))
        {
            both(
                format!("host read {read:?}"),
                format!("{answer:?}"),
                format!("{:?}", right.answers[read]),
            );
        }
    }
    text
}

/// Lists the handler and the generated functions it can call.
///
/// Values are numbered in each block as the plan numbers them: `%0` is the
/// block's first parameter.
pub fn functions(schema: &Schema) -> String {
    let mut text = String::new();
    for id in schema.reachable() {
        let function = &schema.plan.functions[id.0 as usize];
        writeln!(text, "function {} ({:?})", id.0, function.kind).expect("a string");
        block(&mut text, &schema.plan, &function.body, 1);
    }
    text
}

fn compact(value: &impl std::fmt::Debug) -> String {
    let mut text = format!("{value:?}");
    for (name, mark) in [
        ("ValueId(", "%"),
        ("ConstantId(", "#"),
        ("LocalId(", "local "),
        ("FieldId(", "field "),
        ("FunctionId(", "function "),
    ] {
        while let Some(start) = text.find(name) {
            let end = start + text[start..].find(')').expect("a closing parenthesis");
            let inner = text[start + name.len()..end].to_owned();
            text.replace_range(start..=end, &format!("{mark}{inner}"));
        }
    }
    text
}

fn ty(plan: &ExecutablePlan, id: TypeId) -> String {
    match &plan.types[id.0 as usize] {
        TypeDef::Optional { value } => format!("{}?", ty(plan, *value)),
        TypeDef::Array { element } => format!("[{}]", ty(plan, *element)),
        TypeDef::Reference { kind } => crate::coverage::variant(kind),
        other => crate::coverage::variant(other),
    }
}

fn block(text: &mut String, plan: &ExecutablePlan, block: &Block, depth: usize) {
    let indent = "  ".repeat(depth);
    let mut next = 0;
    let parameters: Vec<_> = (0..)
        .zip(&block.parameters)
        .map(|(index, parameter): (usize, _)| format!("%{index}: {}", ty(plan, *parameter)))
        .collect();
    writeln!(text, "{indent}({})", parameters.join(", ")).expect("a string");
    next += parameters.len();
    for instruction in &block.instructions {
        let result = match instruction.result {
            // Reduction leaves these in place of unused values.
            Some(id)
                if plan.types[id.0 as usize] == TypeDef::Unit
                    && matches!(instruction.operation, Operation::Constant { .. }) =>
            {
                next += 1;
                continue;
            }
            Some(id) => {
                next += 1;
                format!("%{}: {} = ", next - 1, ty(plan, id))
            }
            None => String::new(),
        };
        let mut nested: Vec<(String, &Block)> = vec![];
        let operation = match &instruction.operation {
            Operation::Constant { constant } => {
                format!("{:?}", plan.constants[constant.0 as usize])
            }
            Operation::Block { arm } => {
                nested.push((compact(&arm.arguments), &arm.body));
                "Block".into()
            }
            Operation::If { condition, yes, no } => {
                nested.push((format!("yes {}", compact(&yes.arguments)), &yes.body));
                nested.push((format!("no {}", compact(&no.arguments)), &no.body));
                format!("If {}", compact(condition))
            }
            Operation::Switch {
                value,
                arms,
                default,
            } => {
                for (tag, arm) in arms {
                    nested.push((format!("case {tag} {}", compact(&arm.arguments)), &arm.body));
                }
                if let Some(arm) = default {
                    nested.push((format!("default {}", compact(&arm.arguments)), &arm.body));
                }
                format!("Switch {}", compact(value))
            }
            Operation::Loop { initial, body } => {
                nested.push((compact(initial), body));
                "Loop".into()
            }
            operation => compact(operation),
        };
        writeln!(text, "{indent}{result}{operation}").expect("a string");
        for (head, inner) in nested {
            writeln!(text, "{indent} {head}").expect("a string");
            self::block(text, plan, inner, depth + 1);
        }
    }
    writeln!(text, "{indent}{}", compact(&block.exit)).expect("a string");
}
