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

/// A component in a template instance. Child indexes follow the static
/// template tree, so a sibling list changing length cannot shift them.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Toggle {
    row: commonfabric_core_ir::identity::Id,
    template: TemplateId,
    path: Vec<usize>,
    field: &'static str,
}

/// One event a person's press on a control sends, with the data the control
/// gives it, as the browser host would deliver it.
struct PressEvent<'a> {
    binding: &'a EventBinding,
    data: Map<String, Json>,
    /// A state field the view does not bind, which the component flips and
    /// keeps itself.
    kept: Option<Toggle>,
}

struct RenderedControl<'a> {
    tag: String,
    template: TemplateId,
    attributes: &'a PlanTable<Text, Attribute>,
    children: &'a [TemplateNode],
    content: String,
    role: String,
    name: String,
    events: &'a PlanTable<Text, EventBinding>,
    row: &'a OutputRow,
    /// The events a press sends, where the control's own component sends
    /// them rather than its `click`, `submit` or `cf-submit` binding.
    presses: Option<Vec<PressEvent<'a>>>,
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
    path: Vec<usize>,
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
    fn attribute(&self, node: &RenderedControl, name: &str) -> Result<(TypeId, Datum)> {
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
        Ok((ty, datum))
    }

    // Only observations of the delivered, labeled projection can establish
    // authorship. A sender name or a literal child contributes no evidence.
    fn authorship(&self, node: &RenderedControl, labels: &LabelDictionary) -> Result<Json> {
        use commonfabric_core_kernel::{
            IntegrityAtom, IntegrityPattern, integrity_satisfies_floor,
        };
        let (_, value) = self.attribute(node, "value")?;
        let evidence = labels.resolve(&value.label).map_err(debug)?.integrity();
        if !evidence
            .iter()
            .any(|atom| matches!(atom, IntegrityAtom::AuthoredBy { .. }))
        {
            return Ok(json!("unknown"));
        }
        let (_, author) = self.attribute(node, "author")?;
        let Value::Principal(id) = &*author.value else {
            return Ok(json!("unverified"));
        };
        let requirement = [IntegrityPattern::AuthoredBy {
            sender: Some(text(id)),
            message_id: None,
        }];
        let matches = |v: &Datum| -> Result<bool> {
            Ok(integrity_satisfies_floor(
                labels.resolve(&v.label).map_err(debug)?.integrity(),
                &requirement,
                &Default::default(),
            ))
        };
        if !matches(&value)? {
            return Ok(json!("unverified"));
        }
        let flag = |name: &str| -> Result<bool> {
            if !node.attributes.contains_key(&Text::from(name)) {
                return Ok(false);
            }
            match *self.attribute(node, name)?.1.value {
                Value::Bool(flag) => Ok(flag),
                _ => Err(format!("expected boolean {name}")),
            }
        };
        if !flag("verifyTextIntegrity")? {
            return Ok(json!("verified"));
        }
        if !node
            .attributes
            .contains_key(&Text::from("requiredTextIntegrity"))
        {
            return Ok(json!("unverified"));
        }
        let (_, claim) = self.attribute(node, "requiredTextIntegrity")?;
        let Value::Record(fields) = &*claim.value else {
            return Err("expected authorship claim".into());
        };
        if !matches!(fields.get(&0).map(|kind| &*kind.value), Some(Value::Text(kind)) if kind.index_key()==b"authored-by")
            || !matches!(fields.get(&1),Some(subject) if subject.value == author.value)
        {
            return Ok(json!("unverified"));
        }
        let literal = flag("allowLiteralText")?;
        let mut pending: Vec<_> = node.children.iter().collect();
        while let Some(child) = pending.pop() {
            match child {
                TemplateNode::Element { children, .. } | TemplateNode::Fragment { children } => {
                    pending.extend(children)
                }
                TemplateNode::Text { .. } if literal => {}
                TemplateNode::Hole { hole }
                    if matches(self.hole(node.row, node.template, *hole)?)? => {}
                _ => return Ok(json!("unverified")),
            }
        }
        Ok(json!("verified"))
    }

    fn property(
        &self,
        node: &RenderedControl,
        query: &Observation,
        labels: &LabelDictionary,
    ) -> Result<Json> {
        let name = match query.property.as_str() {
            "authorshipState" if node.tag == "cf-cfc-authorship" => {
                return self.authorship(node, labels);
            }
            "className" => "class",
            "textContent" => return Ok(json!(node.content)),
            name => name,
        };
        let (ty, datum) = self.attribute(node, name)?;
        let shape = match name {
            "requiredTextIntegrity" => Shape::Record(Map::from([
                ("kind".into(), Shape::String),
                ("subject".into(), Shape::Opaque),
            ])),
            "maxConfidentiality" => Shape::Array(Box::new(Shape::Opaque)),
            _ => Shape::Opaque,
        };
        let rendered = value::project(self.plan, ty, &datum, &shape)?;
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
            path: vec![],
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
            TemplateNode::Application { .. }
            | TemplateNode::MemberView { .. }
            | TemplateNode::Guest { .. } => {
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
        // An absent or undefined attribute is false.
        let flag = |name: &str| -> Result<bool> {
            Ok(attr(name)?.is_some_and(|v| !v.is_empty() && v != "false"))
        };
        let tag_name = text(tag);
        // A chip and a list item draw their own button, so a press reaches
        // the events the component sends for it (CLIENT-30).
        let press = |order: &[(&str, Option<(&str, Json)>)]| -> Vec<PressEvent<'a>> {
            order
                .iter()
                .filter_map(|(event, data)| {
                    events.get(&Text::from(*event)).map(|binding| PressEvent {
                        binding,
                        data: data
                            .iter()
                            .map(|(name, value)| (name.to_string(), value.clone()))
                            .collect(),
                        kept: None,
                    })
                })
                .collect()
        };
        let toggle_key = |field| Toggle {
            row: row.id,
            template: t,
            path: self.path.clone(),
            field,
        };
        let presses = match tag_name.as_str() {
            "cf-chip" if flag("interactive")? => {
                Some(press(&[("cf-click", None), ("click", None)]))
            }
            "cf-list-item" if flag("disabled")? => Some(vec![]),
            "cf-list-item" => {
                let expand = flag("expandable")?
                    .then(|| -> Result<_> { Ok(("expanded", json!(!flag("expanded")?))) })
                    .transpose()?;
                let mut order = vec![];
                if let Some(data) = expand {
                    order.push(("cf-expand", Some(data)));
                }
                order.extend([("cf-click", None), ("click", None)]);
                let mut presses = press(&order);
                if attr("expanded")?.is_none() {
                    for p in &mut presses {
                        if p.data.contains_key("expanded") {
                            p.kept = Some(toggle_key("expanded"));
                        }
                    }
                }
                Some(presses)
            }
            _ => None,
        };
        let role = attr("role")?.unwrap_or_else(|| {
            match tag_name.as_str() {
                "input" | "textarea" | "cf-principal-input" | "cf-message-input" | "cf-input"
                | "cf-textarea" => "textbox",
                "button" | "cf-button" | "cf-list-item" => "button",
                "cf-chip" if presses.is_some() => "button",
                "a" => "link",
                "select" => "combobox",
                _ => "",
            }
            .into()
        });
        // The component shows its label where no child text overrides it.
        let label = attr("aria-label")?;
        let shown = match tag_name.as_str() {
            "cf-chip" | "cf-list-item" => attr("label")?.filter(|l| !l.is_empty()),
            _ => None,
        };
        let removable = tag_name == "cf-chip" && flag("removable")?;
        // Pressing a collapsible's trigger toggles the collapsible.
        let toggle = if tag_name == "cf-collapsible" && !flag("disabled")? {
            events
                .get(&Text::from("cf-toggle"))
                .map(|binding| -> Result<_> {
                    Ok(PressEvent {
                        binding,
                        data: [("open".to_string(), json!(!flag("open")?))].into(),
                        kept: attr("open")?.is_none().then(|| toggle_key("open")),
                    })
                })
                .transpose()?
        } else {
            None
        };
        let index = self.controls.len();
        self.controls.push(RenderedControl {
            tag: tag_name.clone(),
            children,
            template: t,
            attributes,
            role,
            events,
            row,
            name: String::new(),
            content: String::new(),
            presses,
        });
        // Only a chip's or list item's default slot replaces its label; its
        // other slots render beside the label or outside the button.
        let mut own = String::new();
        let content = if matches!(
            tag_name.as_str(),
            "cf-collapsible" | "cf-chip" | "cf-list-item"
        ) {
            let mut content = String::new();
            for (slot_index, child) in children.iter().enumerate() {
                let before = self.controls.len();
                let text = self.visit_child(row, t, slot_index, child)?;
                content.push_str(&text);
                let slot = self.slot(row, t, child)?;
                if slot.is_none() {
                    own.push_str(&text);
                }
                if tag_name == "cf-collapsible"
                    && slot.as_deref() == Some("trigger")
                    && let Some(trigger) = self.controls.get_mut(before)
                {
                    if trigger.role.is_empty() {
                        trigger.role = "button".into();
                    }
                    // A control used as the trigger sends its own events
                    // first, then the click reaches the collapsible.
                    let mut presses = trigger.presses.take().unwrap_or_else(|| {
                        trigger
                            .events
                            .get(&Text::from("click"))
                            .map(|binding| PressEvent {
                                binding,
                                data: Map::new(),
                                kept: None,
                            })
                            .into_iter()
                            .collect()
                    });
                    if let Some(toggle) = &toggle {
                        presses.push(PressEvent {
                            binding: toggle.binding,
                            data: toggle.data.clone(),
                            kept: toggle.kept.clone(),
                        });
                    }
                    trigger.presses = Some(presses);
                }
            }
            content
        } else {
            self.children(row, t, children)?
        };
        let named = match tag_name.as_str() {
            "cf-chip" | "cf-list-item" if own.trim().is_empty() => shown.unwrap_or_default(),
            "cf-chip" | "cf-list-item" => own,
            _ => content.clone(),
        };
        let node = &mut self.controls[index];
        node.name = label
            .as_deref()
            .unwrap_or(&named)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        node.content.clone_from(&content);
        if removable {
            // The chip's remove button is named after the chip.
            let name = format!("Remove {}", node.name);
            self.controls.push(RenderedControl {
                tag: String::new(),
                children: &[],
                template: t,
                attributes,
                role: "button".into(),
                events,
                row,
                name,
                content: String::new(),
                presses: Some(press(&[("cf-remove", None)])),
            });
        }
        Ok(content)
    }

    /// The constant or bound `slot` attribute of an element or component.
    fn slot(
        &self,
        row: &'a OutputRow,
        t: TemplateId,
        node: &TemplateNode,
    ) -> Result<Option<String>> {
        let (TemplateNode::Element { attributes, .. }
        | TemplateNode::Component {
            properties: attributes,
            ..
        }) = node
        else {
            return Ok(None);
        };
        Ok(match attributes.get(&Text::from("slot")) {
            Some(Attribute::Constant { value }) => Some(display(&self.constant(*value)?)),
            Some(Attribute::Hole { hole }) => Some(display(self.hole(row, t, *hole)?)),
            None => None,
        })
    }

    fn visit_child(
        &mut self,
        row: &'a OutputRow,
        t: TemplateId,
        slot: usize,
        node: &'a TemplateNode,
    ) -> Result<String> {
        self.path.push(slot);
        let result = self.visit(row, t, node);
        self.path.pop();
        result
    }

    fn children(
        &mut self,
        row: &'a OutputRow,
        t: TemplateId,
        children: &'a [TemplateNode],
    ) -> Result<String> {
        let mut result = String::new();
        for (slot_index, child) in children.iter().enumerate() {
            result.push_str(&self.visit_child(row, t, slot_index, child)?);
        }
        Ok(result)
    }
}

