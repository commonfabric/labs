//! Connects each use to its child and preserves its own actual arguments.
use super::*;

/// A static use points to every matching declaration in the bundle. A
/// reference selects its provider at run time and has no static target.
#[derive(Debug, Eq, PartialEq)]
pub struct Application {
    pub targets: Vec<usize>,
    pub bindings: Vec<Substitution>,
}

#[derive(Debug, Eq, PartialEq)]
pub struct Substitution {
    /// A formal of the child, scoped by this application.
    pub input: InputId,
    /// An operand of the parent, in the scope where the use occurs.
    pub actual: Actual,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Actual {
    Default(Binding),
    /// Template ID and preorder node number.
    Template(TemplateId, u32, Binding),
    Instruction(InstructionSite, ValueId),
}

pub(super) fn visit(
    plan: &ExecutablePlan,
    indices: &Map<PlanHash, Vec<usize>>,
    budget: &mut Budget,
) -> Result<Map<SubPlanUseId, Application>> {
    let mut apps = Map::new();
    for (&id, sub) in &plan.sub_plans {
        let targets = match sub.target {
            SubPlanTarget::Plan { hash } => indices[&hash].as_slice(),
            SubPlanTarget::Reference { .. } => &[],
        };
        budget.charge("plan", 64 + 8 * targets.len() + 96 * sub.bindings.len())?;
        let bindings = sub
            .bindings
            .iter()
            .map(|(&input, value)| Substitution {
                input,
                actual: Actual::Default(value.clone()),
            })
            .collect();
        apps.insert(
            id,
            Application {
                targets: targets.to_vec(),
                bindings,
            },
        );
    }
    // Once-only applications can supply different columns at each mount.
    // Per-row uses may instead have their bindings on the sub-plan itself.
    for (&template, def) in &plan.templates {
        let mut pending = vec![&def.root];
        let mut node = 0;
        while let Some(item) = pending.pop() {
            match item {
                TemplateNode::Application { sub_plan, bindings } => {
                    budget.charge("plan", 96 * bindings.len())?;
                    let app = apps
                        .get_mut(sub_plan)
                        .ok_or_else(|| invalid("missing application"))?;
                    app.bindings
                        .extend(bindings.iter().map(|(&input, value)| Substitution {
                            input,
                            actual: Actual::Template(template, node, value.clone()),
                        }));
                }
                TemplateNode::Element { children, .. }
                | TemplateNode::Component { children, .. }
                | TemplateNode::Fragment { children } => {
                    budget.charge("plan", 8 * children.len())?;
                    pending.extend(children.iter().rev());
                }
                _ => {}
            }
            node += 1;
        }
    }
    Ok(apps)
}
