//! Accessible names and event arguments from the active template projection.

use super::*;
use commonfabric_core_exec::eval::{OutputRow, constant_datum};

/// Submit fields are addressed by name. A message belongs to one mounted input.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Draft {
    Field(String),
    Message(TemplateId, commonfabric_core_ir::identity::Id, String),
}

#[derive(serde::Deserialize)]
struct Observation {
    role: String,
    name: String,
    all: bool,
    property: String,
    style: Option<String>,
}

struct RenderedControl<'a> {
    tag: String,
    template: TemplateId,
    attributes: &'a PlanTable<Text, Attribute>,
    content: String,
    role: String,
    name: String,
    events: &'a PlanTable<Text, EventBinding>,
    row: &'a OutputRow,
}

impl RenderedControl<'_> {
    fn matches(&self, role: &str, name: &str) -> bool {
        // A named role such as "option" must not select unrelated DOM tags.
        (!role.is_empty() && self.role == role && self.name == name)
            || (name.is_empty() && self.tag == role)
    }
}

struct Tree<'a> {
    plan: &'a ExecutablePlan,
    projection: &'a client::views::Delivered,
    public: TimedLabel,
    controls: Vec<RenderedControl<'a>>,
}

impl<'a> Tree<'a> {
    fn constant(&self, id: ConstantId) -> Result<Datum> {
        let Constant::Value { value, .. } = &self.plan.constants[id.0 as usize] else {
            return Err("expected a value".into());
        };
        Ok(constant_datum(value, &self.public))
    }
    fn hole(&self, row: &'a OutputRow, t: TemplateId, h: HoleId) -> Result<&'a Datum> {
        row.field(self.plan.templates[&t].holes[&h].field)
            .map_err(debug)
    }
    fn property(&self, node: &RenderedControl, query: &Observation) -> Result<Json> {
        let name = match query.property.as_str() {
            "className" => "class",
            "textContent" => return Ok(json!(node.content)),
            name => name,
        };
        let attr = node
            .attributes
            .get(&Text::from(name))
            .ok_or_else(|| format!("missing rendered property `{name}`"))?;
        let (ty, datum) = match attr {
            Attribute::Constant { value } => {
                let Constant::Value { ty, .. } = self.plan.constants[value.0 as usize] else {
                    return Err("expected a value".into());
                };
                (ty, self.constant(*value)?)
            }
            Attribute::Hole { hole } => {
                let slot = &self.plan.templates[&node.template].holes[hole];
                (slot.ty, node.row.field(slot.field).map_err(debug)?.clone())
            }
        };
        let rendered = value::project(self.plan, ty, &datum, &Shape::Opaque)?;
        if let Some(key) = &query.style {
            let css = rendered.as_str().ok_or("expected inline style text")?;
            return inline_style(css, key).map(Json::String);
        }
        Ok(rendered)
    }

    fn render(
        plan: &'a ExecutablePlan,
        projection: &'a client::views::Delivered,
        view: ViewId,
        public: TimedLabel,
    ) -> Result<Self> {
        let t = plan.views[&view].template.ok_or("missing template")?;
        let row = projection[&(plan.views[&view].query, 0)]
            .rows
            .first()
            .ok_or("empty view")?;
        let mut tree = Self {
            plan,
            projection,
            public,
            controls: vec![],
        };
        tree.visit(row, t, &plan.templates[&t].root)?;
        Ok(tree)
    }

    fn visit(
        &mut self,
        row: &'a OutputRow,
        t: TemplateId,
        node: &'a TemplateNode,
    ) -> Result<String> {
        let (tag, attributes, events, children) = match node {
            TemplateNode::Text { value } => return Ok(text(value)),
            TemplateNode::Hole { hole } => return Ok(display(self.hole(row, t, *hole)?)),
            TemplateNode::Region {
                selector,
                arms,
                default,
            } => {
                let arm = match &*self.hole(row, t, *selector)?.value {
                    Value::Bool(b) => u32::from(*b),
                    Value::Enum(n) | Value::Union { tag: n, .. } => *n,
                    Value::Int(n) => u32::try_from(*n).map_err(debug)?,
                    Value::Some(_) => 1,
                    Value::Undefined => 0,
                    _ => return Err("invalid region selector".into()),
                };
                let Some(&child) = arms.get(&arm).or(default.as_ref()) else {
                    return Ok(String::new());
                };
                return self.visit(row, child, &self.plan.templates[&child].root);
            }
            TemplateNode::Fragment { children } => return self.children(row, t, children),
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
            TemplateNode::List {
                view, item, window, ..
            } => {
                let slot = client::views::window_id(self.plan, window).map_err(debug)?;
                let query = self.plan.views[view].query;
                let output = self
                    .projection
                    .get(&(query, slot))
                    .ok_or("missing list projection")?;
                let mut content = String::new();
                for item_row in &output.rows {
                    content.push_str(&self.visit(
                        item_row,
                        *item,
                        &self.plan.templates[item].root,
                    )?);
                }
                return Ok(content);
            }
            // A control selector is scoped to the selected instance.
            TemplateNode::Application { .. } | TemplateNode::MemberView { .. } => {
                return Ok(String::new());
            }
        };
        let attr = |name: &str| -> Result<Option<String>> {
            Ok(match attributes.get(&Text::from(name)) {
                Some(Attribute::Constant { value }) => Some(display(&self.constant(*value)?)),
                Some(Attribute::Hole { hole }) => Some(display(self.hole(row, t, *hole)?)),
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
                "input" | "textarea" | "cf-message-input" | "cf-input" | "cf-textarea" => "textbox",
                "button" | "cf-button" => "button",
                "a" => "link",
                "select" => "combobox",
                _ => "",
            }
            .into()
        });
        let label = attr("aria-label")?;
        let index = self.controls.len();
        self.controls.push(RenderedControl {
            tag: text(tag),
            template: t,
            attributes,
            role,
            events,
            row,
            name: String::new(),
            content: String::new(),
        });
        let content = self.children(row, t, children)?;
        let node = &mut self.controls[index];
        node.name = label
            .as_deref()
            .unwrap_or(&content)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        node.content.clone_from(&content);
        Ok(content)
    }
    fn children(
        &mut self,
        row: &'a OutputRow,
        t: TemplateId,
        children: &'a [TemplateNode],
    ) -> Result<String> {
        let mut result = String::new();
        for child in children {
            result.push_str(&self.visit(row, t, child)?);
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

/// Reads author-supplied declarations. No stylesheet or layout participates.
fn inline_style(css: &str, key: &str) -> Result<String> {
    let mut name = String::new();
    for ch in key.chars() {
        if ch.is_ascii_uppercase() && !key.starts_with("--") {
            name.push('-');
            name.push(ch.to_ascii_lowercase());
        } else {
            name.push(ch);
        }
    }
    css.split(';')
        .rev()
        .filter_map(|part| part.split_once(':'))
        .find(|(property, _)| property.trim() == name)
        .map(|(_, value)| value.trim().to_owned())
        .ok_or_else(|| format!("missing inline style `{key}`"))
}

impl Runner<'_> {
    fn control_projection(
        &mut self,
        actor: usize,
        index: usize,
    ) -> Result<(ViewId, client::views::Delivered)> {
        let source = self.instances[index].source;
        let root = &source.plans.last().unwrap().root;
        let view = ViewId(
            *source.names[&ScopeName::View]
                .get(&format!("{root}.[UI]"))
                .ok_or("pattern has no view")?,
        );
        let projection = self.projection(actor, index, view, None)?;
        Ok((view, projection))
    }

    pub(super) fn observe(&mut self, actor: usize, index: usize, params: Json) -> Result<Json> {
        let query: Observation = serde_json::from_value(params).map_err(debug)?;
        let (view, projection) = self.control_projection(actor, index)?;
        let plan = self.instances[index].plan.verified();
        let tree = Tree::render(&plan, &projection, view, self.labels.public())?;
        let mut found = tree
            .controls
            .iter()
            .filter(|c| c.matches(&query.role, &query.name));
        if query.property == "count" {
            return Ok(json!(found.count() as f64));
        }
        if query.all {
            return found
                .map(|c| tree.property(c, &query))
                .collect::<Result<Vec<_>>>()
                .map(Json::Array);
        }
        let hit = found.next().ok_or("control not found")?;
        if found.next().is_some() {
            return Err("ambiguous control".into());
        }
        tree.property(hit, &query)
    }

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
        let (view, projection) = self.control_projection(actor, index)?;
        let plan = self.instances[index].plan.verified();
        let tree = Tree::render(&plan, &projection, view, self.labels.public())?;
        let mut found = tree
            .controls
            .iter()
            .filter(|c| c.matches(&target.role, &target.name));
        let hit = found.next();
        if hit.is_none() && matches!(action, Activation::Lacks) {
            return Ok(());
        }
        let visible = || {
            tree.controls
                .iter()
                .filter(|c| !c.role.is_empty())
                .map(|c| format!("{} {:?}", c.role, c.name))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let RenderedControl {
            tag,
            template,
            events,
            row,
            name,
            ..
        } = hit.ok_or_else(|| format!("control not found; received [{}]", visible()))?;
        if matches!(action, Activation::Lacks) || found.next().is_some() {
            return Err(format!(
                "unexpected or ambiguous control; received [{}]",
                visible()
            ));
        }
        let send = tag == "cf-message-input" && events.contains_key(&Text::from("cf-send"));
        let draft = if send {
            Draft::Message(*template, row.id, name.clone())
        } else {
            Draft::Field(name.clone())
        };
        let key = (actor, index, draft);
        let (binding, payload) = if let Some(v) = &value {
            self.staged.insert(key.clone(), v.clone());
            let Some(binding) = events
                .get(&Text::from("input"))
                .or_else(|| events.get(&Text::from("cf-input")))
                .or_else(|| events.get(&Text::from("change")))
                .or_else(|| events.get(&Text::from("cf-change")))
            else {
                return Ok(());
            };
            (binding, None)
        } else if send {
            (&events[&Text::from("cf-send")], Some("message"))
        } else if let Some(binding) = events
            .get(&Text::from("click"))
            .or_else(|| events.get(&Text::from("submit")))
        {
            (binding, None)
        } else {
            (
                events
                    .get(&Text::from("cf-submit"))
                    .ok_or("no activation binding")?,
                Some("value"),
            )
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
                    let v = match (&value, payload) {
                        (Some(v), _) => Some(v),
                        (_, Some(field)) if name.index_key() == field.as_bytes() => {
                            self.staged.get(&key)
                        }
                        (_, Some(_)) => None,
                        _ => self.staged.get(&(actor, index, Draft::Field(text(name)))),
                    }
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
            None,
        )?;
        if matches!(disposition, Disposition::Committed { .. }) {
            if send && value.is_none() {
                self.staged.remove(&key);
            }
            Ok(())
        } else {
            Err(describe(&disposition))
        }
    }
}