fn display(value: &Datum) -> String {
    match &*value.value {
        Value::Some(v) => display(v),
        Value::Text(s) | Value::Principal(s) => text(s),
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
                .map(|c| tree.property(c, &query, &self.labels))
                .collect::<Result<Vec<_>>>()
                .map(Json::Array);
        }
        let hit = found.next().ok_or("control not found")?;
        if found.next().is_some() {
            return Err("ambiguous control".into());
        }
        tree.property(hit, &query, &self.labels)
    }

    pub(super) fn activate(
        &mut self,
        actor: usize,
        target: &Control,
        action: &Activation,
        review: Option<&UiContract>,
    ) -> Result<Option<Disposition>> {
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
            return Ok(None);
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
            attributes,
            events,
            row,
            name,
            presses,
            ..
        } = hit.ok_or_else(|| format!("control not found; received [{}]", visible()))?;
        if matches!(action, Activation::Lacks) || found.next().is_some() {
            return Err(format!(
                "unexpected or ambiguous control; received [{}]",
                visible()
            ));
        }
        if let Some(contract) = review {
            // The signed protocol covers singleton actions. A repeated
            // button would also need a nonce bound to its list row.
            let root = &projection[&(plan.views[&view].query, 0)].rows[0];
            let action = attributes.get(&Text::from("data-ui-action"));
            if !std::ptr::eq(*row, root)
                || !matches!(tag.as_str(), "button" | "cf-button")
                || !events.contains_key(&Text::from("click"))
                || !matches!(action, Some(Attribute::Constant {value}) if matches!(&*tree.constant(*value)?.value, Value::Text(name) if text(name)==contract.action))
            {
                return Ok(Some(execution::refused(ReasonClass::Evidence)));
            }
            if let Some(attr) = attributes.get(&Text::from("disabled")) {
                let disabled = match attr {
                    Attribute::Constant { value } => tree.constant(*value)?,
                    Attribute::Hole { hole } => tree.hole(row, *template, *hole)?.clone(),
                };
                if !matches!(*disabled.value, Value::Bool(false) | Value::Undefined) {
                    return Ok(Some(execution::refused(ReasonClass::Evidence)));
                }
            }
        }
        if let (Activation::Press, Some(presses), None) = (action, presses, review) {
            // Each event the press sends is its own gesture, as in the
            // browser. They read the row as the press found it, and the
            // first one refused ends the press.
            let mut gestures = vec![];
            for press in presses {
                let EventBindingTarget::Handler { handler } = press.binding.target else {
                    return Err("unresolved control binding".into());
                };
                let TypeDef::Row { fields } =
                    &plan.types[press.binding.argument_row_type.0 as usize]
                else {
                    return Err("expected an event row".into());
                };
                let mut args = PlanTable::new();
                for (&id, argument) in &press.binding.arguments {
                    let datum =
                        match argument {
                            EventArgument::Column { field } => {
                                row.field(*field).map_err(debug)?.clone()
                            }
                            EventArgument::Constant { value } => tree.constant(*value)?,
                            EventArgument::Payload { name } => {
                                let name = text(name);
                                let kept =
                                    press.kept.as_ref().filter(|kept| kept.field == name).map(
                                        |kept| {
                                            let key = (actor, index, kept.clone());
                                            let next =
                                                !self.toggled.get(&key).copied().unwrap_or(false);
                                            self.toggled.insert(key, next);
                                            json!(next)
                                        },
                                    );
                                let v = kept
                                    .as_ref()
                                    .or_else(|| press.data.get(&name))
                                    .ok_or_else(|| format!("missing field {name}"))?;
                                value::datum(&plan, fields[&id].ty, v, &tree.public)?
                            }
                            _ => return Err("unresolved event argument".into()),
                        };
                    args.insert(id.0, datum);
                }
                gestures.push((
                    handler,
                    Datum::new(Value::Record(args), tree.public.clone()),
                ));
            }
            let mut outcome = None;
            for (handler, arg) in gestures {
                let disposition = self.send(actor, index, handler, arg, None)?;
                let committed = matches!(disposition, Disposition::Committed { .. });
                outcome = Some(disposition);
                if !committed {
                    break;
                }
            }
            return Ok(outcome);
        }
        let send = tag == "cf-message-input" && events.contains_key(&Text::from("cf-send"));
        let draft = if send {
            Draft::Message(*template, row.id, name.clone())
        } else {
            Draft::Field(name.clone())
        };
        let key = (actor, index, draft);
        let (binding, payload) = if let Some(v) = &value {
            if tag == "cf-principal-input"
                && v.as_str()
                    .is_none_or(|s| commonfabric_core_identity::parse_mldsa65_did(s).is_err())
            {
                return Ok(None);
            }
            self.staged.insert(key.clone(), v.clone());
            let Some(binding) = events
                .get(&Text::from("input"))
                .or_else(|| events.get(&Text::from("cf-input")))
                .or_else(|| events.get(&Text::from("change")))
                .or_else(|| events.get(&Text::from("cf-change")))
            else {
                return Ok(None);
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
            review,
        )?;
        if matches!(disposition, Disposition::Committed { .. }) && send && value.is_none() {
            self.staged.remove(&key);
        }
        Ok(Some(disposition))
    }
}
