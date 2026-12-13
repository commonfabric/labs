//! Accessible names and event arguments from the active template projection.

use super::*;
use commonfabric_core_exec::eval::{OutputRow, constant_datum};

struct Tree<'a> {
    plan: &'a ExecutablePlan,
    row: &'a OutputRow,
    public: TimedLabel,
    controls: Vec<(String, String, PlanTable<Text, EventBinding>)>,
}

impl Tree<'_> {
    fn constant(&self, id: ConstantId) -> Result<Datum> {
        let Constant::Value { value, .. } = &self.plan.constants[id.0 as usize] else {
            return Err("expected a value".into());
        };
        Ok(constant_datum(value, &self.public))
    }
    fn hole(&self, t: TemplateId, h: HoleId) -> Result<&Datum> {
        self.row
            .field(self.plan.templates[&t].holes[&h].field)
            .map_err(debug)
    }
    fn visit(&mut self, t: TemplateId, node: &TemplateNode) -> Result<String> {
        let (tag, attributes, events, children) = match node {
            TemplateNode::Text { value } => return Ok(text(value)),
            TemplateNode::Hole { hole } => return Ok(display(self.hole(t, *hole)?)),
            TemplateNode::Region {
                selector,
                arms,
                default,
            } => {
                let arm = match &*self.hole(t, *selector)?.value {
                    Value::Bool(b) => u32::from(*b),
                    Value::Enum(n) | Value::Union { tag: n, .. } => *n,
                    Value::Some(_) => 1,
                    Value::Undefined => 0,
                    _ => return Err("invalid region selector".into()),
                };
                let Some(&child) = arms.get(&arm).or(default.as_ref()) else {
                    return Ok(String::new());
                };
                return self.visit(child, &self.plan.templates[&child].root);
            }
            TemplateNode::Fragment { children } => return self.children(t, children),
            TemplateNode::Element {
                tag,
                attributes,
                events,
                children,
            } => (tag, attributes, events, children),
            TemplateNode::Component {
                component,
                properties,
                events,
                children,
            } => (component, properties, events, children),
            _ => return Err("nested view needs a separate projection".into()),
        };
        let attr = |name: &str| -> Result<Option<String>> {
            Ok(match attributes.get(&Text::from(name)) {
                Some(Attribute::Constant { value }) => Some(display(&self.constant(*value)?)),
                Some(Attribute::Hole { hole }) => Some(display(self.hole(t, *hole)?)),
                None => None,
            })
        };
        if attr("hidden")?.is_some_and(|s| s != "false")
            || attr("aria-hidden")?.as_deref() == Some("true")
        {
            return Ok(String::new());
        }
        let role = attr("role")?.unwrap_or_else(|| {
            match text(tag).as_str() {
                "input" | "textarea" => "textbox",
                "button" => "button",
                "a" => "link",
                "select" => "combobox",
                _ => "",
            }
            .into()
        });
        let label = attr("aria-label")?;
        let content = self.children(t, children)?;
        if !role.is_empty() {
            let name = label
                .unwrap_or_else(|| content.clone())
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            self.controls.push((role, name, events.clone()));
        }
        Ok(content)
    }
    fn children(&mut self, t: TemplateId, children: &[TemplateNode]) -> Result<String> {
        let mut result = String::new();
        for child in children {
            result.push_str(&self.visit(t, child)?);
        }
        Ok(result)
    }
}

fn display(value: &Datum) -> String {
    match &*value.value {
        Value::Some(v) => display(v),
        Value::Text(s) => text(s),
        Value::Number(n) => f64::from_bits(n.bits()).to_string(),
        Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}

impl Runner<'_> {
    pub(super) fn activate(
        &mut self,
        actor: usize,
        target: &Control,
        action: &Activation,
    ) -> Result<()> {
        let index = target.instance;
        let value = if let Activation::Fill(e) = action {
            Some(self.eval(actor, e, &mut vec![])?)
        } else {
            None
        };
        let source = self.instances[index].source;
        let root = &source.plans.last().unwrap().root;
        let view = ViewId(
            *source.names[&ScopeName::View]
                .get(&format!("{root}.[UI]"))
                .ok_or("pattern has no view")?,
        );
        let output = self.query(actor, index, view, None)?;
        let plan = self.instances[index].plan.verified();
        let t = plan.views[&view].template.ok_or("missing template")?;
        let row = output.rows.first().ok_or("empty view")?;
        let mut tree = Tree {
            plan: &plan,
            row,
            public: self.labels.public(),
            controls: vec![],
        };
        tree.visit(t, &plan.templates[&t].root)?;
        let mut found = tree
            .controls
            .iter()
            .filter(|(role, name, _)| *role == target.role && *name == target.name);
        let hit = found.next();
        if hit.is_none() && matches!(action, Activation::Lacks) {
            return Ok(());
        }
        let visible = || {
            tree.controls
                .iter()
                .map(|(r, n, _)| format!("{r} {n:?}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let (_, _, events) =
            hit.ok_or_else(|| format!("control not found; received [{}]", visible()))?;
        if matches!(action, Activation::Lacks) || found.next().is_some() {
            return Err(format!(
                "unexpected or ambiguous control; received [{}]",
                visible()
            ));
        }
        let binding = if let Some(v) = &value {
            self.staged
                .insert((actor, index, target.name.clone()), v.clone());
            let Some(binding) = events
                .get(&Text::from("input"))
                .or_else(|| events.get(&Text::from("change")))
            else {
                return Ok(());
            };
            binding
        } else {
            events
                .get(&Text::from("click"))
                .or_else(|| events.get(&Text::from("submit")))
                .ok_or("no activation binding")?
        };
        let EventBindingTarget::Handler { handler } = binding.target else {
            return Err("unresolved control binding".into());
        };
        let TypeDef::Row { fields } = &plan.types[binding.argument_row_type.0 as usize] else {
            return Err("expected an event row".into());
        };
        let mut args = PlanTable::new();
        for (&id, argument) in &binding.arguments {
            let datum = match argument {
                EventArgument::Column { field } => row.field(*field).map_err(debug)?.clone(),
                EventArgument::Constant { value } => tree.constant(*value)?,
                EventArgument::Payload { name } => {
                    let v = value
                        .as_ref()
                        .or_else(|| self.staged.get(&(actor, index, text(name))))
                        .ok_or_else(|| format!("missing field {}", text(name)))?;
                    value::datum(&plan, fields[&id].ty, v, &tree.public)?
                }
                _ => return Err("unresolved event argument".into()),
            };
            args.insert(id.0, datum);
        }
        let disposition = self.send(
            actor,
            index,
            handler,
            Datum::new(Value::Record(args), tree.public),
        )?;
        if matches!(disposition, Disposition::Committed { .. }) {
            Ok(())
        } else {
            Err(describe(&disposition))
        }
    }
}
